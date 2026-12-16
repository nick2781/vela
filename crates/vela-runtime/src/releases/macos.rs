use super::{AppUpdateState, REPO, ReleaseInfo, github_cli, publish};
use futures_util::StreamExt as _;
use semver::Version;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::Read as _,
    path::{Path, PathBuf},
    process::{Command as SystemCommand, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tempfile::TempDir;
use tokio::{io::AsyncWriteExt as _, sync::watch};
use vela_domain::VelaError;

const PREFIX: &str = ".vela-update-";
const MAX_IMAGE_SIZE: u64 = 512 * 1024 * 1024;
const BUNDLE: &str = "Vela.app";
static UPDATE_ARMED: AtomicBool = AtomicBool::new(false);

fn arch_label() -> &'static str {
    if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    }
}

fn asset_names(version: &Version) -> (String, String) {
    let image = format!("Vela-{version}-macos-{}.dmg", arch_label());
    let checksum = format!("{image}.sha256");
    (image, checksum)
}

fn cached_archive_paths(updates_root: &Path, version: &Version) -> (PathBuf, PathBuf, String) {
    let (image, checksum) = asset_names(version);
    let cache_dir = updates_root.join(format!("v{version}"));
    (cache_dir.join(&image), cache_dir.join(&checksum), image)
}

pub(super) fn verified_cached_archive(
    updates_root: &Path,
    version: &Version,
) -> Option<(PathBuf, PathBuf)> {
    let (archive, manifest, image) = cached_archive_paths(updates_root, version);
    if archive.is_file()
        && manifest.is_file()
        && verify_checksum(&archive, &manifest, &image).is_ok()
    {
        Some((archive, manifest))
    } else {
        None
    }
}

pub(super) fn verified_cached_archive_for_str(
    updates_root: &Path,
    version: &str,
) -> Option<(PathBuf, PathBuf)> {
    let version = newer_version(version).ok()?;
    verified_cached_archive(updates_root, &version)
}

pub(super) async fn prune_cache(updates_root: &Path, keep_version: Option<&str>) {
    let root = updates_root.to_path_buf();
    let keep = keep_version.map(|v| format!("v{v}"));
    let _ = crate::live::disk(move || {
        let Ok(entries) = fs::read_dir(&root) else {
            return Ok(());
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let keep_entry = keep.as_deref().is_some_and(|k| name.to_str() == Some(k));
            if !keep_entry {
                let path = entry.path();
                if path.is_dir() {
                    let _ = fs::remove_dir_all(path);
                } else {
                    let _ = fs::remove_file(path);
                }
            }
        }
        Ok(())
    })
    .await;
}

