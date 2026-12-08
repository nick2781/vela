//! Ownership of user sidecars and privileged Mihomo sessions.
#[cfg(target_os = "macos")]
pub mod enhanced;
mod sidecar;
mod updates;
pub use sidecar::*;
use std::path::PathBuf;
pub use updates::{CoreDownload, download_core};
pub use vela_domain::CoreChannel;

#[derive(Clone, Debug)]
pub enum CoreBackend {
    Sidecar { executable: PathBuf },
    PrivilegedService,
    ExternalController,
}
