//! Core ownership contracts. Privileged service integration follows in Phase 3.
mod sidecar;
mod updates;
pub use gale_domain::CoreChannel;
pub use sidecar::*;
use std::path::PathBuf;
pub use updates::{CoreDownload, download_core};

#[derive(Clone, Debug)]
pub enum CoreBackend {
    Sidecar { executable: PathBuf },
    PrivilegedService,
    ExternalController,
}
