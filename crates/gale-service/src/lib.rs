//! Core ownership contracts. Privileged service integration follows in Phase 3.
mod sidecar;
pub use sidecar::*;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CoreChannel {
    #[default]
    Release,
    Alpha,
}

#[derive(Clone, Debug)]
pub enum CoreBackend {
    Sidecar { executable: PathBuf },
    PrivilegedService,
    ExternalController,
}
