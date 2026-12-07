use crate::CoreChannel;
use gale_domain::GaleError;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::process::{Child, Command};

pub fn resolve_core(root: &Path, channel: CoreChannel, custom: Option<&Path>) -> PathBuf {
    if let Some(custom) = custom {
        return custom.into();
    }
    let name = match channel {
        CoreChannel::Release => "mihomo",
        CoreChannel::Alpha => "mihomo-alpha",
    };
    root.join("bin").join(if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.into()
    })
}

pub async fn core_version(executable: &Path) -> Result<String, GaleError> {
    let result = tokio::time::timeout(
        Duration::from_secs(5),
        Command::new(executable)
            .arg("-v")
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| GaleError::Unavailable("core version probe timed out".into()))?
    .map_err(|_| GaleError::Unavailable("Mihomo executable is unavailable".into()))?;
    if !result.status.success() {
        return Err(GaleError::Unavailable("core version probe failed".into()));
    }
    Ok(String::from_utf8_lossy(&result.stdout)
        .lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect())
}

pub async fn validate(executable: &Path, root: &Path, candidate: &Path) -> Result<(), GaleError> {
    let status = tokio::time::timeout(
        Duration::from_secs(15),
        Command::new(executable)
            .arg("-t")
            .arg("-d")
            .arg(root)
            .arg("-f")
            .arg(candidate)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .status(),
    )
    .await
    .map_err(|_| GaleError::Configuration("Mihomo validation timed out".into()))?
    .map_err(|_| GaleError::Unavailable("cannot run Mihomo validation".into()))?;
    if status.success() {
        Ok(())
    } else {
        Err(GaleError::Configuration(
            "Mihomo rejected the candidate; running configuration retained".into(),
        ))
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
    pub async fn start(&mut self) -> Result<(), GaleError> {
        if self
            .child
            .as_mut()
            .is_some_and(|c| c.try_wait().is_ok_and(|s| s.is_none()))
        {
            return Ok(());
        }
        validate(&self.executable, &self.root, &self.config).await?;
        self.spawn()?;
        self.wanted = true;
        self.retries = 0;
        Ok(())
    }
    fn spawn(&mut self) -> Result<(), GaleError> {
        let mut command = Command::new(&self.executable);
        command
            .arg("-d")
            .arg(&self.root)
            .arg("-f")
            .arg(&self.config)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        self.child = Some(
            command
                .spawn()
                .map_err(|_| GaleError::Unavailable("cannot start Mihomo sidecar".into()))?,
        );
        self.started = Instant::now();
        Ok(())
    }
    /// Called on Tokio's maintenance tick, with bounded exponential crash restarts.
    pub async fn supervise(&mut self) -> Result<(), GaleError> {
        if !self.wanted {
            return Ok(());
        }
        if let Some(child) = &mut self.child {
            match child
                .try_wait()
                .map_err(|e| GaleError::Io(e.kind().to_string()))?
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
            return Err(GaleError::Unavailable(
                "Mihomo repeatedly crashed; automatic restart stopped".into(),
            ));
        }
        self.retries += 1;
        self.spawn()
    }
    pub async fn stop(&mut self) -> Result<(), GaleError> {
        self.wanted = false;
        if let Some(mut child) = self.child.take()
            && child
                .try_wait()
                .map_err(|e| GaleError::Io(e.kind().to_string()))?
                .is_none()
        {
            child
                .kill()
                .await
                .map_err(|e| GaleError::Io(e.kind().to_string()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_alpha_and_custom_paths_stay_separate() {
        let root = Path::new("gale");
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
