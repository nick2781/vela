//! OS integration boundary. Tests must inject controllers, never change host settings.
use gale_domain::GaleError;
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub mod tray;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::PlatformSystemProxy;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::PlatformSystemProxy;

#[derive(Clone, Debug)]
pub struct ProxyAddress {
    pub host: String,
    pub port: u16,
}

pub trait SystemProxy: Send + Sync {
    fn set_enabled(&self, address: &ProxyAddress, enabled: bool) -> Result<(), GaleError>;
    fn restore(&self) -> Result<(), GaleError>;
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
#[derive(Default)]
pub struct PlatformSystemProxy;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
impl SystemProxy for PlatformSystemProxy {
    fn set_enabled(&self, _: &ProxyAddress, _: bool) -> Result<(), GaleError> {
        Err(GaleError::Unavailable(
            "system proxy controller is not implemented".into(),
        ))
    }
    fn restore(&self) -> Result<(), GaleError> {
        Ok(())
    }
}
