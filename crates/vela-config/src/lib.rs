//! Isolated Vela storage. Clash Verge Rev paths are never used as destinations.
mod editor;
mod profiles;
mod script;
pub use editor::{compose_documents, effective_preview, encode_yaml};
pub fn decode_yaml(source: &str) -> Result<serde_json::Value, VelaError> {
    editor::parse_yaml(source).map_err(|(message, _)| VelaError::Configuration(message))
}
pub fn decode_yaml_any(source: &str) -> Result<serde_json::Value, VelaError> {
    serde_saphyr::from_str(source)
        .map_err(|_| VelaError::Configuration("Invalid YAML syntax".into()))
}
pub use profiles::*;
use std::path::PathBuf;
use vela_domain::VelaError;

pub fn data_directory() -> Result<PathBuf, VelaError> {
    if let Some(path) = std::env::var_os("VELA_HOME").or_else(|| std::env::var_os("GALE_HOME")) {
        if path.is_empty() {
            return Err(VelaError::Configuration("VELA_HOME is empty".into()));
        }
        return Ok(PathBuf::from(path));
    }
    #[cfg(target_os = "macos")]
    let (variable, suffix, legacy_suffix) = (
        "HOME",
        "Library/Application Support/dev.vela.app",
        "Library/Application Support/dev.gale.app",
    );
    #[cfg(target_os = "windows")]
    let (variable, suffix, legacy_suffix) = ("APPDATA", "Vela", "Gale");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let (variable, suffix, legacy_suffix) = ("HOME", ".local/share/vela", ".local/share/gale");
    let parent = std::env::var_os(variable)
        .map(PathBuf::from)
        .ok_or_else(|| VelaError::Configuration(format!("{variable} is unavailable")))?;
    existing_or_default(parent.join(suffix), parent.join(legacy_suffix))
}

fn existing_or_default(current: PathBuf, previous: PathBuf) -> Result<PathBuf, VelaError> {
    let exists = |path: &PathBuf| {
        path.try_exists()
            .map_err(|error| VelaError::Io(error.kind().to_string()))
    };
    // Reopen the previous repository in place to preserve its lock and paths.
    if !exists(&current)? && exists(&previous)? {
        Ok(previous)
    } else {
        Ok(current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_the_previous_directory_only_when_the_current_one_is_absent()
    -> Result<(), Box<dyn std::error::Error>> {
        let home = tempfile::tempdir()?;
        let current = home.path().join("current");
        let previous = home.path().join("previous");
        assert_eq!(
            existing_or_default(current.clone(), previous.clone())?,
            current
        );
        std::fs::create_dir(&previous)?;
        assert_eq!(
            existing_or_default(current.clone(), previous.clone())?,
            previous
        );
        assert!(!current.exists());
        std::fs::create_dir(&current)?;
        assert_eq!(existing_or_default(current.clone(), previous)?, current);
        Ok(())
    }
}
