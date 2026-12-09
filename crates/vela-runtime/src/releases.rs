use semver::Version;
use std::{
    path::PathBuf,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{process::Command, sync::watch};
use vela_domain::VelaError;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::finish_app_update;

const REPO: &str = "nick2781/vela";
const RELEASES_API: &str = "https://api.github.com/repos/nick2781/vela/releases?per_page=20";

static CHECK_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseEntry {
    pub version: String,
    pub published_at: Option<String>,
    pub notes: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub published_at: Option<String>,
    pub notes: String,
    /// Releases newer than the currently installed version, ordered newest first.
    pub changelog: Vec<ReleaseEntry>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum AppUpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Downloading {
        release: ReleaseInfo,
        downloaded: u64,
        total: Option<u64>,
    },
    Verifying {
        release: ReleaseInfo,
    },
    ReadyToInstall {
        release: ReleaseInfo,
    },
    Installing {
        release: ReleaseInfo,
    },
    Error {
        release: Option<ReleaseInfo>,
        message: String,
    },
    Unavailable,
    OfflineDemo,
}

impl AppUpdateState {
    pub fn release(&self) -> Option<&ReleaseInfo> {
        match self {
            Self::Downloading { release, .. }
            | Self::Verifying { release }
            | Self::ReadyToInstall { release }
            | Self::Installing { release } => Some(release),
            Self::Error { release, .. } => release.as_ref(),
            Self::Idle
            | Self::Checking
            | Self::UpToDate
            | Self::Unavailable
            | Self::OfflineDemo => None,
        }
    }

    pub fn is_ready(&self) -> bool {
        matches!(self, Self::ReadyToInstall { .. })
    }
}

pub(super) fn publish(tx: &watch::Sender<Arc<AppUpdateState>>, state: AppUpdateState) {
    tx.send_replace(Arc::new(state));
}

pub(super) async fn check_and_prepare(
    updates_root: PathBuf,
    tx: watch::Sender<Arc<AppUpdateState>>,
    manual: bool,
) {
    {
        let current = tx.borrow().clone();
        match current.as_ref() {
            AppUpdateState::Downloading { .. }
            | AppUpdateState::Verifying { .. }
            | AppUpdateState::Installing { .. } => return,
            AppUpdateState::ReadyToInstall { .. } if !manual => return,
            _ => {}
        }
    }
    if CHECK_IN_FLIGHT.swap(true, Ordering::AcqRel) {
        return;
    }
    let result = run_check_and_prepare(updates_root, &tx, manual).await;
    CHECK_IN_FLIGHT.store(false, Ordering::Release);
    if let Err(error) = result {
        let release = tx.borrow().release().cloned();
        if manual {
            publish(
                &tx,
                AppUpdateState::Error {
                    release,
                    message: error.to_string(),
                },
            );
        } else {
            tracing::debug!(%error, "background update check failed");
            if matches!(
                tx.borrow().as_ref(),
                AppUpdateState::Checking
                    | AppUpdateState::Downloading { .. }
                    | AppUpdateState::Verifying { .. }
            ) {
                publish(&tx, AppUpdateState::Idle);
            }
        }
    }
}

async fn run_check_and_prepare(
    updates_root: PathBuf,
    tx: &watch::Sender<Arc<AppUpdateState>>,
    manual: bool,
) -> Result<(), VelaError> {
    let previously_ready = match tx.borrow().as_ref() {
        AppUpdateState::ReadyToInstall { release } => Some(release.clone()),
        _ => None,
    };
    if manual && previously_ready.is_none() {
        publish(tx, AppUpdateState::Checking);
    }

    let payload = match fetch_latest_http().await {
        Some(payload) => Some(payload),
        None => fetch_latest_gh().await,
    };
    let Some(payload) = payload else {
        if let Some(release) = previously_ready {
            publish(tx, AppUpdateState::ReadyToInstall { release });
        } else if manual {
            publish(tx, AppUpdateState::Unavailable);
        }
        return Ok(());
    };

    let Some(parsed) = parse_release_payload(env!("CARGO_PKG_VERSION"), &payload) else {
        if manual && previously_ready.is_none() {
            publish(tx, AppUpdateState::Unavailable);
        }
        return Ok(());
    };

    let Some(release) = parsed else {
        #[cfg(target_os = "macos")]
        macos::prune_cache(&updates_root, None).await;
        publish(tx, AppUpdateState::UpToDate);
        return Ok(());
    };

    #[cfg(target_os = "macos")]
    {
        macos::prepare_cached(&updates_root, &release, tx).await?;
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = &updates_root;
    }
    publish(tx, AppUpdateState::ReadyToInstall { release });
    Ok(())
}

pub(super) async fn install(
    updates_root: PathBuf,
    version: &str,
    tx: watch::Sender<Arc<AppUpdateState>>,
) -> Result<(), VelaError> {
    #[cfg(target_os = "macos")]
    {
        let release = tx
            .borrow()
            .release()
            .filter(|info| info.version == version)
            .cloned()
            .unwrap_or_else(|| ReleaseInfo {
                version: version.to_owned(),
                published_at: None,
                notes: String::new(),
                changelog: Vec::new(),
            });
        let result = macos::install(&updates_root, &release, &tx).await;
        if let Err(error) = &result {
            publish(
                &tx,
                AppUpdateState::Error {
                    release: Some(release),
                    message: error.to_string(),
                },
            );
        }
        result
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (updates_root, version, tx);
        Err(VelaError::Unavailable(
            "Automatic Vela updates are supported on macOS".into(),
        ))
    }
}

async fn fetch_latest_http() -> Option<String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .user_agent(format!("Vela/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .ok()?;
    let response = client
        .get(RELEASES_API)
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
                &format!("repos/{REPO}/releases?per_page=20"),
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

/// Returns `Some(Some(ReleaseInfo))` when newer, `Some(None)` when up-to-date, `None` when invalid.
fn parse_release_payload(installed: &str, payload: &str) -> Option<Option<ReleaseInfo>> {
    let installed_ver = Version::parse(installed).ok()?;
    let json: serde_json::Value = serde_json::from_str(payload).ok()?;
    let items: Vec<&serde_json::Value> = if let Some(list) = json.as_array() {
        list.iter().collect()
    } else if json.is_object() {
        vec![&json]
    } else {
        return None;
    };

    let mut valid_seen = false;
    let mut newer: Vec<(Version, ReleaseEntry)> = Vec::new();
    for item in items {
        if item
            .get("draft")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false)
            || item
                .get("prerelease")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
        {
            continue;
        }
        let Some(tag) = item
            .get("tag_name")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
        else {
            continue;
        };
        let Some(version) = tag.strip_prefix('v').and_then(|t| Version::parse(t).ok()) else {
            continue;
        };
        valid_seen = true;
        if version.cmp_precedence(&installed_ver).is_gt() {
            let published_at = item
                .get("published_at")
                .and_then(serde_json::Value::as_str)
                .and_then(|value| value.split('T').next())
                .filter(|value| !value.is_empty())
                .map(ToOwned::to_owned);
            let notes = item
                .get("body")
                .and_then(serde_json::Value::as_str)
                .map(clean_release_notes)
                .unwrap_or_default();
            newer.push((
                version.clone(),
                ReleaseEntry {
                    version: version.to_string(),
                    published_at,
                    notes,
                },
            ));
        }
    }

    if !valid_seen {
        return None;
    }
    if newer.is_empty() {
        return Some(None);
    }

    // Newest version first, oldest intermediate version last.
    newer.sort_by(|(a, _), (b, _)| b.cmp_precedence(a));
    let mut changelog: Vec<ReleaseEntry> = Vec::with_capacity(newer.len());
    for (_, entry) in newer {
        if !changelog.iter().any(|seen| seen.version == entry.version) {
            changelog.push(entry);
        }
    }
    let latest = changelog.first()?.clone();
    Some(Some(ReleaseInfo {
        version: latest.version,
        published_at: latest.published_at,
        notes: latest.notes,
        changelog,
    }))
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

#[cfg(test)]
fn compare(
    installed: &str,
    tag: &str,
    published_at: Option<String>,
    notes: String,
) -> Option<Option<ReleaseInfo>> {
    let (Ok(installed), Some(latest)) = (
        Version::parse(installed),
        tag.strip_prefix('v')
            .and_then(|tag| Version::parse(tag).ok()),
    ) else {
        return None;
    };
    if latest.cmp_precedence(&installed).is_gt() {
        let entry = ReleaseEntry {
            version: latest.to_string(),
            published_at: published_at.clone(),
            notes: notes.clone(),
        };
        Some(Some(ReleaseInfo {
            version: latest.to_string(),
            published_at,
            notes,
            changelog: vec![entry],
        }))
    } else {
        Some(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_release_versions_by_semantic_precedence() {
        assert!(matches!(
            compare("0.9.0", "v0.10.0", None, String::new()),
            Some(Some(info)) if info.version == "0.10.0"
        ));
        assert!(matches!(
            compare("0.1.0-rc.1", "v0.1.0", None, String::new()),
            Some(Some(_))
        ));
        assert_eq!(
            compare("0.1.0", "v0.1.0+build", None, String::new()),
            Some(None)
        );
        assert_eq!(compare("0.2.0", "v0.1.0", None, String::new()), Some(None));
        assert_eq!(compare("0.1.0", "latest", None, String::new()), None);
    }

    #[test]
    fn parses_release_notes_and_strips_artifact_sections() {
        let payload = serde_json::json!({
            "tag_name": "v0.3.4",
            "published_at": "2026-12-08T12:30:00Z",
            "body": "## 更新亮点\n- 修复 Cmd + W 关闭窗口\n\n## macOS Artifacts\n- `Vela-0.3.4-macos-arm64.dmg`\n"
        })
        .to_string();
        let parsed = parse_release_payload("0.3.1", &payload);
        let expected_notes = "## 更新亮点\n- 修复 Cmd + W 关闭窗口".to_owned();
        assert_eq!(
            parsed,
            Some(Some(ReleaseInfo {
                version: "0.3.4".into(),
                published_at: Some("2026-12-08".into()),
                notes: expected_notes.clone(),
                changelog: vec![ReleaseEntry {
                    version: "0.3.4".into(),
                    published_at: Some("2026-12-08".into()),
                    notes: expected_notes,
                }],
            }))
        );
    }

    #[test]
    fn aggregates_multiple_releases_newest_first_and_skips_drafts() -> Result<(), &'static str> {
        let payload = serde_json::json!([
            {
                "tag_name": "v0.3.12",
                "published_at": "2026-12-09T09:00:00Z",
                "draft": false,
                "prerelease": false,
                "body": "## Highlights\n- Feature B"
            },
            {
                "tag_name": "v0.3.14",
                "published_at": "2026-12-09T11:00:00Z",
                "draft": true,
                "prerelease": false,
                "body": "## Draft\n- Hidden"
            },
            {
                "tag_name": "v0.3.13",
                "published_at": "2026-12-09T10:00:00Z",
                "draft": false,
                "prerelease": false,
                "body": "## Highlights\n- Feature C\n\n## Checksums (SHA-256)\n```\nabc\n```"
            },
            {
                "tag_name": "v0.3.11",
                "published_at": "2026-12-09T08:00:00Z",
                "draft": false,
                "prerelease": false,
                "body": "## Highlights\n- Installed A"
            }
        ])
        .to_string();
        let parsed = parse_release_payload("0.3.11", &payload)
            .flatten()
            .ok_or("expected newer release")?;
        assert_eq!(parsed.version, "0.3.13");
        let versions: Vec<&str> = parsed
            .changelog
            .iter()
            .map(|entry| entry.version.as_str())
            .collect();
        assert_eq!(versions, vec!["0.3.13", "0.3.12"]);
        assert_eq!(parsed.changelog[0].notes, "## Highlights\n- Feature C");
        assert_eq!(parsed.changelog[1].notes, "## Highlights\n- Feature B");
        Ok(())
    }
}
