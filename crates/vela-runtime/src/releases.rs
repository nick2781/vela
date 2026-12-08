use semver::Version;
use std::{path::PathBuf, process::Stdio, time::Duration};
use tokio::process::Command;
use vela_domain::VelaError;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::finish_app_update;

pub enum AppUpdate {
    UpToDate,
    Available(String),
    Unavailable,
    OfflineDemo,
}

pub(super) async fn check() -> AppUpdate {
    // Let gh handle its own credentials for the private release repository.
    let mut command = Command::new(github_cli().await);
    #[cfg(target_os = "windows")]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let result = tokio::time::timeout(
        Duration::from_secs(8),
        command
            .args([
                "api",
                "--hostname",
                "github.com",
                "repos/nick2781/vela/releases/latest",
                "--jq",
                ".tag_name",
            ])
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await;
    if let Ok(Ok(output)) = result
        && output.status.success()
        && let Ok(tag) = std::str::from_utf8(&output.stdout)
    {
        return compare(env!("CARGO_PKG_VERSION"), tag.trim());
    }
    AppUpdate::Unavailable
}

pub(super) async fn install(version: &str) -> Result<(), VelaError> {
    #[cfg(target_os = "macos")]
    return macos::install(version).await;
    #[cfg(not(target_os = "macos"))]
    {
        let _ = version;
        Err(VelaError::Unavailable(
            "Automatic Vela updates are supported on macOS".into(),
        ))
    }
}

async fn github_cli() -> PathBuf {
    // Finder can launch the app with a PATH that excludes Homebrew.
    #[cfg(target_os = "macos")]
    for path in ["/opt/homebrew/bin/gh", "/usr/local/bin/gh"] {
        if tokio::fs::try_exists(path).await.unwrap_or(false) {
            return path.into();
        }
    }
    PathBuf::from("gh")
}

fn compare(installed: &str, tag: &str) -> AppUpdate {
    let (Ok(installed), Some(latest)) = (
        Version::parse(installed),
        tag.strip_prefix('v')
            .and_then(|tag| Version::parse(tag).ok()),
    ) else {
        return AppUpdate::Unavailable;
    };
    if latest.cmp_precedence(&installed).is_gt() {
        AppUpdate::Available(latest.to_string())
    } else {
        AppUpdate::UpToDate
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_release_versions_by_semantic_precedence() {
        assert!(
            matches!(compare("0.9.0", "v0.10.0"), AppUpdate::Available(version) if version == "0.10.0")
        );
        assert!(matches!(
            compare("0.1.0-rc.1", "v0.1.0"),
            AppUpdate::Available(_)
        ));
        assert!(matches!(
            compare("0.1.0", "v0.1.0+build"),
            AppUpdate::UpToDate
        ));
        assert!(matches!(compare("0.2.0", "v0.1.0"), AppUpdate::UpToDate));
        assert!(matches!(compare("0.1.0", "latest"), AppUpdate::Unavailable));
    }
}
