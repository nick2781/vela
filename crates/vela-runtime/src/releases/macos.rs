use super::{REPO, github_cli};
use futures_util::StreamExt as _;
use semver::Version;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::Read as _,
    path::{Path, PathBuf},
    process::{Command as SystemCommand, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use tempfile::TempDir;
use tokio::io::AsyncWriteExt as _;
use vela_domain::VelaError;

const PREFIX: &str = ".vela-update-";
const MAX_IMAGE_SIZE: u64 = 512 * 1024 * 1024;
const BUNDLE: &str = "Vela.app";
static UPDATE_ARMED: AtomicBool = AtomicBool::new(false);

pub(super) async fn install(version: &str) -> Result<(), VelaError> {
    let version = newer_version(version)?;
    if UPDATE_ARMED.swap(true, Ordering::AcqRel) {
        return Err(unavailable("An update is already in progress"));
    }
    let result = prepare(&version).await;
    if result.is_err() {
        UPDATE_ARMED.store(false, Ordering::Release);
    }
    result
}

async fn prepare(version: &Version) -> Result<(), VelaError> {
    let executable = std::env::current_exe().map_err(io)?;
    let app = running_bundle(&executable)?;
    let parent = app
        .parent()
        .ok_or_else(|| unavailable("Vela's app folder is unavailable"))?;
    let stage = tempfile::Builder::new()
        .prefix(PREFIX)
        .tempdir_in(parent)
        .map_err(io)?;
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let image = format!("Vela-{version}-macos-{arch}.dmg");
    let checksum = format!("{image}.sha256");
    if !download_release_http(version, &image, &checksum, stage.path()).await {
        let download = tokio::time::timeout(
            Duration::from_secs(300),
            tokio::process::Command::new(github_cli().await)
                .args([
                    "release",
                    "download",
                    &format!("v{version}"),
                    "--repo",
                    &format!("github.com/{REPO}"),
                ])
                .args(["--pattern", &image, "--pattern", &checksum, "--dir"])
                .arg(stage.path())
                .env("GH_PROMPT_DISABLED", "1")
                .env("GH_NO_UPDATE_NOTIFIER", "1")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .status(),
        )
        .await;
        if !matches!(download, Ok(Ok(status)) if status.success()) {
            return Err(unavailable(
                "Could not download the signed GitHub Release and checksum",
            ));
        }
    }
    let version = version.to_string();
    crate::live::disk(move || arm(stage, &executable, &image, &checksum, &version)).await
}

async fn download_release_http(version: &Version, image: &str, checksum: &str, dir: &Path) -> bool {
    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(300))
        .user_agent(format!("Vela/{}", env!("CARGO_PKG_VERSION")))
        .build()
    else {
        return false;
    };
    let base = format!("https://github.com/{REPO}/releases/download/v{version}");
    let checksum_ok = download_file(
        &client,
        &format!("{base}/{checksum}"),
        &dir.join(checksum),
        1024,
    )
    .await;
    if !checksum_ok {
        return false;
    }
    download_file(
        &client,
        &format!("{base}/{image}"),
        &dir.join(image),
        MAX_IMAGE_SIZE,
    )
    .await
}

async fn download_file(
    client: &reqwest::Client,
    url: &str,
    destination: &Path,
    max_bytes: u64,
) -> bool {
    let Ok(response) = client.get(url).send().await else {
        return false;
    };
    if !response.status().is_success() {
        return false;
    }
    if response
        .content_length()
        .is_some_and(|length| length > max_bytes)
    {
        return false;
    }
    let Ok(mut file) = tokio::fs::File::create(destination).await else {
        return false;
    };
    let mut stream = response.bytes_stream();
    let mut written = 0_u64;
    while let Some(chunk) = stream.next().await {
        let Ok(bytes) = chunk else {
            let _ = tokio::fs::remove_file(destination).await;
            return false;
        };
        written = written.saturating_add(bytes.len() as u64);
        if written > max_bytes || file.write_all(&bytes).await.is_err() {
            let _ = tokio::fs::remove_file(destination).await;
            return false;
        }
    }
    file.flush().await.is_ok()
}