/// Downloads and verifies the release DMG + checksum into `<updates_root>/v{version}/`
/// with live progress updates on `tx`. Reuses an already-verified cached DMG if present.
pub(super) async fn prepare_cached(
    updates_root: &Path,
    release: &ReleaseInfo,
    tx: &watch::Sender<Arc<AppUpdateState>>,
) -> Result<(PathBuf, PathBuf), VelaError> {
    let version = newer_version(&release.version)?;
    let (image, checksum) = asset_names(&version);
    let cache_dir = updates_root.join(format!("v{version}"));
    let archive_path = cache_dir.join(&image);
    let manifest_path = cache_dir.join(&checksum);
    let version_label = version.to_string();

    let cached = {
        let root = updates_root.to_path_buf();
        let ver = version.clone();
        crate::live::disk(move || Ok(verified_cached_archive(&root, &ver)))
            .await
            .ok()
            .flatten()
    };
    if let Some(paths) = cached {
        prune_cache(updates_root, Some(&version_label)).await;
        return Ok(paths);
    }

    tokio::fs::create_dir_all(&cache_dir).await.map_err(io)?;

    let temp_dir = {
        let parent = cache_dir.clone();
        crate::live::disk(move || {
            tempfile::Builder::new()
                .prefix(".download-")
                .tempdir_in(parent)
                .map_err(io)
        })
        .await?
    };

    publish(
        tx,
        AppUpdateState::Downloading {
            release: release.clone(),
            downloaded: 0,
            total: None,
        },
    );

    if !download_release_http(&version, &image, &checksum, temp_dir.path(), release, tx).await {
        let download = tokio::time::timeout(
            Duration::from_secs(300),
            tokio::process::Command::new(github_cli().await)
                .args([
                    "release",
                    "download",
                    &format!("v{version}"),
                    "--repo",
                    &format!("github.com/{REPO}"),
                    "--clobber",
                ])
                .args(["--pattern", &image, "--pattern", &checksum, "--dir"])
                .arg(temp_dir.path())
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

    publish(
        tx,
        AppUpdateState::Verifying {
            release: release.clone(),
        },
    );

    let version_str = version_label.clone();
    let archive_dest = archive_path.clone();
    let manifest_dest = manifest_path.clone();
    crate::live::disk(move || {
        let downloaded_archive = temp_dir.path().join(&image);
        let downloaded_manifest = temp_dir.path().join(&checksum);
        verify_checksum(&downloaded_archive, &downloaded_manifest, &image)?;
        verify_dmg_contents(&downloaded_archive, temp_dir.path(), &version_str)?;
        fs::rename(&downloaded_manifest, &manifest_dest).map_err(io)?;
        fs::rename(&downloaded_archive, &archive_dest).map_err(io)?;
        Ok(())
    })
    .await?;

    prune_cache(updates_root, Some(&version_label)).await;
    Ok((archive_path, manifest_path))
}

pub(super) async fn install(
    updates_root: &Path,
    release: &ReleaseInfo,
    tx: &watch::Sender<Arc<AppUpdateState>>,
) -> Result<(), VelaError> {
    let version = newer_version(&release.version)?;
    if UPDATE_ARMED.swap(true, Ordering::AcqRel) {
        return Err(unavailable("An update is already in progress"));
    }
    let result = prepare_and_arm(updates_root, &version, release, tx).await;
    if result.is_err() {
        UPDATE_ARMED.store(false, Ordering::Release);
    }
    result
}

async fn prepare_and_arm(
    updates_root: &Path,
    version: &Version,
    release: &ReleaseInfo,
    tx: &watch::Sender<Arc<AppUpdateState>>,
) -> Result<(), VelaError> {
    let (archive_path, manifest_path) = prepare_cached(updates_root, release, tx).await?;
    publish(
        tx,
        AppUpdateState::Installing {
            release: release.clone(),
        },
    );
    let executable = std::env::current_exe().map_err(io)?;
    let app = running_bundle(&executable)?;
    let parent = app
        .parent()
        .ok_or_else(|| unavailable("Vela's app folder is unavailable"))?
        .to_path_buf();
    let stage = crate::live::disk(move || {
        tempfile::Builder::new()
            .prefix(PREFIX)
            .tempdir_in(parent)
            .map_err(io)
    })
    .await?;
    let (image, _) = asset_names(version);
    let version_str = version.to_string();
    crate::live::disk(move || {
        arm(
            stage,
            &executable,
            &archive_path,
            &manifest_path,
            &image,
            &version_str,
        )
    })
    .await
}

async fn download_release_http(
    version: &Version,
    image: &str,
    checksum: &str,
    dir: &Path,
    release: &ReleaseInfo,
    tx: &watch::Sender<Arc<AppUpdateState>>,
) -> bool {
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
        None,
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
        Some((release, tx)),
    )
    .await
}

async fn download_file(
    client: &reqwest::Client,
    url: &str,
    destination: &Path,
    max_bytes: u64,
    progress: Option<(&ReleaseInfo, &watch::Sender<Arc<AppUpdateState>>)>,
) -> bool {
    let Ok(response) = client.get(url).send().await else {
        return false;
    };
    if !response.status().is_success() {
        return false;
    }
    let total = response.content_length();
    if total.is_some_and(|length| length > max_bytes) {
        return false;
    }
    let Ok(mut file) = tokio::fs::File::create(destination).await else {
        return false;
    };
    if let Some((release, tx)) = progress {
        publish(
            tx,
            AppUpdateState::Downloading {
                release: release.clone(),
                downloaded: 0,
                total,
            },
        );
    }
    let mut stream = response.bytes_stream();
    let mut written = 0_u64;
    let mut last_report = Instant::now();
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
        if let Some((release, tx)) = progress
            && (last_report.elapsed() >= Duration::from_millis(60)
                || total.is_some_and(|length| written >= length))
        {
            last_report = Instant::now();
            publish(
                tx,
                AppUpdateState::Downloading {
                    release: release.clone(),
                    downloaded: written,
                    total,
                },
            );
        }
    }
    if let Some((release, tx)) = progress {
        publish(
            tx,
            AppUpdateState::Downloading {
                release: release.clone(),
                downloaded: written,
                total: total.or(Some(written)),
            },
        );
    }
    file.flush().await.is_ok()
}

