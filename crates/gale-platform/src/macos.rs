use crate::{ProxyAddress, SystemProxy};
use gale_domain::GaleError;
use std::{process::Command, sync::Mutex};

#[derive(Clone, Debug, PartialEq)]
struct SavedProxy {
    service: String,
    kind: &'static str,
    enabled: bool,
    host: String,
    port: String,
}

#[derive(Default)]
pub struct PlatformSystemProxy {
    saved: Mutex<Option<Vec<SavedProxy>>>,
}

fn run(args: &[&str]) -> Result<String, GaleError> {
    let output = Command::new("/usr/sbin/networksetup")
        .args(args)
        .output()
        .map_err(|_| GaleError::Unavailable("networksetup failed".into()))?;
    if !output.status.success() {
        return Err(GaleError::Unavailable("system proxy update failed".into()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn parse(service: &str, kind: &'static str, source: &str) -> Result<SavedProxy, GaleError> {
    let field = |key| {
        source
            .lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.trim())
    };
    let enabled = field("Enabled")
        .ok_or_else(|| GaleError::Unavailable("cannot read system proxy".into()))?
        == "Yes";
    if field("Authenticated Proxy Enabled").is_some_and(|v| v == "1" || v == "Yes") {
        return Err(GaleError::Unavailable(
            "an authenticated system proxy cannot be replaced safely".into(),
        ));
    }
    Ok(SavedProxy {
        service: service.into(),
        kind,
        enabled,
        host: field("Server").unwrap_or_default().into(),
        port: field("Port").unwrap_or("0").into(),
    })
}

fn restore(saved: &[SavedProxy]) -> Result<(), GaleError> {
    let mut error = None;
    for proxy in saved {
        let result = (|| {
            // Restore the previous server even when that proxy was disabled.
            if !proxy.host.is_empty() && proxy.port != "0" {
                run(&[
                    &format!("-set{}proxy", proxy.kind),
                    &proxy.service,
                    &proxy.host,
                    &proxy.port,
                ])?;
            }
            run(&[
                &format!("-set{}proxystate", proxy.kind),
                &proxy.service,
                if proxy.enabled { "on" } else { "off" },
            ])?;
            Ok::<_, GaleError>(())
        })();
        if let Err(e) = result {
            error = Some(e);
        }
    }
    error.map_or(Ok(()), Err)
}

impl SystemProxy for PlatformSystemProxy {
    fn set_enabled(&self, address: &ProxyAddress, enabled: bool) -> Result<(), GaleError> {
        if !enabled {
            return self.restore();
        }
        let mut owned = self
            .saved
            .lock()
            .map_err(|_| GaleError::Unavailable("proxy state lock failed".into()))?;
        if owned.is_some() {
            return Ok(());
        }
        let services = run(&["-listallnetworkservices"])?;
        let mut saved = Vec::new();
        for service in services
            .lines()
            .skip(1)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with('*'))
        {
            for kind in ["web", "secureweb", "socksfirewall"] {
                saved.push(parse(
                    service,
                    kind,
                    &run(&[&format!("-get{kind}proxy"), service])?,
                )?);
            }
        }
        if saved.is_empty() {
            return Err(GaleError::Unavailable("no enabled network service".into()));
        }
        // Record ownership before writes so a failed update can still be restored.
        *owned = Some(saved.clone());
        for proxy in &saved {
            let result = (|| {
                run(&[
                    &format!("-set{}proxy", proxy.kind),
                    &proxy.service,
                    &address.host,
                    &address.port.to_string(),
                ])?;
                run(&[
                    &format!("-set{}proxystate", proxy.kind),
                    &proxy.service,
                    "on",
                ])?;
                Ok::<_, GaleError>(())
            })();
            if let Err(error) = result {
                if restore(&saved).is_ok() {
                    *owned = None;
                }
                return Err(error);
            }
        }
        Ok(())
    }
    fn restore(&self) -> Result<(), GaleError> {
        let mut owned = self
            .saved
            .lock()
            .map_err(|_| GaleError::Unavailable("proxy state lock failed".into()))?;
        if let Some(saved) = owned.as_ref() {
            restore(saved)?;
            *owned = None;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_saved_state_without_touching_host() -> Result<(), GaleError> {
        let parsed = parse(
            "Wi-Fi",
            "web",
            "Enabled: Yes\nServer: proxy.example\nPort: 8080\nAuthenticated Proxy Enabled: 0\n",
        )?;
        assert!(parsed.enabled);
        assert_eq!(parsed.port, "8080");
        assert_eq!(parsed.host, "proxy.example");
        assert!(
            parse(
                "Wi-Fi",
                "web",
                "Enabled: Yes\nAuthenticated Proxy Enabled: 1"
            )
            .is_err()
        );
        Ok(())
    }
}