fn arm(
    stage: TempDir,
    executable: &Path,
    image: &str,
    checksum: &str,
    version: &str,
) -> Result<(), VelaError> {
    let archive = stage.path().join(image);
    let manifest = stage.path().join(checksum);
    verify_checksum(&archive, &manifest, image)?;
    let mount = stage.path().join("mount");
    fs::create_dir(&mount).map_err(io)?;
    run(
        SystemCommand::new("/usr/bin/hdiutil")
            .args(["attach", "-readonly", "-nobrowse", "-mountpoint"])
            .arg(&mount)
            .arg(&archive),
        "Could not mount the verified Vela disk image",
    )?;

    let candidate = stage.path().join(BUNDLE);
    let staged = run(
        SystemCommand::new("/usr/bin/ditto")
            .arg(mount.join(BUNDLE))
            .arg(&candidate),
        "Could not stage the Vela app bundle",
    )
    .and_then(|()| verify_bundle(&candidate, version));
    let detached = run(
        SystemCommand::new("/usr/bin/hdiutil")
            .arg("detach")
            .arg(&mount),
        "Could not unmount the Vela disk image",
    );
    if let Err(error) = detached {
        // The staging directory contains a mount point until the OS finishes detaching.
        let _ = stage.keep();
        return Err(error);
    }
    staged?;
    fs::remove_file(archive).map_err(io)?;
    fs::remove_file(manifest).map_err(io)?;

    SystemCommand::new(executable)
        .arg("--apply-update-dir")
        .arg(stage.path())
        .arg("--update-parent")
        .arg(std::process::id().to_string())
        .arg("--update-version")
        .arg(version)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(io)?;
    let _ = stage.keep();
    Ok(())
}

/// Runs in a separate process and waits for the old app to release the network and storage locks.
pub fn finish_app_update(stage: &Path, parent: u32, version: &str) -> Result<(), VelaError> {
    let version = newer_version(version)?.to_string();
    let app = running_bundle(&std::env::current_exe().map_err(io)?)?;
    let stage = fs::canonicalize(stage).map_err(io)?;
    if parent <= 1
        || app.parent() != stage.parent()
        || !stage
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(PREFIX))
    {
        return Err(unavailable("Invalid Vela update staging directory"));
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    let parent = parent.to_string();
    while SystemCommand::new("/bin/kill")
        .args(["-0", &parent])
        .stderr(Stdio::null())
        .status()
        .map_err(io)?
        .success()
    {
        if Instant::now() >= deadline {
            return Err(unavailable("Vela did not exit to complete its update"));
        }
        std::thread::sleep(Duration::from_millis(150));
    }

    let candidate = stage.join(BUNDLE);
    let backup = stage.join("Previous Vela.app");
    let outcome =
        verify_bundle(&candidate, &version).and_then(|()| fs::rename(&app, &backup).map_err(io));
    if let Err(error) = outcome {
        let _ = launch(&app);
        return Err(error);
    }
    if let Err(error) = fs::rename(&candidate, &app).map_err(io) {
        fs::rename(&backup, &app).map_err(io)?;
        launch(&app)?;
        return Err(error);
    }
    if let Err(error) = launch(&app) {
        fs::rename(&app, &candidate).map_err(io)?;
        fs::rename(&backup, &app).map_err(io)?;
        launch(&app)?;
        return Err(error);
    }
    let _ = fs::remove_dir_all(&stage);
    Ok(())
}

fn launch(app: &Path) -> Result<(), VelaError> {
    run(
        SystemCommand::new("/usr/bin/open")
            .args(["-n", "-a"])
            .arg(app),
        "Could not reopen Vela",
    )
}

fn running_bundle(executable: &Path) -> Result<PathBuf, VelaError> {
    let app = executable
        .ancestors()
        .nth(3)
        .filter(|path| path.extension().is_some_and(|ext| ext == "app"))
        .ok_or_else(|| unavailable("Open the installed Vela.app to apply updates"))?;
    fs::canonicalize(app).map_err(io)
}

