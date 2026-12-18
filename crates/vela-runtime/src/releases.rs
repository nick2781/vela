use semver::Version;
use std::{
    path::{Path, PathBuf},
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
    /// A newer version was found during a manual check and awaits user confirmation to download.
    Available {
        release: ReleaseInfo,
    },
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
            Self::Available { release }
            | Self::Downloading { release, .. }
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

    pub fn is_available(&self) -> bool {
        matches!(self, Self::Available { .. })
    }

    pub fn is_ready(&self) -> bool {
        matches!(self, Self::ReadyToInstall { .. })
    }

    pub fn is_downloading(&self) -> bool {
        matches!(self, Self::Downloading { .. })
    }

    pub fn is_in_progress(&self) -> bool {
        matches!(
            self,
            Self::Checking
                | Self::Downloading { .. }
                | Self::Verifying { .. }
                | Self::Installing { .. }
        )
    }

    pub fn progress_fraction(&self) -> Option<f32> {
        match self {
            Self::Downloading {
                downloaded,
                total: Some(total),
                ..
            } if *total > 0 => {
                Some(((*downloaded as f64) / (*total as f64)).clamp(0.0, 1.0) as f32)
            }
            _ => None,
        }
    }
}

pub(super) fn publish(tx: &watch::Sender<Arc<AppUpdateState>>, state: AppUpdateState) {
    tx.send_if_modified(|current| {
        if current.as_ref() == &state {
            false
        } else {
            *current = Arc::new(state);
            true
        }
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CachedReleaseAction {
    ReuseCached,
    PrepareLatest,
}

fn is_newer_version(candidate: &str, current: &str) -> bool {
    match (Version::parse(candidate), Version::parse(current)) {
        (Ok(candidate), Ok(current)) => candidate.cmp_precedence(&current).is_gt(),
        _ => false,
    }
}

fn decide_cached_release_action(
    previously_ready: Option<&ReleaseInfo>,
    latest: &ReleaseInfo,
    latest_cached_valid: bool,
    prev_cached_valid: bool,
) -> CachedReleaseAction {
    if let Some(prev) = previously_ready {
        if is_newer_version(&latest.version, &prev.version) {
            return if latest_cached_valid {
                CachedReleaseAction::ReuseCached
            } else {
                CachedReleaseAction::PrepareLatest
            };
        }
        if latest.version == prev.version {
            return if latest_cached_valid {
                CachedReleaseAction::ReuseCached
            } else {
                CachedReleaseAction::PrepareLatest
            };
        }
        if is_newer_version(&prev.version, &latest.version) && prev_cached_valid {
            return CachedReleaseAction::ReuseCached;
        }
    }
    if latest_cached_valid {
        CachedReleaseAction::ReuseCached
    } else {
        CachedReleaseAction::PrepareLatest
    }
}

async fn check_cached_valid(updates_root: &Path, version: &str) -> bool {
    #[cfg(target_os = "macos")]
    {
        let root = updates_root.to_path_buf();
        let version = version.to_owned();
        crate::live::disk(move || {
            Ok(macos::verified_cached_archive_for_str(&root, &version).is_some())
        })
        .await
        .unwrap_or(false)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (updates_root, version);
        true
    }
}

fn version_matches(skipped: Option<&str>, candidate: &str) -> bool {
    fn norm(s: &str) -> &str {
        s.trim().trim_start_matches(['v', 'V'])
    }
    let Some(skipped) = skipped else {
        return false;
    };
    let s = norm(skipped);
    !s.is_empty() && s == norm(candidate)
}

pub(super) async fn check_and_prepare(
    updates_root: PathBuf,
    tx: watch::Sender<Arc<AppUpdateState>>,
    manual: bool,
    skipped_version: Option<String>,
) {
    let previously_ready = {
        let current = tx.borrow().clone();
        match current.as_ref() {
            AppUpdateState::Downloading { .. }
            | AppUpdateState::Verifying { .. }
            | AppUpdateState::Installing { .. } => return,
            AppUpdateState::ReadyToInstall { release } => Some(release.clone()),
            _ => None,
        }
    };
    if CHECK_IN_FLIGHT.swap(true, Ordering::AcqRel) {
        return;
    }
    let result = run_check_and_prepare(
        &updates_root,
        &tx,
        manual,
        previously_ready.as_ref(),
        skipped_version.as_deref(),
    )
    .await;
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
                if let Some(prev) = previously_ready
                    && check_cached_valid(&updates_root, &prev.version).await
                {
                    publish(&tx, AppUpdateState::ReadyToInstall { release: prev });
                } else {
                    publish(&tx, AppUpdateState::Idle);
                }
            }
        }
    }
}

