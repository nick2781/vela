//! OS integration boundary. Tests must inject controllers, never change host settings.
use vela_domain::VelaError;
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub mod tray;

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod login_item;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod macos_application;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod macos_icons;
#[cfg(target_os = "macos")]
pub use login_item::{login_item_status, open_login_items_settings, set_login_item};
#[cfg(target_os = "macos")]
pub use macos_application::{
    dock_visible, helper_dashboard_running, launch_helper_dashboard, refresh_dock_artwork,
    terminate_helper_dashboard,
};
#[cfg(not(target_os = "macos"))]
pub fn launch_helper_dashboard(_: bool) -> bool {
    false
}
#[cfg(not(target_os = "macos"))]
pub fn helper_dashboard_running() -> bool {
    false
}
#[cfg(not(target_os = "macos"))]
pub fn terminate_helper_dashboard() {}
#[cfg(target_os = "macos")]
pub use macos_icons::process_icon_png;
#[cfg(not(target_os = "macos"))]
pub fn process_icon_png(_: &str, _: &str) -> Option<std::sync::Arc<[u8]>> {
    None
}
#[cfg(not(target_os = "macos"))]
pub fn login_item_status() -> vela_domain::LoginItemStatus {
    vela_domain::LoginItemStatus::Unavailable
}
#[cfg(not(target_os = "macos"))]
pub fn set_login_item(_: bool) -> Result<vela_domain::LoginItemStatus, VelaError> {
    Err(VelaError::Unavailable(
        "Login items are unavailable on this platform".into(),
    ))
}
#[cfg(not(target_os = "macos"))]
pub fn open_login_items_settings() -> Result<(), VelaError> {
    Err(VelaError::Unavailable(
        "Login items are unavailable on this platform".into(),
    ))
}
#[cfg(target_os = "macos")]
pub use macos::{PlatformSystemProxy, has_ipv6_connectivity, network_environment};
#[cfg(not(target_os = "macos"))]
pub fn network_environment() -> vela_domain::NetworkEnvironment {
    vela_domain::NetworkEnvironment::default()
}
#[cfg(not(target_os = "macos"))]
pub fn has_ipv6_connectivity() -> bool {
    true
}

/// Posts a native desktop notification banner without blocking the caller.
///
/// Uses `/usr/bin/osascript` with explicit `argv` parameter passing on macOS so it works reliably
/// both inside signed/ad-hoc `.app` bundles and standalone development binaries with zero unsafe FFI.
#[cfg(target_os = "macos")]
pub fn send_system_notification(title: &str, subtitle: &str, body: &str) {
    let title = title.to_owned();
    let subtitle = subtitle.to_owned();
    let body = body.to_owned();
    let _ = std::thread::Builder::new()
        .name("vela-os-notify".into())
        .spawn(move || {
            let script = "on run argv\ndisplay notification (item 3 of argv) with title (item 1 of argv) subtitle (item 2 of argv)\nend run";
            let _ = std::process::Command::new("/usr/bin/osascript")
                .args(["-e", script, "--", &title, &subtitle, &body])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        });
}

#[cfg(not(target_os = "macos"))]
pub fn send_system_notification(_: &str, _: &str, _: &str) {}
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::PlatformSystemProxy;

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(target_os = "macos", derive(serde::Serialize, serde::Deserialize))]
pub struct ProxyAddress {
    pub host: String,
    pub port: u16,
    #[cfg_attr(target_os = "macos", serde(default))]
    pub bypass: Vec<String>,
}

pub trait SystemProxy: Send + Sync {
    fn enable(
        &self,
        address: &ProxyAddress,
        save: &dyn Fn(&[u8]) -> Result<(), VelaError>,
    ) -> Result<(), VelaError>;
    fn restore(&self) -> Result<(), VelaError>;
    fn update_bypass(
        &self,
        _: &[String],
        _: &dyn Fn(&[u8]) -> Result<(), VelaError>,
    ) -> Result<(), VelaError> {
        Ok(())
    }
    fn reconcile(&self, _: &dyn Fn(&[u8]) -> Result<(), VelaError>) -> Result<(), VelaError> {
        Ok(())
    }
    fn recover(&self, _: &[u8]) -> Result<(), VelaError> {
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
        _: &dyn Fn(&[u8]) -> Result<(), VelaError>,
    ) -> Result<(), VelaError> {
        Err(VelaError::Unavailable(
            "system proxy controller is not implemented".into(),
        ))
    }
    fn restore(&self) -> Result<(), VelaError> {
        Ok(())
    }
}
