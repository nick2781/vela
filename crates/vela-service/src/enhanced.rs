use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs,
    io::{BufRead as _, BufReader, Write as _},
    net::TcpListener,
    os::unix::{fs::PermissionsExt as _, net::UnixStream},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use uuid::Uuid;
use vela_domain::{EnhancedServiceInfo, EnhancedServiceState, VelaError};
use vela_helper::{
    HELPER_PLIST_PATH, HELPER_SOCKET_PATH, HELPER_VERSION, HelperRequest, HelperResponse,
    file_sha256_hex,
};

pub const SESSION_FILE: &str = "enhanced-session.json";

pub struct Service {
    home_dir: PathBuf,
}

#[derive(Serialize, Deserialize)]
pub struct Session {
    home_dir: PathBuf,
    token: String,
    controller_addr: String,
    secret: String,
    generation: Option<u64>,
}

fn service_error(message: &str) -> VelaError {
    VelaError::Unavailable(message.into())
}

fn bundled_resource(name: &str) -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let resource = executable.parent()?.join("../Resources").join(name);
    resource.is_file().then_some(resource)
}

pub fn available() -> bool {
    Path::new(HELPER_SOCKET_PATH).exists() || bundled_resource("vela-helper").is_some()
}

fn resolve_core_source(core_override: Option<&Path>) -> Option<PathBuf> {
    core_override
        .filter(|path| path.is_file())
        .map(Path::to_path_buf)
        .or_else(|| bundled_resource("concord"))
}

fn shell_single_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn pick_loopback_controller() -> Result<String, VelaError> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|_| service_error("Could not allocate a loopback controller port for TUN Mode"))?;
    let addr = listener
        .local_addr()
        .map_err(|_| service_error("Could not inspect loopback controller port"))?;
    Ok(addr.to_string())
}

async fn send_helper(request: HelperRequest) -> Result<HelperResponse, VelaError> {
    tokio::task::spawn_blocking(move || {
        let mut stream = UnixStream::connect(HELPER_SOCKET_PATH)
            .map_err(|_| service_error("Vela privileged helper is unavailable"))?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
        let mut payload = serde_json::to_vec(&request)
            .map_err(|_| service_error("Could not encode helper request"))?;
        payload.push(b'\n');
        stream
            .write_all(&payload)
            .map_err(|_| service_error("Could not send request to Vela helper"))?;
        let _ = stream.flush();

        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader
            .read_line(&mut line)
            .map_err(|_| service_error("Vela helper did not respond"))?;
        serde_json::from_str::<HelperResponse>(line.trim())
            .map_err(|_| service_error("Vela helper returned an invalid response"))
    })
    .await
    .map_err(|_| service_error("Vela helper task failed"))?
}

fn run_privileged_helper_action(args: &[String], prompt: &str) -> Result<(), VelaError> {
    let helper = bundled_resource("vela-helper").ok_or_else(|| {
        service_error("Install Vela.app in Applications to manage the privileged TUN helper")
    })?;
    let staging = tempfile::Builder::new()
        .prefix("vela-helper-setup-")
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()
        .map_err(|_| service_error("Could not stage the privileged TUN helper"))?;
    let staged_bin = staging.path().join("vela-helper");
    fs::copy(&helper, &staged_bin)
        .map_err(|_| service_error("Could not prepare the privileged TUN helper"))?;
    fs::set_permissions(&staged_bin, fs::Permissions::from_mode(0o755))
        .map_err(|_| service_error("Could not prepare the privileged TUN helper"))?;

    let mut cmd_parts = vec![shell_single_quote(&staged_bin.to_string_lossy())];
    for arg in args {
        cmd_parts.push(shell_single_quote(arg));
    }
    let command = format!("cd /; {}", cmd_parts.join(" "));
    let output = Command::new("/usr/bin/osascript")
        .args([
            "-e",
            "on run argv\ndo shell script (item 1 of argv) with administrator privileges with prompt (item 2 of argv)\nend run",
            &command,
            prompt,
        ])
        .output()
        .map_err(|_| service_error("Could not launch the macOS authorization prompt"))?;
    if !output.status.success() {
        return Err(service_error(
            "Privileged service action did not complete. Approve the macOS authorization prompt to continue.",
        ));
    }
    Ok(())
}

