use crate::{ProxyAddress, SystemProxy};
use gale_domain::GaleError;
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    process::{Command, Stdio},
    sync::Mutex,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
enum ProxyKind {
    Web,
    SecureWeb,
    SocksFirewall,
}

impl ProxyKind {
    fn name(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::SecureWeb => "secureweb",
            Self::SocksFirewall => "socksfirewall",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
struct SavedProxy {
    service: String,
    kind: ProxyKind,
    enabled: bool,
    authenticated: bool,
    host: String,
    port: String,
}

#[derive(Deserialize, Serialize)]
struct ProxyOwnership {
    address: ProxyAddress,
    previous: Vec<SavedProxy>,
}

#[derive(Default)]
pub struct PlatformSystemProxy {
    saved: Mutex<Option<ProxyOwnership>>,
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

fn parse(service: &str, kind: ProxyKind, source: &str) -> Result<SavedProxy, GaleError> {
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
    Ok(SavedProxy {
        service: service.into(),
        kind,
        enabled,
        authenticated: field("Authenticated Proxy Enabled").is_some_and(|v| v == "1" || v == "Yes"),
        host: field("Server").unwrap_or_default().into(),
        port: field("Port").unwrap_or("0").into(),
    })
}

fn same_address(proxy: &SavedProxy, address: &ProxyAddress) -> bool {
    !proxy.authenticated
        && proxy.host == address.host
        && proxy.port.parse().ok() == Some(address.port)
}

fn owns(proxy: &SavedProxy, address: &ProxyAddress) -> bool {
    proxy.enabled && same_address(proxy, address)
}

fn current_proxies() -> Result<Vec<SavedProxy>, GaleError> {
    let mut current = Vec::new();
    for service in active_services()? {
        for kind in [
            ProxyKind::Web,
            ProxyKind::SecureWeb,
            ProxyKind::SocksFirewall,
        ] {
            let proxy = parse(
                &service,
                kind,
                &run(&[&format!("-get{}proxy", kind.name()), &service])?,
            )?;
            if proxy.authenticated {
                return Err(GaleError::Unavailable(
                    "an authenticated system proxy cannot be replaced safely".into(),
                ));
            }
            current.push(proxy);
        }
    }
    Ok(current)
}

fn set_proxy(proxy: &SavedProxy, address: &ProxyAddress) -> Result<(), GaleError> {
    let kind = proxy.kind.name();
    run(&[
        &format!("-set{kind}proxy"),
        &proxy.service,
        &address.host,
        &address.port.to_string(),
    ])?;
    run(&[&format!("-set{kind}proxystate"), &proxy.service, "on"])?;
    Ok(())
}

fn reconcile_plan(
    saved: &ProxyOwnership,
    current: Vec<SavedProxy>,
) -> (Vec<SavedProxy>, Vec<SavedProxy>) {
    let mut previous = saved.previous.clone();
    let mut reapply = Vec::new();
    for proxy in current {
        if owns(&proxy, &saved.address) {
            continue;
        }
        let old = previous
            .iter_mut()
            .find(|old| old.service == proxy.service && old.kind == proxy.kind);
        match old {
            Some(old) if !same_address(&proxy, &saved.address) => *old = proxy.clone(),
            None => previous.push(proxy.clone()),
            _ => {}
        }
        reapply.push(proxy);
    }
    (previous, reapply)
}

fn restore(saved: &ProxyOwnership) -> Result<(), GaleError> {
    let mut error = None;
    for proxy in &saved.previous {
        let result = (|| {
            let kind = proxy.kind.name();
            let current = parse(
                &proxy.service,
                proxy.kind,
                &run(&[&format!("-get{kind}proxy"), &proxy.service])?,
            )?;
            if !owns(&current, &saved.address) {
                return Ok(());
            }
            // networksetup accepts an empty server and port zero for an unset proxy.
            let server = run(&[
                &format!("-set{kind}proxy"),
                &proxy.service,
                &proxy.host,
                &proxy.port,
            ]);
            // Restore enabled state even if the previous server could not be written.
            run(&[
                &format!("-set{kind}proxystate"),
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
    fn enable(
        &self,
        address: &ProxyAddress,
        save: &dyn Fn(&[u8]) -> Result<(), GaleError>,
    ) -> Result<(), GaleError> {
        let mut owned = self
            .saved
            .lock()
            .map_err(|_| GaleError::Unavailable("proxy state lock failed".into()))?;
        if owned.is_some() {
            return Ok(());
        }
        let saved = ProxyOwnership {
            address: address.clone(),
            previous: current_proxies()?,
        };
        save(&serde_json::to_vec(&saved).map_err(|_| GaleError::Response)?)?;
        let saved = owned.insert(saved);
        for proxy in &saved.previous {
            if let Err(error) = set_proxy(proxy, address) {
                if restore(saved).is_ok() {
                    *owned = None;
                }
                return Err(error);
            }
        }
        Ok(())
    }

    fn reconcile(&self, save: &dyn Fn(&[u8]) -> Result<(), GaleError>) -> Result<(), GaleError> {
        let mut owned = self
            .saved
            .lock()
            .map_err(|_| GaleError::Unavailable("proxy state lock failed".into()))?;
        let Some(saved) = owned.as_mut() else {
            return Ok(());
        };
        let (previous, reapply) = reconcile_plan(saved, current_proxies()?);
        if previous != saved.previous {
            let updated = ProxyOwnership {
                address: saved.address.clone(),
                previous,
            };
            save(&serde_json::to_vec(&updated).map_err(|_| GaleError::Response)?)?;
            *saved = updated;
        }
        for proxy in &reapply {
            set_proxy(proxy, &saved.address)?;
        }
        Ok(())
    }
    fn recover(&self, data: &[u8]) -> Result<(), GaleError> {
        let saved: ProxyOwnership =
            serde_json::from_slice(data).map_err(|_| GaleError::Response)?;
        if saved.address.host != "127.0.0.1"
            || saved.address.port == 0
            || saved.previous.iter().any(|proxy| proxy.authenticated)
        {
            return Err(GaleError::Response);
        }
        let mut owned = self
            .saved
            .lock()
            .map_err(|_| GaleError::Unavailable("proxy state lock failed".into()))?;
        restore(&saved)?;
        *owned = None;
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
            ProxyKind::Web,
            "Enabled: Yes\nServer: proxy.example\nPort: 8080\nAuthenticated Proxy Enabled: 0\n",
        )?;
        assert!(parsed.enabled);
        assert_eq!(parsed.port, "8080");
        assert_eq!(parsed.host, "proxy.example");
        let owned = ProxyAddress {
            host: "127.0.0.1".into(),
            port: 7890,
        };
        let mut current = parse(
            "Wi-Fi",
            ProxyKind::Web,
            "Enabled: Yes\nServer: 127.0.0.1\nPort: 7890\nAuthenticated Proxy Enabled: 0",
        )?;
        assert!(owns(&current, &owned));
        current.authenticated = true;
        assert!(!owns(&current, &owned));
        current.authenticated = false;
        current.port = "7891".into();
        assert!(!owns(&current, &owned));
        Ok(())
    }

    #[test]
    fn guard_retains_previous_values_and_records_new_overrides() {
        let previous = SavedProxy {
            service: "Wi-Fi".into(),
            kind: ProxyKind::Web,
            enabled: false,
            authenticated: false,
            host: String::new(),
            port: "0".into(),
        };
        let monitored = ProxyOwnership {
            address: ProxyAddress {
                host: "127.0.0.1".into(),
                port: 7890,
            },
            previous: vec![previous.clone()],
        };
        let disabled = SavedProxy {
            host: "127.0.0.1".into(),
            port: "7890".into(),
            ..previous.clone()
        };
        let (restore, reapply) = reconcile_plan(&monitored, vec![disabled.clone()]);
        assert_eq!(restore, vec![previous.clone()]);
        assert_eq!(reapply, vec![disabled]);

        let changed = SavedProxy {
            host: "proxy.example".into(),
            port: "8000".into(),
            enabled: true,
            ..previous.clone()
        };
        let ethernet = SavedProxy {
            service: "Ethernet".into(),
            ..previous
        };
        let (restore, reapply) =
            reconcile_plan(&monitored, vec![changed.clone(), ethernet.clone()]);
        assert_eq!(restore, vec![changed.clone(), ethernet.clone()]);
        assert_eq!(reapply, vec![changed, ethernet]);
    }
}
