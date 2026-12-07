#![allow(unsafe_code)]
use crate::{ProxyAddress, SystemProxy};
use gale_domain::GaleError;
use std::{process::Command, sync::Mutex};
use windows_sys::Win32::Networking::WinInet::{
    INTERNET_OPTION_REFRESH, INTERNET_OPTION_SETTINGS_CHANGED, InternetSetOptionW,
};

const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";
#[derive(Default)]
pub struct PlatformSystemProxy {
    saved: Mutex<Option<(Option<String>, Option<String>)>>,
}

fn read(name: &str) -> Result<Option<String>, GaleError> {
    let output = Command::new("reg.exe")
        .args(["query", KEY, "/v", name])
        .output()
        .map_err(|_| GaleError::Unavailable("cannot read system proxy registry".into()))?;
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
fn write(name: &str, kind: &str, value: Option<&str>) -> Result<(), GaleError> {
    let mut command = Command::new("reg.exe");
    if let Some(value) = value {
        command.args(["add", KEY, "/v", name, "/t", kind, "/d", value, "/f"]);
    } else {
        command.args(["delete", KEY, "/v", name, "/f"]);
    }
    let output = command
        .output()
        .map_err(|_| GaleError::Unavailable("cannot update system proxy registry".into()))?;
    if !output.status.success() && value.is_some() {
        return Err(GaleError::Unavailable(
            "system proxy registry update failed".into(),
        ));
    }
    Ok(())
}
fn notify() -> Result<(), GaleError> {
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
        return Err(GaleError::Unavailable(
            "WinINet proxy notification failed".into(),
        ));
    }
    Ok(())
}
impl SystemProxy for PlatformSystemProxy {
    fn set_enabled(&self, address: &ProxyAddress, enabled: bool) -> Result<(), GaleError> {
        if !enabled {
            return self.restore();
        }
        let mut saved = self
            .saved
            .lock()
            .map_err(|_| GaleError::Unavailable("proxy state lock failed".into()))?;
        if saved.is_some() {
            return Ok(());
        }
        *saved = Some((read("ProxyEnable")?, read("ProxyServer")?));
        if let Err(error) = write(
            "ProxyServer",
            "REG_SZ",
            Some(&format!("{}:{}", address.host, address.port)),
        )
        .and_then(|_| write("ProxyEnable", "REG_DWORD", Some("1")))
        .and_then(|_| notify())
        {
            if let Some((enabled, server)) = saved.as_ref() {
                let _ = write("ProxyServer", "REG_SZ", server.as_deref());
                let _ = write("ProxyEnable", "REG_DWORD", enabled.as_deref());
                let _ = notify();
            }
            return Err(error);
        }
        Ok(())
    }
    fn restore(&self) -> Result<(), GaleError> {
        let mut saved = self
            .saved
            .lock()
            .map_err(|_| GaleError::Unavailable("proxy state lock failed".into()))?;
        if let Some((enabled, server)) = saved.as_ref() {
            write("ProxyServer", "REG_SZ", server.as_deref())?;
            write("ProxyEnable", "REG_DWORD", enabled.as_deref())?;
            notify()?;
            *saved = None;
        }
        Ok(())
    }
}