fn verify_dmg_contents(archive: &Path, scratch: &Path, version: &str) -> Result<(), VelaError> {
    let mount = scratch.join("verify-mount");
    fs::create_dir(&mount).map_err(io)?;
    run(
        SystemCommand::new("/usr/bin/hdiutil")
            .args(["attach", "-readonly", "-nobrowse", "-mountpoint"])
            .arg(&mount)
            .arg(archive),
        "Could not mount the verified Vela disk image",
    )?;
    let verified = verify_bundle(&mount.join(BUNDLE), version);
    let detached = run(
        SystemCommand::new("/usr/bin/hdiutil")
            .arg("detach")
            .arg(&mount),
        "Could not unmount the Vela disk image",
    );
    let _ = fs::remove_dir(&mount);
    detached?;
    verified
}

fn arm(
    stage: TempDir,
    executable: &Path,
    archive: &Path,
    manifest: &Path,
    image: &str,
    version: &str,
) -> Result<(), VelaError> {
    verify_checksum(archive, manifest, image)?;
    let mount = stage.path().join("mount");
    fs::create_dir(&mount).map_err(io)?;
    run(
        SystemCommand::new("/usr/bin/hdiutil")
            .args(["attach", "-readonly", "-nobrowse", "-mountpoint"])
            .arg(&mount)
            .arg(archive),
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

    #[test]
    fn prepare_cached_reuses_verified_dmg_without_downloading()
    -> Result<(), Box<dyn std::error::Error>> {
        let updates_root = tempfile::tempdir()?;
        let version = Version::parse("99.0.0")?;
        let (archive, manifest, image) = cached_archive_paths(updates_root.path(), &version);
        if let Some(parent) = archive.parent() {
            fs::create_dir_all(parent)?;
        }
        let stale_dir = updates_root.path().join("v98.0.0");
        fs::create_dir_all(&stale_dir)?;

        let payload = b"verified-vela-dmg-fixture";
        fs::write(&archive, payload)?;
        fs::write(
            &manifest,
            format!("{:x}  {image}\n", Sha256::digest(payload)),
        )?;

        assert_eq!(
            verified_cached_archive(updates_root.path(), &version),
            Some((archive.clone(), manifest.clone()))
        );

        let release = ReleaseInfo {
            version: "99.0.0".into(),
            published_at: Some("2026-12-16".into()),
            notes: "Cached release".into(),
            changelog: Vec::new(),
        };
        let (tx, rx) = watch::channel(Arc::new(AppUpdateState::Idle));
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (got_archive, got_manifest) =
            rt.block_on(prepare_cached(updates_root.path(), &release, &tx))?;
        assert_eq!(got_archive, archive);
        assert_eq!(got_manifest, manifest);
        // No Downloading or Verifying transitions occurred because cache hit directly.
        assert_eq!(*rx.borrow(), Arc::new(AppUpdateState::Idle));
        // Older cached version directory was pruned.
        assert!(!stale_dir.exists());

        // Corrupted DMG must be rejected by verified_cached_archive.
        fs::write(&archive, b"tampered-dmg-bytes")?;
        assert_eq!(verified_cached_archive(updates_root.path(), &version), None);
        Ok(())
    }
}
