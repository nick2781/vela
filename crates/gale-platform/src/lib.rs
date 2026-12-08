//! OS integration boundary. Tests must inject controllers, never change host settings.
use gale_domain::GaleError;
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub mod tray;

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod login_item;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use login_item::{login_item_status, open_login_items_settings, set_login_item};
#[cfg(not(target_os = "macos"))]
pub fn login_item_status() -> gale_domain::LoginItemStatus {
    gale_domain::LoginItemStatus::Unavailable
}
#[cfg(not(target_os = "macos"))]
pub fn set_login_item(_: bool) -> Result<gale_domain::LoginItemStatus, GaleError> {
    Err(GaleError::Unavailable(
        "Login items are unavailable on this platform".into(),
    ))
}
#[cfg(not(target_os = "macos"))]
pub fn open_login_items_settings() -> Result<(), GaleError> {
    Err(GaleError::Unavailable(
        "Login items are unavailable on this platform".into(),
    ))
}
#[cfg(target_os = "macos")]
pub use macos::PlatformSystemProxy;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::PlatformSystemProxy;

#[derive(Clone, Debug)]
#[cfg_attr(target_os = "macos", derive(serde::Serialize, serde::Deserialize))]
pub struct ProxyAddress {
    pub host: String,
    pub port: u16,
}

pub trait SystemProxy: Send + Sync {
    fn enable(
        &self,
        address: &ProxyAddress,
        save: &dyn Fn(&[u8]) -> Result<(), GaleError>,
    ) -> Result<(), GaleError>;
    fn restore(&self) -> Result<(), GaleError>;
    fn reconcile(&self, _: &dyn Fn(&[u8]) -> Result<(), GaleError>) -> Result<(), GaleError> {
        Ok(())
    }
    fn recover(&self, _: &[u8]) -> Result<(), GaleError> {
        Ok(())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
#[derive(Default)]
pub struct PlatformSystemProxy;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
impl SystemProxy for PlatformSystemProxy {
    fn enable(
        &self,
        _: &ProxyAddress,
        _: &dyn Fn(&[u8]) -> Result<(), GaleError>,
    ) -> Result<(), GaleError> {
        Err(GaleError::Unavailable(
            "system proxy controller is not implemented".into(),
        ))
    }
    fn restore(&self) -> Result<(), GaleError> {
        Ok(())
    }
}
