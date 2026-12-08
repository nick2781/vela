use semver::Version;
use std::{path::PathBuf, process::Stdio, time::Duration};
use tokio::process::Command;
use vela_domain::VelaError;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::finish_app_update;

const REPO: &str = "nick2781/vela";
const LATEST_RELEASE_API: &str = "https://api.github.com/repos/nick2781/vela/releases/latest";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub published_at: Option<String>,
    pub notes: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppUpdate {
    UpToDate,
    Available(ReleaseInfo),
    Unavailable,
    OfflineDemo,
}

pub(super) async fn check() -> AppUpdate {
    if let Some(payload) = fetch_latest_http().await
        && let Some(update) = parse_release_payload(env!("CARGO_PKG_VERSION"), &payload)
    {
        return update;
    }
    if let Some(payload) = fetch_latest_gh().await
        && let Some(update) = parse_release_payload(env!("CARGO_PKG_VERSION"), &payload)
    {
        return update;
    }
    AppUpdate::Unavailable
}

async fn fetch_latest_http() -> Option<String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .user_agent(format!("Vela/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .ok()?;
    let response = client
        .get(LATEST_RELEASE_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    response.text().await.ok()
}

async fn fetch_latest_gh() -> Option<String> {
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
                &format!("repos/{REPO}/releases/latest"),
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
    {
        return String::from_utf8(output.stdout).ok();
    }
    None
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

fn parse_release_payload(installed: &str, payload: &str) -> Option<AppUpdate> {
    let json: serde_json::Value = serde_json::from_str(payload).ok()?;
    let tag = json.get("tag_name")?.as_str()?.trim();
    let published_at = json
        .get("published_at")
        .and_then(serde_json::Value::as_str)
        .and_then(|value| value.split('T').next())
        .filter(|value| !value.is_empty())
        .map(ToOwned::to_owned);
    let notes = json
        .get("body")
        .and_then(serde_json::Value::as_str)
        .map(clean_release_notes)
        .unwrap_or_default();
    Some(compare(installed, tag, published_at, notes))
}

fn clean_release_notes(raw: &str) -> String {
    let mut kept = Vec::new();
    let mut skip_section = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(heading) = trimmed.strip_prefix('#') {
            let title = heading.trim_start_matches('#').trim().to_ascii_lowercase();
            skip_section = title.contains("artifact")
                || title.contains("checksum")
                || title.contains("sha256")
                || title.contains("安装包")
                || title.contains("校验");
            if skip_section {
                continue;
            }
        }
        if skip_section {
            continue;
        }
        kept.push(line.trim_end());
    }
    kept.join("\n").trim().to_owned()
}

fn compare(installed: &str, tag: &str, published_at: Option<String>, notes: String) -> AppUpdate {
    let (Ok(installed), Some(latest)) = (
        Version::parse(installed),
        tag.strip_prefix('v')
            .and_then(|tag| Version::parse(tag).ok()),
    ) else {
        return AppUpdate::Unavailable;
    };
    if latest.cmp_precedence(&installed).is_gt() {
        AppUpdate::Available(ReleaseInfo {
            version: latest.to_string(),
            published_at,
            notes,
        })
    } else {
        AppUpdate::UpToDate
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_release_versions_by_semantic_precedence() {
        assert!(matches!(
            compare("0.9.0", "v0.10.0", None, String::new()),
            AppUpdate::Available(info) if info.version == "0.10.0"
        ));
        assert!(matches!(
            compare("0.1.0-rc.1", "v0.1.0", None, String::new()),
            AppUpdate::Available(_)
        ));
        assert!(matches!(
            compare("0.1.0", "v0.1.0+build", None, String::new()),
            AppUpdate::UpToDate
        ));
        assert!(matches!(
            compare("0.2.0", "v0.1.0", None, String::new()),
            AppUpdate::UpToDate
        ));
        assert!(matches!(
            compare("0.1.0", "latest", None, String::new()),
            AppUpdate::Unavailable
        ));
    }

    #[test]
    fn parses_release_notes_and_strips_artifact_sections() {
        let payload = serde_json::json!({
            "tag_name": "v0.3.3",
            "published_at": "2026-12-08T12:30:00Z",
            "body": "## 更新亮点\n- 修复 Cmd + W 关闭窗口\n\n## macOS Artifacts\n- `Vela-0.3.3-macos-arm64.dmg`\n"
        })
        .to_string();
        let parsed = parse_release_payload("0.3.1", &payload);
        assert_eq!(
            parsed,
            Some(AppUpdate::Available(ReleaseInfo {
                version: "0.3.3".into(),
                published_at: Some("2026-12-08".into()),
                notes: "## 更新亮点\n- 修复 Cmd + W 关闭窗口".into(),
            }))
        );
    }
}
