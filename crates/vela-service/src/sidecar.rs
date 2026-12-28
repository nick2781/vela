use serde::Deserialize;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::process::{Child, Command};
use vela_domain::{CoreWarning, VelaError};

const CORE_BINARY: &str = if cfg!(windows) {
    "concord.exe"
} else {
    "concord"
};

/// Resolves the Concord executable: custom override first, then bundled `Vela.app/Contents/Resources/concord`,
/// then `<VELA_HOME>/bin/concord` for local development builds.
pub fn resolve_core(root: &Path, custom: Option<&Path>) -> PathBuf {
    if let Some(custom) = custom {
        return custom.into();
    }
    if let Ok(executable) = std::env::current_exe()
        && let Some(directory) = executable.parent()
    {
        let bundled = if cfg!(target_os = "macos") {
            directory.join("../Resources").join(CORE_BINARY)
        } else {
            directory.join(CORE_BINARY)
        };
        if bundled.is_file() {
            return bundled;
        }
    }
    root.join("bin").join(CORE_BINARY)
}

fn core_command(executable: &Path) -> Command {
    let mut command = Command::new(executable);
    command.kill_on_drop(true);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    command
}

pub async fn core_version(executable: &Path) -> Result<String, VelaError> {
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        core_command(executable)
            .arg("--version")
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| VelaError::Unavailable("Concord version probe timed out".into()))?
    .map_err(|_| VelaError::Unavailable("Concord executable is unavailable".into()))?;
    if !result.status.success() {
        return Err(VelaError::Unavailable(
            "Concord version probe failed".into(),
        ));
    }
    let raw = String::from_utf8_lossy(&result.stdout)
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .chars()
        .take(180)
        .collect::<String>();
    if raw.is_empty() {
        Ok("Concord".into())
    } else if raw.to_ascii_lowercase().contains("concord") {
        Ok(raw)
    } else {
        Ok(format!("Concord {raw}"))
    }
}

#[derive(Deserialize)]
struct ConcordCheckOutput {
    #[serde(default)]
    warnings: Vec<ConcordWarningDto>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize)]
struct ConcordWarningDto {
    #[serde(default)]
    level: String,
    #[serde(default)]
    code: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    subject: Option<ConcordSubjectDto>,
}

#[derive(Deserialize)]
struct ConcordSubjectDto {
    #[serde(default)]
    name: String,
}

/// Validates a candidate profile via `concord -t -c <candidate>` and returns any non-fatal
/// structured warnings (such as quarantined broken proxy nodes).
pub async fn validate(executable: &Path, candidate: &Path) -> Result<Vec<CoreWarning>, VelaError> {
    let output = tokio::time::timeout(
        Duration::from_secs(15),
        core_command(executable)
            .arg("-t")
            .arg("-c")
            .arg(candidate)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| VelaError::Configuration("Concord validation timed out".into()))?
    .map_err(|_| VelaError::Unavailable("Cannot run Concord validation".into()))?;

    let stdout_str = String::from_utf8_lossy(&output.stdout);
    let parsed = serde_json::from_str::<ConcordCheckOutput>(stdout_str.trim()).ok();

    if output.status.success() {
        let warnings = parsed.map(extract_actionable_warnings).unwrap_or_default();
        Ok(warnings)
    } else {
        let detail = parsed
            .and_then(|out| out.error)
            .filter(|err| !err.trim().is_empty())
            .or_else(|| extract_validation_reason(&output.stderr, &output.stdout));
        Err(VelaError::Configuration(match detail {
            Some(reason) => {
                format!("Concord rejected the candidate ({reason}); running configuration retained")
            }
            None => "Concord rejected the candidate; running configuration retained".into(),
        }))
    }
}

fn extract_actionable_warnings(out: ConcordCheckOutput) -> Vec<CoreWarning> {
    out.warnings
        .into_iter()
        .filter_map(|w| {
            let is_warning = w.level.eq_ignore_ascii_case("warning") || w.level.is_empty();
            let is_compat_key = matches!(w.code.as_str(), "unsupported_key" | "unknown_key");
            if !is_warning || is_compat_key {
                tracing::info!(
                    level = %w.level,
                    code = %w.code,
                    path = %w.path,
                    message = %w.message,
                    "ignoring non-fatal Concord compatibility notice"
                );
                return None;
            }
            Some(CoreWarning {
                level: if w.level.is_empty() {
                    "warning".into()
                } else {
                    w.level
                },
                code: w.code,
                path: w.path,
                message: w.message,
                subject_name: w
                    .subject
                    .map(|s| s.name)
                    .filter(|name| !name.trim().is_empty()),
            })
        })
        .collect()
}

fn extract_validation_reason(stderr: &[u8], stdout: &[u8]) -> Option<String> {
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(stderr),
        String::from_utf8_lossy(stdout)
    );
    let line = combined
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| {
            !line.is_empty()
                && (line.contains("[ERROR]")
                    || line.contains("level=error")
                    || line.contains("error:"))
        })
        .or_else(|| {
            combined
                .lines()
                .rev()
                .map(str::trim)
                .find(|l| !l.is_empty())
        })?;
    let cleaned = line.trim();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned.chars().take(240).collect())
    }
}

