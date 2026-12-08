#![allow(unsafe_code)]
use crate::{ProxyAddress, SystemProxy};
use std::{process::Command, sync::Mutex};
use vela_domain::VelaError;
use windows_sys::Win32::Networking::WinInet::{
    INTERNET_OPTION_REFRESH, INTERNET_OPTION_SETTINGS_CHANGED, InternetSetOptionW,
};

const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";

struct SavedWindowsProxy {
    enabled: Option<String>,
    server: Option<String>,
    override_list: Option<String>,
}

#[derive(Default)]
pub struct PlatformSystemProxy {
    saved: Mutex<Option<SavedWindowsProxy>>,
}

fn read(name: &str) -> Result<Option<String>, VelaError> {
    let output = Command::new("reg.exe")
        .args(["query", KEY, "/v", name])
        .output()
        .map_err(|_| VelaError::Unavailable("cannot read system proxy registry".into()))?;
    if !output.status.success() {
        return Ok(None);
    }
    let text = String::from_utf8_lossy(&output.stdout);
    Ok(text.lines().find_map(|line| {
        let line = line.trim().strip_prefix(name)?.trim_start();
        let (_, value) = line.split_once(char::is_whitespace)?;
        Some(value.trim().to_string())
    }))
}
fn write(name: &str, kind: &str, value: Option<&str>) -> Result<(), VelaError> {
    let mut command = Command::new("reg.exe");
    if let Some(value) = value {
        command.args(["add", KEY, "/v", name, "/t", kind, "/d", value, "/f"]);
    } else {
        command.args(["delete", KEY, "/v", name, "/f"]);
    }
    let output = command
        .output()
        .map_err(|_| VelaError::Unavailable("cannot update system proxy registry".into()))?;
    if !output.status.success() && value.is_some() {
        return Err(VelaError::Unavailable(
            "system proxy registry update failed".into(),
        ));
    }
    Ok(())
}
fn format_windows_override(bypass: &[String]) -> Option<String> {
    if bypass.is_empty() {
        return None;
    }
    let mut entries: Vec<String> = bypass.to_vec();
    if !entries
        .iter()
        .any(|entry| entry.eq_ignore_ascii_case("<local>"))
    {
        entries.push("<local>".into());
    }
    Some(entries.join(";"))
}
fn notify() -> Result<(), VelaError> {
    // SAFETY: WinINet documents a null session and no buffer for these options.
    // All pointers are null, no borrowed memory crosses the FFI boundary.
    let changed = unsafe {
        InternetSetOptionW(
            std::ptr::null(),
            INTERNET_OPTION_SETTINGS_CHANGED,
            std::ptr::null(),
            0,
        )
    };
    // SAFETY: same null-session, no-buffer contract for the refresh option.
    let refreshed = unsafe {
        InternetSetOptionW(
            std::ptr::null(),
            INTERNET_OPTION_REFRESH,
            std::ptr::null(),
            0,
        )
    };
    if changed == 0 || refreshed == 0 {
        return Err(VelaError::Unavailable(
            "WinINet proxy notification failed".into(),
        ));
    }
    Ok(())
}
impl SystemProxy for PlatformSystemProxy {
    fn enable(
        &self,
        address: &ProxyAddress,
        _: &dyn Fn(&[u8]) -> Result<(), VelaError>,
    ) -> Result<(), VelaError> {
        let mut saved = self
            .saved
            .lock()
            .map_err(|_| VelaError::Unavailable("proxy state lock failed".into()))?;
        if saved.is_some() {
            return Ok(());
        }
        *saved = Some(SavedWindowsProxy {
            enabled: read("ProxyEnable")?,
            server: read("ProxyServer")?,
            override_list: read("ProxyOverride")?,
        });
        let bypass = format_windows_override(&address.bypass);
        if let Err(error) = write(
            "ProxyServer",
            "REG_SZ",
            Some(&format!("{}:{}", address.host, address.port)),
        )
        .and_then(|_| write("ProxyOverride", "REG_SZ", bypass.as_deref()))
        .and_then(|_| write("ProxyEnable", "REG_DWORD", Some("1")))
        .and_then(|_| notify())
        {
            if let Some(prev) = saved.as_ref() {
                let _ = write("ProxyServer", "REG_SZ", prev.server.as_deref());
                let _ = write("ProxyOverride", "REG_SZ", prev.override_list.as_deref());
                let _ = write("ProxyEnable", "REG_DWORD", prev.enabled.as_deref());
                let _ = notify();
            }
            return Err(error);
        }
        Ok(())
    }
    fn update_bypass(
        &self,
        bypass: &[String],
        _: &dyn Fn(&[u8]) -> Result<(), VelaError>,
    ) -> Result<(), VelaError> {
        let saved = self
            .saved
            .lock()
            .map_err(|_| VelaError::Unavailable("proxy state lock failed".into()))?;
        if saved.is_none() {
            return Ok(());
        }
        let formatted = format_windows_override(bypass);
        write("ProxyOverride", "REG_SZ", formatted.as_deref())?;
        notify()
    }
    fn restore(&self) -> Result<(), VelaError> {
        let mut saved = self
            .saved
            .lock()
            .map_err(|_| VelaError::Unavailable("proxy state lock failed".into()))?;
        if let Some(prev) = saved.as_ref() {
            write("ProxyServer", "REG_SZ", prev.server.as_deref())?;
            write("ProxyOverride", "REG_SZ", prev.override_list.as_deref())?;
            write("ProxyEnable", "REG_DWORD", prev.enabled.as_deref())?;
            notify()?;
            *saved = None;
        }
        Ok(())
    }
}