pub(super) async fn download(
    updates_root: PathBuf,
    version: &str,
    tx: watch::Sender<Arc<AppUpdateState>>,
) {
    let release = {
        let current = tx.borrow().clone();
        if matches!(
            current.as_ref(),
            AppUpdateState::Downloading { .. }
                | AppUpdateState::Verifying { .. }
                | AppUpdateState::Installing { .. }
        ) {
            return;
        }
        current
            .release()
            .filter(|info| info.version == version)
            .cloned()
            .unwrap_or_else(|| ReleaseInfo {
                version: version.to_owned(),
                published_at: None,
                notes: String::new(),
                changelog: Vec::new(),
            })
    };
    if CHECK_IN_FLIGHT.swap(true, Ordering::AcqRel) {
        return;
    }
    let result: Result<(), VelaError> = async {
        if !check_cached_valid(&updates_root, &release.version).await {
            #[cfg(target_os = "macos")]
            {
                macos::prepare_cached(&updates_root, &release, &tx).await?;
            }
        } else {
            #[cfg(target_os = "macos")]
            macos::prune_cache(&updates_root, Some(&release.version)).await;
        }
        if !matches!(tx.borrow().as_ref(), AppUpdateState::Installing { .. }) {
            publish(
                &tx,
                AppUpdateState::ReadyToInstall {
                    release: release.clone(),
                },
            );
        }
        Ok(())
    }
    .await;
    CHECK_IN_FLIGHT.store(false, Ordering::Release);
    if let Err(error) = result {
        publish(
            &tx,
            AppUpdateState::Error {
                release: Some(release),
                message: error.to_string(),
            },
        );
    }
}

