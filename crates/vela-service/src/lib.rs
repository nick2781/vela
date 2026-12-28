//! Ownership of user Concord sidecars and privileged macOS `vela-helper` TUN sessions.
#[cfg(target_os = "macos")]
pub mod enhanced;
mod sidecar;
pub use sidecar::*;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub enum CoreBackend {
    Sidecar { executable: PathBuf },
    PrivilegedService,
    ExternalController,
}
