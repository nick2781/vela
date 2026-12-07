use crate::{ProxyAddress, SystemProxy};
use gale_domain::GaleError;
use std::{
    io::Write,
    process::{Command, Stdio},
    sync::Mutex,
};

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

fn dynamic_store(path: &str) -> Result<String, GaleError> {
    let mut child = Command::new("/usr/sbin/scutil")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| GaleError::Unavailable("cannot access system network state".into()))?;
    if let Some(mut stdin) = child.stdin.take() {
        writeln!(stdin, "show {path}").map_err(|error| GaleError::Io(error.kind().to_string()))?;
    }
    let output = child
        .wait_with_output()
        .map_err(|error| GaleError::Io(error.kind().to_string()))?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn dictionary_string<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim() == key)
        .map(|(_, value)| value.trim())
        .filter(|value| !value.is_empty())
}

fn active_services() -> Result<Vec<String>, GaleError> {
    let mut services = Vec::new();
    for family in ["IPv4", "IPv6"] {
        let state = dynamic_store(&format!("State:/Network/Global/{family}"))?;
        if let Some(id) = dictionary_string(&state, "PrimaryService")
            && id.len() == 36
            && id
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
        {
            let setup = dynamic_store(&format!("Setup:/Network/Service/{id}"))?;
            if let Some(name) = dictionary_string(&setup, "UserDefinedName")
                && !services.iter().any(|service| service == name)
            {
                services.push(name.to_owned());
            }
        }
    }
    if services.is_empty() {
        return Err(GaleError::Unavailable(
            "no active macOS network service".into(),
        ));
    }
    Ok(services)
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
            // networksetup accepts an empty server and port zero for an unset proxy.
            let server = run(&[
                &format!("-set{}proxy", proxy.kind),
                &proxy.service,
                &proxy.host,
                &proxy.port,
            ]);
            // Restore enabled state even if the previous server could not be written.
            run(&[
                &format!("-set{}proxystate", proxy.kind),
                &proxy.service,
                if proxy.enabled { "on" } else { "off" },
            ])?;
            server?;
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
        let mut saved = Vec::new();
        for service in active_services()? {
            for kind in ["web", "secureweb", "socksfirewall"] {
                saved.push(parse(
                    &service,
                    kind,
                    &run(&[&format!("-get{kind}proxy"), &service])?,
                )?);
            }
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