async fn run_check_and_prepare(
    updates_root: &Path,
    tx: &watch::Sender<Arc<AppUpdateState>>,
    manual: bool,
    previously_ready: Option<&ReleaseInfo>,
    skipped_version: Option<&str>,
) -> Result<(), VelaError> {
    if manual && previously_ready.is_none() {
        publish(tx, AppUpdateState::Checking);
    }

    let payload = match fetch_latest_http().await {
        Some(payload) => Some(payload),
        None => fetch_latest_gh().await,
    };
    let Some(payload) = payload else {
        if let Some(release) = previously_ready {
            publish(
                tx,
                AppUpdateState::ReadyToInstall {
                    release: release.clone(),
                },
            );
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
        if !matches!(tx.borrow().as_ref(), AppUpdateState::Installing { .. }) {
            #[cfg(target_os = "macos")]
            macos::prune_cache(updates_root, None).await;
            publish(tx, AppUpdateState::UpToDate);
        }
        return Ok(());
    };

    if let Some(prev) = previously_ready
        && is_newer_version(&prev.version, &release.version)
        && check_cached_valid(updates_root, &prev.version).await
    {
        return Ok(());
    }

    let latest_cached_valid = check_cached_valid(updates_root, &release.version).await;
    let prev_cached_valid = match previously_ready {
        Some(prev) if prev.version == release.version => latest_cached_valid,
        Some(prev) => check_cached_valid(updates_root, &prev.version).await,
        None => false,
    };
    let action = decide_cached_release_action(
        previously_ready,
        &release,
        latest_cached_valid,
        prev_cached_valid,
    );

    if action == CachedReleaseAction::PrepareLatest {
        if manual || version_matches(skipped_version, &release.version) {
            if !matches!(tx.borrow().as_ref(), AppUpdateState::Installing { .. }) {
                publish(tx, AppUpdateState::Available { release });
            }
            return Ok(());
        }
        #[cfg(target_os = "macos")]
        {
            macos::prepare_cached(updates_root, &release, tx).await?;
        }
    } else {
        #[cfg(target_os = "macos")]
        macos::prune_cache(updates_root, Some(&release.version)).await;
    }

    if !matches!(tx.borrow().as_ref(), AppUpdateState::Installing { .. }) {
        publish(tx, AppUpdateState::ReadyToInstall { release });
    }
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

    fn sample_release(version: &str) -> ReleaseInfo {
        ReleaseInfo {
            version: version.into(),
            published_at: Some("2026-12-16".into()),
            notes: "Release notes".into(),
            changelog: Vec::new(),
        }
    }

    #[test]
    fn app_update_state_helpers_report_progress_and_status() {
        let rel = sample_release("1.3.1");

        assert!(!AppUpdateState::Idle.is_in_progress());
        assert!(!AppUpdateState::Idle.is_downloading());
        assert!(!AppUpdateState::Idle.is_ready());
        assert_eq!(AppUpdateState::Idle.progress_fraction(), None);

        assert!(AppUpdateState::Checking.is_in_progress());
        assert!(!AppUpdateState::Checking.is_downloading());
        assert!(!AppUpdateState::Checking.is_ready());
        assert_eq!(AppUpdateState::Checking.progress_fraction(), None);

        let downloading = AppUpdateState::Downloading {
            release: rel.clone(),
            downloaded: 48_600_000,
            total: Some(74_200_000),
        };
        assert!(downloading.is_in_progress());
        assert!(downloading.is_downloading());
        assert!(!downloading.is_ready());
        let fraction = downloading.progress_fraction().unwrap_or_default();
        assert!((fraction - (48_600_000.0_f64 / 74_200_000.0_f64) as f32).abs() < 1e-5);

        let clamped = AppUpdateState::Downloading {
            release: rel.clone(),
            downloaded: 200,
            total: Some(100),
        };
        assert_eq!(clamped.progress_fraction(), Some(1.0));

        let zero_total = AppUpdateState::Downloading {
            release: rel.clone(),
            downloaded: 50,
            total: Some(0),
        };
        assert_eq!(zero_total.progress_fraction(), None);

        let indeterminate = AppUpdateState::Downloading {
            release: rel.clone(),
            downloaded: 50,
            total: None,
        };
        assert!(indeterminate.is_downloading());
        assert!(indeterminate.is_in_progress());
        assert_eq!(indeterminate.progress_fraction(), None);

        let verifying = AppUpdateState::Verifying {
            release: rel.clone(),
        };
        assert!(verifying.is_in_progress());
        assert!(!verifying.is_downloading());
        assert!(!verifying.is_ready());
        assert_eq!(verifying.progress_fraction(), None);

        let installing = AppUpdateState::Installing {
            release: rel.clone(),
        };
        assert!(installing.is_in_progress());
        assert!(!installing.is_downloading());
        assert!(!installing.is_ready());
        assert_eq!(installing.progress_fraction(), None);

        let available = AppUpdateState::Available {
            release: rel.clone(),
        };
        assert!(available.is_available());
        assert!(!available.is_ready());
        assert!(!available.is_downloading());
        assert!(!available.is_in_progress());
        assert_eq!(available.release(), Some(&rel));

        let ready = AppUpdateState::ReadyToInstall { release: rel };
        assert!(!ready.is_in_progress());
        assert!(!ready.is_downloading());
        assert!(ready.is_ready());
        assert_eq!(ready.progress_fraction(), None);

        assert!(!AppUpdateState::UpToDate.is_in_progress());
        assert!(!AppUpdateState::Unavailable.is_in_progress());
        assert!(!AppUpdateState::OfflineDemo.is_in_progress());
    }

    #[test]
    fn cached_release_decision_upgrades_newer_version_and_reuses_valid_cache() {
        let v1 = sample_release("1.3.1");
        let v2 = sample_release("1.3.2");

        // Newer release vY > vX triggers download when vY is not yet cached.
        assert_eq!(
            decide_cached_release_action(Some(&v1), &v2, false, true),
            CachedReleaseAction::PrepareLatest
        );
        // Newer release vY > vX reuses cache if vY itself is already verified on disk.
        assert_eq!(
            decide_cached_release_action(Some(&v1), &v2, true, true),
            CachedReleaseAction::ReuseCached
        );
        // Same version vX already verified on disk avoids redundant re-download.
        assert_eq!(
            decide_cached_release_action(Some(&v1), &v1, true, true),
            CachedReleaseAction::ReuseCached
        );
        // Same version vX missing/invalid on disk triggers re-download to heal cache.
        assert_eq!(
            decide_cached_release_action(Some(&v1), &v1, false, false),
            CachedReleaseAction::PrepareLatest
        );
        // Startup (no prior ready state) reuses already-verified cached DMG on disk.
        assert_eq!(
            decide_cached_release_action(None, &v1, true, false),
            CachedReleaseAction::ReuseCached
        );
        // Startup without cached DMG downloads it.
        assert_eq!(
            decide_cached_release_action(None, &v1, false, false),
            CachedReleaseAction::PrepareLatest
        );
        // Stale metadata older than verified v2 keeps v2 without re-downloading.
        assert_eq!(
            decide_cached_release_action(Some(&v2), &v1, false, true),
            CachedReleaseAction::ReuseCached
        );
    }
}
