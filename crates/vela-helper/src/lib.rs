//! Shared IPC protocol, paths, and validation for Vela's privileged macOS TUN helper (`vela-helper`).

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::{fs, net::SocketAddr, path::Path};

pub const HELPER_ID: &str = "dev.vela.helper";
pub const HELPER_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const HELPER_SOCKET_PATH: &str = "/var/run/vela-helper.sock";
pub const HELPER_BIN_PATH: &str = "/Library/PrivilegedHelperTools/dev.vela.helper";
pub const HELPER_PLIST_PATH: &str = "/Library/LaunchDaemons/dev.vela.helper.plist";
pub const HELPER_SUPPORT_DIR: &str = "/Library/Application Support/dev.vela.helper";
pub const HELPER_CORE_PATH: &str = "/Library/Application Support/dev.vela.helper/concord";
pub const HELPER_CORE_SHA_PATH: &str = "/Library/Application Support/dev.vela.helper/core.sha256";
pub const HELPER_RUNTIME_DIR: &str = "/Library/Application Support/dev.vela.helper/runtime";
pub const HELPER_RUNTIME_CONFIG: &str =
    "/Library/Application Support/dev.vela.helper/runtime/config.yaml";

/// Legacy 1.x Clash Verge LaunchDaemon cleaned up automatically on 2.0 helper install.
pub const LEGACY_SERVICE_ID: &str = "io.github.clash-verge-rev.clash-verge-rev.service";
pub const LEGACY_PLIST_PATH: &str =
    "/Library/LaunchDaemons/io.github.clash-verge-rev.clash-verge-rev.service.plist";

pub const MAX_REQUEST_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum HelperRequest {
    Status,
    Start {
        token: String,
        home_dir: String,
        config_yaml: String,
        controller_addr: String,
        secret: String,
    },
    Stage {
        token: String,
        generation: u64,
        config_yaml: String,
    },
    Stop {
        token: String,
        generation: Option<u64>,
    },
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HelperResponse {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub core_sha256: Option<String>,
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_path: Option<String>,
}

impl HelperResponse {
    pub fn err(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(message.into()),
            ..Default::default()
        }
    }
}

pub fn file_sha256_hex(path: &Path) -> std::io::Result<String> {
    let bytes = fs::read(path)?;
    let digest = Sha256::digest(&bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    Ok(out)
}

/// Validates that a controller address is strictly a loopback `127.0.0.1:<port>` socket address
/// with a non-zero unprivileged port.
pub fn validate_loopback_controller(addr: &str) -> Result<SocketAddr, String> {
    let parsed: SocketAddr = addr
        .trim()
        .parse()
        .map_err(|_| "controller address must be an IPv4 loopback socket address".to_owned())?;
    if !parsed.ip().is_loopback() || !parsed.ip().is_ipv4() || parsed.port() < 1024 {
        return Err("controller address must be 127.0.0.1:<port>=1024+".into());
    }
    Ok(parsed)
}

pub fn validate_session_token(token: &str) -> Result<(), String> {
    let trimmed = token.trim();
    if trimmed.len() < 16
        || trimmed.len() > 128
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("invalid session token".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_loopback_controller_addresses() {
        assert!(validate_loopback_controller("127.0.0.1:19090").is_ok());
        assert!(validate_loopback_controller("0.0.0.0:19090").is_err());
        assert!(validate_loopback_controller("127.0.0.1:80").is_err());
        assert!(validate_loopback_controller("192.168.1.2:9090").is_err());
        assert!(validate_loopback_controller("not-an-addr").is_err());
    }

    #[test]
    fn validates_session_tokens() {
        assert!(validate_session_token("0123456789abcdef0123456789abcdef").is_ok());
        assert!(validate_session_token("short").is_err());
        assert!(validate_session_token("contains spaces and $bad chars!!").is_err());
    }
}