/// Inspects the installed `dev.vela.helper` LaunchDaemon and whether its approved Concord binary
/// matches the active/bundled Concord binary.
pub async fn inspect(core_override: Option<PathBuf>) -> EnhancedServiceInfo {
    let can_install = bundled_resource("vela-helper").is_some()
        && resolve_core_source(core_override.as_deref()).is_some();
    let can_uninstall = bundled_resource("vela-helper").is_some();
    let bundled_version = can_install.then(|| HELPER_VERSION.to_owned());
    let plist_present = tokio::fs::try_exists(HELPER_PLIST_PATH)
        .await
        .unwrap_or(false);
    let sock_present = tokio::fs::try_exists(HELPER_SOCKET_PATH)
        .await
        .unwrap_or(false);

    if !plist_present && !sock_present {
        return EnhancedServiceInfo {
            state: if can_install {
                EnhancedServiceState::NotInstalled
            } else {
                EnhancedServiceState::Unavailable
            },
            installed_version: None,
            bundled_version,
            core_outdated: false,
            can_install,
            can_uninstall,
        };
    }

    let Ok(status) = send_helper(HelperRequest::Status).await else {
        return EnhancedServiceInfo {
            state: EnhancedServiceState::Incompatible,
            installed_version: None,
            bundled_version,
            core_outdated: false,
            can_install,
            can_uninstall,
        };
    };
    if !status.ok {
        return EnhancedServiceInfo {
            state: EnhancedServiceState::Incompatible,
            installed_version: status.version,
            bundled_version,
            core_outdated: false,
            can_install,
            can_uninstall,
        };
    }

    let expected_sha256 = if let Some(core_path) = resolve_core_source(core_override.as_deref()) {
        tokio::task::spawn_blocking(move || file_sha256_hex(&core_path).ok())
            .await
            .ok()
            .flatten()
    } else {
        None
    };

    let core_ready = match (&status.core_sha256, &expected_sha256) {
        (Some(installed), Some(expected)) => installed.eq_ignore_ascii_case(expected),
        (Some(_), None) => true,
        (None, _) => false,
    };
    let version_outdated = !vela_helper::is_compatible_helper_version(status.version.as_deref());
    let state = if version_outdated || !core_ready {
        EnhancedServiceState::NeedsUpdate
    } else {
        EnhancedServiceState::Ready
    };

    EnhancedServiceInfo {
        state,
        installed_version: status.version,
        bundled_version,
        core_outdated: !core_ready,
        can_install,
        can_uninstall,
    }
}

/// Installs or updates `dev.vela.helper` and approves the active/bundled Concord binary.
pub async fn reinstall(_home: &Path, core_override: Option<PathBuf>) -> Result<(), VelaError> {
    let core_path = resolve_core_source(core_override.as_deref()).ok_or_else(|| {
        service_error("Install Vela.app in Applications to update the privileged TUN helper")
    })?;
    tokio::task::spawn_blocking(move || {
        run_privileged_helper_action(
            &[
                "install".into(),
                "--core".into(),
                core_path.to_string_lossy().into_owned(),
            ],
            "Allow Vela to install or update the privileged network service for TUN Mode.",
        )
    })
    .await
    .map_err(|_| service_error("Could not launch the privileged service installer"))??;

    for _ in 0..25 {
        if send_helper(HelperRequest::Status).await.is_ok_and(|r| r.ok) {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(160)).await;
    }
    Err(service_error(
        "The privileged TUN helper was installed but did not respond yet",
    ))
}