pub struct Sidecar {
    executable: PathBuf,
    root: PathBuf,
    config: PathBuf,
    child: Option<Child>,
    wanted: bool,
    retries: u32,
    started: Instant,
    retry_after: Instant,
}

impl Sidecar {
    pub fn new(executable: PathBuf, root: PathBuf, config: PathBuf) -> Self {
        Self {
            executable,
            root,
            config,
            child: None,
            wanted: false,
            retries: 0,
            started: Instant::now(),
            retry_after: Instant::now(),
        }
    }

    pub fn executable(&self) -> &Path {
        &self.executable
    }

    pub fn is_running(&mut self) -> Result<bool, VelaError> {
        match &mut self.child {
            Some(child) => child
                .try_wait()
                .map(|status| status.is_none())
                .map_err(|error| VelaError::Io(error.kind().to_string())),
            None => Ok(false),
        }
    }

    pub async fn start(&mut self) -> Result<Vec<CoreWarning>, VelaError> {
        if self.is_running()? {
            return Ok(Vec::new());
        }
        let warnings = validate(&self.executable, &self.config).await?;
        self.spawn()?;
        self.wanted = true;
        self.retries = 0;
        Ok(warnings)
    }

    fn spawn(&mut self) -> Result<(), VelaError> {
        let mut command = core_command(&self.executable);
        command
            .arg("run")
            .arg("-d")
            .arg(&self.root)
            .arg("-f")
            .arg(&self.config)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        self.child = Some(
            command
                .spawn()
                .map_err(|_| VelaError::Unavailable("Cannot start Concord sidecar".into()))?,
        );
        self.started = Instant::now();
        Ok(())
    }

    /// Called on Tokio's maintenance tick, with bounded exponential crash restarts.
    pub async fn supervise(&mut self) -> Result<(), VelaError> {
        if !self.wanted {
            return Ok(());
        }
        if let Some(child) = &mut self.child {
            match child
                .try_wait()
                .map_err(|e| VelaError::Io(e.kind().to_string()))?
            {
                None => {
                    if self.started.elapsed() > Duration::from_secs(60) {
                        self.retries = 0;
                    }
                    return Ok(());
                }
                Some(_) => {
                    self.child = None;
                    self.retry_after =
                        Instant::now() + Duration::from_secs(1_u64 << self.retries.min(4));
                }
            }
        }
        if Instant::now() < self.retry_after {
            return Ok(());
        }
        if self.retries >= 5 {
            self.wanted = false;
            return Err(VelaError::Unavailable(
                "Concord repeatedly crashed; automatic restart stopped".into(),
            ));
        }
        self.retries += 1;
        self.spawn()
    }

    pub async fn stop(&mut self) -> Result<(), VelaError> {
        self.wanted = false;
        if let Some(mut child) = self.child.take()
            && child
                .try_wait()
                .map_err(|e| VelaError::Io(e.kind().to_string()))?
                .is_none()
        {
            child
                .kill()
                .await
                .map_err(|e| VelaError::Io(e.kind().to_string()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_custom_and_fallback_concord_paths() {
        let root = Path::new("/tmp/vela-test");
        assert_eq!(
            resolve_core(root, Some(Path::new("/opt/concord"))),
            Path::new("/opt/concord")
        );
        assert_eq!(resolve_core(root, None), root.join("bin").join(CORE_BINARY));
    }

    #[test]
    fn parses_concord_structured_warnings_json() -> Result<(), Box<dyn std::error::Error>> {
        let json = r#"{"warnings":[
            {"level":"warning","code":"unsupported_key","path":"tun.dns-mode","message":"key is not supported by this core and is ignored, so the TUN takes over the system's DNS all the same"},
            {"level":"info","code":"unknown_key","path":"tun.auto-dns","message":"unknown key"},
            {"level":"warning","code":"proxy_quarantined","path":"proxies.BAD","message":"BAD: unknown proxy type","subject":{"kind":"node","name":"BAD"}}
        ]}"#;
        let parsed: ConcordCheckOutput = serde_json::from_str(json)?;
        let actionable = extract_actionable_warnings(parsed);
        assert_eq!(actionable.len(), 1);
        assert_eq!(actionable[0].code, "proxy_quarantined");
        assert_eq!(actionable[0].subject_name.as_deref(), Some("BAD"));
        Ok(())
    }

    #[tokio::test]
    async fn failed_validation_does_not_spawn() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let mut sidecar = Sidecar::new(
            dir.path().join("missing-concord"),
            dir.path().to_path_buf(),
            dir.path().join("runtime-config.yaml"),
        );
        assert!(sidecar.start().await.is_err());
        assert!(!sidecar.is_running()?);
        Ok(())
    }
}