fn newer_version(version: &str) -> Result<Version, VelaError> {
    let invalid = || unavailable("The release is not a newer stable Vela version");
    let current = Version::parse(env!("CARGO_PKG_VERSION")).map_err(|_| invalid())?;
    let version = Version::parse(version).map_err(|_| invalid())?;
    if !version.pre.is_empty() || !version.cmp_precedence(&current).is_gt() {
        return Err(invalid());
    }
    Ok(version)
}

fn verify_bundle(bundle: &Path, version: &str) -> Result<(), VelaError> {
    run(
        SystemCommand::new("/usr/bin/codesign")
            .args([
                "--verify",
                "--deep",
                "--strict",
                "-R=identifier \"dev.vela.app\"",
            ])
            .arg(bundle),
        "The Vela app signature is invalid",
    )?;
    verify_arch(&bundle.join("Contents/MacOS/vela"))?;
    let plist = bundle.join("Contents/Info.plist");
    let result = SystemCommand::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleShortVersionString", "raw", "-o", "-"])
        .arg(plist)
        .stderr(Stdio::null())
        .output()
        .map_err(io)?;
    if !result.status.success() || String::from_utf8_lossy(&result.stdout).trim() != version {
        return Err(unavailable(
            "The Vela app version does not match the selected release",
        ));
    }
    Ok(())
}

fn verify_arch(binary: &Path) -> Result<(), VelaError> {
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x86_64"
    };
    run(
        SystemCommand::new("/usr/bin/lipo")
            .arg(binary)
            .args(["-verify_arch", arch]),
        "The release does not match the installed architecture",
    )
}

fn verify_checksum(archive: &Path, manifest: &Path, image: &str) -> Result<(), VelaError> {
    let invalid = || unavailable("The GitHub Release disk image checksum is invalid");
    if fs::metadata(manifest).map_err(io)?.len() > 1024 {
        return Err(invalid());
    }
    let manifest = fs::read_to_string(manifest).map_err(io)?;
    let mut fields = manifest.split_whitespace();
    let digest = fields
        .next()
        .filter(|value| value.len() == 64)
        .ok_or_else(invalid)?;
    if fields.next() != Some(image) || fields.next().is_some() {
        return Err(invalid());
    }
    let mut file = File::open(archive).map_err(io)?;
    let len = file.metadata().map_err(io)?.len();
    if len == 0 || len > MAX_IMAGE_SIZE {
        return Err(invalid());
    }
    let mut hasher = Sha256::new();
    let mut chunk = [0; 65536];
    loop {
        let count = file.read(&mut chunk).map_err(io)?;
        if count == 0 {
            break;
        }
        hasher.update(&chunk[..count]);
    }
    if format!("{:x}", hasher.finalize()) != digest.to_ascii_lowercase() {
        return Err(invalid());
    }
    Ok(())
}

fn run(command: &mut SystemCommand, error: &str) -> Result<(), VelaError> {
    let status = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(io)?;
    if status.success() {
        Ok(())
    } else {
        Err(unavailable(error))
    }
}

fn io(error: std::io::Error) -> VelaError {
    VelaError::Io(error.kind().to_string())
}

fn unavailable(message: &str) -> VelaError {
    VelaError::Unavailable(message.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_digest_and_asset_name() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let image = "Vela-0.2.0-macos-arm64.dmg";
        let archive = dir.path().join(image);
        let manifest = dir.path().join("checksum");
        fs::write(&archive, b"signed-package-fixture")?;
        fs::write(
            &manifest,
            format!("{:x}  {image}\n", Sha256::digest(b"signed-package-fixture")),
        )?;
        verify_checksum(&archive, &manifest, image)?;
        assert!(verify_checksum(&archive, &manifest, "other.dmg").is_err());
        fs::write(&archive, b"modified-package")?;
        assert!(verify_checksum(&archive, &manifest, image).is_err());
        Ok(())
    }

    #[test]
    fn verifies_native_binary_architecture_with_lipo() -> Result<(), Box<dyn std::error::Error>> {
        let current = std::env::current_exe()?;
        verify_arch(&current)?;
        Ok(())
    }
}