/// Uninstalls the `dev.vela.helper` LaunchDaemon, helper binary, and approved core directory.
pub async fn uninstall() -> Result<(), VelaError> {
    tokio::task::spawn_blocking(|| {
        run_privileged_helper_action(
            &["uninstall".into()],
            "Allow Vela to uninstall the privileged network service.",
        )
    })
    .await
    .map_err(|_| service_error("Could not launch the privileged service uninstaller"))??;

    if tokio::fs::try_exists(HELPER_PLIST_PATH)
        .await
        .unwrap_or(false)
    {
        return Err(service_error(
            "The privileged service still appears installed after removal",
        ));
    }
    Ok(())
}

impl Service {
    /// Ensures `dev.vela.helper` is installed and its approved Concord digest matches.
    pub async fn prepare(home: &Path, core_override: Option<PathBuf>) -> Result<Self, VelaError> {
        let home_dir = tokio::fs::canonicalize(home)
            .await
            .map_err(|_| service_error("Vela’s data directory is unavailable"))?;
        let info = inspect(core_override.clone()).await;
        if matches!(
            info.state,
            EnhancedServiceState::NotInstalled
                | EnhancedServiceState::NeedsUpdate
                | EnhancedServiceState::Incompatible
        ) {
            reinstall(&home_dir, core_override).await?;
        }

        let status = send_helper(HelperRequest::Status).await?;
        if !status.ok || status.core_sha256.is_none() {
            return Err(service_error(
                "Vela’s privileged TUN helper is not ready with an approved Concord core",
            ));
        }
        Ok(Self { home_dir })
    }

    pub fn session(self) -> Result<Session, VelaError> {
        Ok(Session {
            home_dir: self.home_dir,
            token: format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple()),
            controller_addr: pick_loopback_controller()?,
            secret: format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple()),
            generation: None,
        })
    }
}

impl Session {
    pub fn controller_url(&self) -> String {
        format!("http://{}", self.controller_addr)
    }

    pub fn secret(&self) -> &str {
        &self.secret
    }

    pub async fn start(&mut self, config: Value) -> Result<(), VelaError> {
        let config_yaml = serde_json::to_string(&config)
            .map_err(|_| service_error("The TUN Mode configuration could not be encoded"))?;
        let response = send_helper(HelperRequest::Start {
            token: self.token.clone(),
            home_dir: self.home_dir.to_string_lossy().into_owned(),
            config_yaml,
            controller_addr: self.controller_addr.clone(),
            secret: self.secret.clone(),
        })
        .await?;
        if !response.ok {
            return Err(service_error(
                response
                    .error
                    .as_deref()
                    .unwrap_or("The privileged helper refused to start Concord"),
            ));
        }
        self.generation = Some(response.generation);
        Ok(())
    }

    pub async fn stage(&self, config: Value) -> Result<String, VelaError> {
        let generation = self
            .generation
            .ok_or_else(|| service_error("TUN Mode is not ready"))?;
        let config_yaml = serde_json::to_string(&config)
            .map_err(|_| service_error("The TUN Mode configuration could not be encoded"))?;
        let response = send_helper(HelperRequest::Stage {
            token: self.token.clone(),
            generation,
            config_yaml,
        })
        .await?;
        if response.ok
            && let Some(path) = response.config_path
        {
            Ok(path)
        } else {
            Err(service_error(response.error.as_deref().unwrap_or(
                "Unable to stage changes in the privileged helper",
            )))
        }
    }

    pub async fn stop(&self) -> Result<(), VelaError> {
        let response = send_helper(HelperRequest::Stop {
            token: self.token.clone(),
            generation: self.generation,
        })
        .await?;
        if response.ok {
            Ok(())
        } else {
            Err(service_error(
                response
                    .error
                    .as_deref()
                    .unwrap_or("The privileged helper could not stop TUN Mode"),
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_single_quote_escapes_embedded_quotes() {
        assert_eq!(shell_single_quote("/tmp/a b/bin"), "'/tmp/a b/bin'");
        assert_eq!(shell_single_quote("/tmp/it's/bin"), "'/tmp/it'\\''s/bin'");
    }
}
