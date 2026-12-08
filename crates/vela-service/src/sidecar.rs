use crate::CoreChannel;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::process::{Child, Command};
use vela_domain::VelaError;

pub fn resolve_core(root: &Path, channel: CoreChannel, custom: Option<&Path>) -> PathBuf {
    if let Some(custom) = custom {
        return custom.into();
    }
    let name = match channel {
        CoreChannel::Release => "mihomo",
        CoreChannel::Alpha => "mihomo-alpha",
    };
    let filename = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.into()
    };
    let installed = root.join("bin").join(&filename);
    if installed.is_file() || channel == CoreChannel::Alpha {
        return installed;
    }
    let Some(executable) = std::env::current_exe().ok() else {
        return installed;
    };
    let Some(directory) = executable.parent() else {
        return installed;
    };
    let bundled = if cfg!(target_os = "macos") {
        directory.join("../Resources").join(filename)
    } else {
        directory.join(filename)
    };
    if bundled.is_file() {
        bundled
    } else {
        installed
    }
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
            .arg("-v")
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| VelaError::Unavailable("core version probe timed out".into()))?
    .map_err(|_| VelaError::Unavailable("Mihomo executable is unavailable".into()))?;
    if !result.status.success() {
        return Err(VelaError::Unavailable("core version probe failed".into()));
    }
    Ok(String::from_utf8_lossy(&result.stdout)
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect())
}

pub async fn validate(executable: &Path, root: &Path, candidate: &Path) -> Result<(), VelaError> {
    let output = tokio::time::timeout(
        Duration::from_secs(15),
        core_command(executable)
            .arg("-t")
            .arg("-d")
            .arg(root)
            .arg("-f")
            .arg(candidate)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| VelaError::Configuration("Mihomo validation timed out".into()))?
    .map_err(|_| VelaError::Unavailable("cannot run Mihomo validation".into()))?;
    if output.status.success() {
        Ok(())
    } else {
        let detail = extract_validation_reason(&output.stderr, &output.stdout);
        Err(VelaError::Configuration(match detail {
            Some(reason) => {
                format!("Mihomo rejected the candidate ({reason}); running configuration retained")
            }
            None => "Mihomo rejected the candidate; running configuration retained".into(),
        }))
    }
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
                && (line.contains("level=error")
                    || line.contains("level=fatal")
                    || line.contains("test failed")
                    || line.contains("error:"))
        })
        .or_else(|| {
            combined
                .lines()
                .rev()
                .map(str::trim)
                .find(|l| !l.is_empty())
        })?;
    let cleaned = line
        .split_once("msg=\"")
        .and_then(|(_, rest)| rest.rsplit_once('"').map(|(msg, _)| msg))
        .unwrap_or(line)
        .trim();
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
    pub async fn start(&mut self) -> Result<(), VelaError> {
        if self.is_running()? {
            return Ok(());
        }
        validate(&self.executable, &self.root, &self.config).await?;
        self.spawn()?;
        self.wanted = true;
        self.retries = 0;
        Ok(())
    }
    fn spawn(&mut self) -> Result<(), VelaError> {
        let mut command = core_command(&self.executable);
        command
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
                .map_err(|_| VelaError::Unavailable("cannot start Mihomo sidecar".into()))?,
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
                "Mihomo repeatedly crashed; automatic restart stopped".into(),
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
    fn release_alpha_and_custom_paths_stay_separate() {
        let root = Path::new("vela");
        assert_ne!(
            resolve_core(root, CoreChannel::Release, None),
            resolve_core(root, CoreChannel::Alpha, None)
        );
        assert_eq!(
            resolve_core(root, CoreChannel::Release, Some(Path::new("custom"))),
            Path::new("custom")
        );
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn failed_validation_does_not_spawn() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let candidate = dir.path().join("config.yaml");
        let mut sidecar = Sidecar::new("/usr/bin/false".into(), dir.path().into(), candidate);
        assert!(sidecar.start().await.is_err());
        assert!(sidecar.child.is_none());
        assert!(!sidecar.wanted);
        Ok(())
    }
}
