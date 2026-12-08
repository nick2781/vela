//! Isolated Gale storage. Clash Verge Rev paths are never used as destinations.
mod editor;
mod profiles;
mod script;
pub use editor::{compose_documents, effective_preview, encode_yaml};
use gale_domain::GaleError;
pub use profiles::*;
use std::path::PathBuf;

pub fn data_directory() -> Result<PathBuf, GaleError> {
    if let Some(path) = std::env::var_os("GALE_HOME") {
        if path.is_empty() {
            return Err(GaleError::Configuration("GALE_HOME is empty".into()));
        }
        return Ok(PathBuf::from(path));
    }
    #[cfg(target_os = "macos")]
    let (variable, suffix) = ("HOME", "Library/Application Support/dev.gale.app");
    #[cfg(target_os = "windows")]
    let (variable, suffix) = ("APPDATA", "Gale");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let (variable, suffix) = ("HOME", ".local/share/gale");
    std::env::var_os(variable)
        .map(|p| PathBuf::from(p).join(suffix))
        .ok_or_else(|| GaleError::Configuration(format!("{variable} is unavailable")))
}
