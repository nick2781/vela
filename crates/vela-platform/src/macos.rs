use crate::{ProxyAddress, SystemProxy};
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    process::{Command, Stdio},
    sync::Mutex,
};
use vela_domain::{NetworkEnvironment, VelaError, is_valid_bypass_entry};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
enum ProxyKind {
    Web,
    SecureWeb,
    // Kept for backward-compatible recovery of proxy-ownership journals written by <= v1.1.0.
    // Enabling macOS SOCKSFirewallProxy alongside HTTP/HTTPS + TUN forces apps like DingTalk
    // (Bifrost/Gaea) and Cronet/TTNet updaters onto a fragile SOCKS5 path instead of TUN.
    SocksFirewall,
}

const MANAGED_PROXY_KINDS: [ProxyKind; 2] = [ProxyKind::Web, ProxyKind::SecureWeb];

impl ProxyKind {
    fn name(self) -> &'static str {
        match self {
            Self::Web => "web",
            Self::SecureWeb => "secureweb",
            Self::SocksFirewall => "socksfirewall",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
struct SavedProxy {
    service: String,
    kind: ProxyKind,
    enabled: bool,
    authenticated: bool,
    host: String,
    port: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
struct SavedBypass {
    service: String,
    domains: Vec<String>,
}

#[derive(Deserialize, Serialize)]
struct ProxyOwnership {
    address: ProxyAddress,
    previous: Vec<SavedProxy>,
    #[serde(default)]
    previous_bypass: Vec<SavedBypass>,
}

#[derive(Default)]
pub struct PlatformSystemProxy {
    saved: Mutex<Option<ProxyOwnership>>,
}

fn run(args: &[&str]) -> Result<String, VelaError> {
    let output = Command::new("/usr/sbin/networksetup")
        .args(args)
        .output()
        .map_err(|_| VelaError::Unavailable("networksetup failed".into()))?;
    if !output.status.success() {
        return Err(VelaError::Unavailable("system proxy update failed".into()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn dynamic_store(path: &str) -> Result<String, VelaError> {
    let mut child = Command::new("/usr/sbin/scutil")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| VelaError::Unavailable("cannot access system network state".into()))?;
    if let Some(mut stdin) = child.stdin.take() {
        writeln!(stdin, "show {path}").map_err(|error| VelaError::Io(error.kind().to_string()))?;
    }
    let output = child
        .wait_with_output()
        .map_err(|error| VelaError::Io(error.kind().to_string()))?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn dictionary_string<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.trim() == key)
        .map(|(_, value)| value.trim())
        .filter(|value| !value.is_empty())
}

fn is_service_uuid(id: &str) -> bool {
    id.len() == 36
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
}

/// Returns true when macOS reports an active primary IPv6 network service.
///
/// Mirrors Surge's IPv6 availability probe so Concord avoids returning unreachable AAAA
/// records and failing DIRECT dials with `no route to host` on IPv4-only networks.
pub fn has_ipv6_connectivity() -> bool {
    let Ok(ipv6) = dynamic_store("State:/Network/Global/IPv6") else {
        return false;
    };
    dictionary_string(&ipv6, "PrimaryService").is_some_and(is_service_uuid)
}

fn is_usable_upstream_dns(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            let is_tun_fake = a == 198 && (b == 18 || b == 19);
            !v4.is_loopback() && !v4.is_unspecified() && !v4.is_link_local() && !is_tun_fake
        }
        std::net::IpAddr::V6(v6) => {
            let is_link_local = (v6.segments()[0] & 0xffc0) == 0xfe80;
            !v6.is_loopback() && !v6.is_unspecified() && !is_link_local
        }
    }
}

fn format_dns_upstream(ip: std::net::IpAddr) -> String {
    match ip {
        std::net::IpAddr::V4(v4) => v4.to_string(),
        std::net::IpAddr::V6(v6) => format!("[{v6}]"),
    }
}

fn parse_scutil_dns(output: &str) -> Vec<String> {
    let mut servers = Vec::new();
    let mut in_resolver = false;
    let mut has_domain = false;
    let mut block_ips: Vec<std::net::IpAddr> = Vec::new();
    let flush = |has_domain: bool, block_ips: &mut Vec<std::net::IpAddr>, out: &mut Vec<String>| {
        if !has_domain {
            for ip in block_ips.drain(..) {
                if is_usable_upstream_dns(ip) {
                    let formatted = format_dns_upstream(ip);
                    if !out.contains(&formatted) {
                        out.push(formatted);
                    }
                }
            }
        } else {
            block_ips.clear();
        }
    };
    for raw in output.lines() {
        let line = raw.trim();
        if line.starts_with("resolver #") {
            if in_resolver {
                flush(has_domain, &mut block_ips, &mut servers);
            }
            in_resolver = true;
            has_domain = false;
            continue;
        }
        if !in_resolver {
            continue;
        }
        if let Some((key, val)) = line.split_once(':') {
            let key = key.trim();
            let val = val.trim();
            if key == "domain" && !val.is_empty() {
                has_domain = true;
            } else if key.starts_with("nameserver[")
                && let Ok(ip) = val.parse::<std::net::IpAddr>()
            {
                block_ips.push(ip);
            }
        }
    }
    if in_resolver {
        flush(has_domain, &mut block_ips, &mut servers);
    }
    servers
}

/// Returns real non-TUN upstream DNS servers configured on macOS network interfaces.
///
/// When TUN Mode sets `resolver #1` to `198.18.0.2`, macOS mirrors `198.18.0.2` into
/// `/etc/resolv.conf`. Reading `scutil --dns` preserves the underlying interface DHCP/corporate
/// DNS servers (such as `172.24.4.79` on `en0`) so profiles using `nameserver: [system]` do not
/// fall back to poisoned public UDP DNS.
pub fn system_dns_servers() -> Vec<String> {
    let Ok(output) = Command::new("/usr/sbin/scutil")
        .arg("--dns")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    parse_scutil_dns(&String::from_utf8_lossy(&output.stdout))
}

fn active_services() -> Result<Vec<String>, VelaError> {
    let mut services = Vec::new();
    for family in ["IPv4", "IPv6"] {
        let state = dynamic_store(&format!("State:/Network/Global/{family}"))?;
        if let Some(id) = dictionary_string(&state, "PrimaryService")
            && is_service_uuid(id)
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
        return Err(VelaError::Unavailable(
            "no active macOS network service".into(),
        ));
    }
    Ok(services)
}

fn parse_ipconfig_ssid(summary: &str) -> (Option<String>, bool) {
    let Some(raw) = dictionary_string(summary, "SSID") else {
        return (None, false);
    };
    if raw.eq_ignore_ascii_case("<redacted>") {
        (None, true)
    } else {
        (Some(raw.to_owned()), false)
    }
}

fn parse_airport_ssid(airport: &str) -> (Option<String>, bool) {
    let Some(raw) = dictionary_string(airport, "SSID_STR") else {
        return (None, false);
    };
    if raw.eq_ignore_ascii_case("<redacted>") {
        (None, true)
    } else {
        (Some(raw.to_owned()), false)
    }
}

/// Probes the active macOS network service, gateway router, and best-effort Wi-Fi SSID.
///
/// On macOS 14+, SSID may be redacted without Location Services permission; gateway IP
/// and network service name remain available through `scutil`.
pub fn network_environment() -> NetworkEnvironment {
    let Ok(ipv4) = dynamic_store("State:/Network/Global/IPv4") else {
        return NetworkEnvironment::default();
    };
    let primary_id = dictionary_string(&ipv4, "PrimaryService").filter(|id| is_service_uuid(id));
    let interface = dictionary_string(&ipv4, "PrimaryInterface").map(str::to_owned);
    let gateway = dictionary_string(&ipv4, "Router").map(str::to_owned);
    let mut service = None;
    let mut is_wifi = false;
    if let Some(id) = primary_id {
        if let Ok(setup) = dynamic_store(&format!("Setup:/Network/Service/{id}")) {
            service = dictionary_string(&setup, "UserDefinedName").map(str::to_owned);
        }
        if let Ok(iface_setup) = dynamic_store(&format!("Setup:/Network/Service/{id}/Interface")) {
            is_wifi = dictionary_string(&iface_setup, "Hardware")
                .is_some_and(|hw| hw.eq_ignore_ascii_case("AirPort"));
        }
    }
    if !is_wifi {
        is_wifi = service
            .as_deref()
            .is_some_and(|name| name.contains("Wi-Fi") || name.contains("AirPort"));
    }

    let mut ssid = None;
    let mut ssid_redacted = false;
    if is_wifi
        && let Some(iface) = interface.as_deref()
        && iface
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        if let Ok(airport) = dynamic_store(&format!("State:/Network/Interface/{iface}/AirPort")) {
            let (found, redacted) = parse_airport_ssid(&airport);
            ssid = found;
            ssid_redacted = redacted;
        }
        if ssid.is_none()
            && let Ok(output) = Command::new("/usr/sbin/ipconfig")
                .args(["getsummary", iface])
                .output()
            && output.status.success()
        {
            let text = String::from_utf8_lossy(&output.stdout);
            let (found, redacted) = parse_ipconfig_ssid(&text);
            if found.is_some() {
                ssid = found;
                ssid_redacted = false;
            } else if redacted {
                ssid_redacted = true;
            }
        }
        if ssid.is_none() && !ssid_redacted {
            // Active Wi-Fi without an unredacted SSID on macOS 14+ behaves as redacted.
            ssid_redacted = gateway.is_some();
        }
    }

    NetworkEnvironment {
        service,
        interface,
        ssid,
        gateway,
        is_wifi,
        ssid_redacted,
    }
}

fn parse(service: &str, kind: ProxyKind, source: &str) -> Result<SavedProxy, VelaError> {
    let field = |key| {
        source
            .lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| *k == key)
            .map(|(_, v)| v.trim())
    };
    let enabled = field("Enabled")
        .ok_or_else(|| VelaError::Unavailable("cannot read system proxy".into()))?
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

fn parse_bypass_output(source: &str) -> Vec<String> {
    let mut domains = Vec::new();
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("There aren't any bypass domains") {
            continue;
        }
        domains.push(trimmed.to_owned());
    }
    domains
}

fn current_bypass(service: &str) -> Result<SavedBypass, VelaError> {
    let output = run(&["-getproxybypassdomains", service])?;
    Ok(SavedBypass {
        service: service.into(),
        domains: parse_bypass_output(&output),
    })
}

fn set_bypass(service: &str, domains: &[String]) -> Result<(), VelaError> {
    if domains.is_empty() {
        run(&["-setproxybypassdomains", service, "Empty"])?;
        return Ok(());
    }
    let mut args = Vec::with_capacity(domains.len() + 2);
    args.push("-setproxybypassdomains");
    args.push(service);
    for domain in domains {
        let trimmed = domain.trim();
        if is_valid_bypass_entry(trimmed) {
            args.push(trimmed);
        }
    }
    if args.len() == 2 {
        args.push("Empty");
    }
    run(&args)?;
    Ok(())
}

fn same_address(proxy: &SavedProxy, address: &ProxyAddress) -> bool {
    !proxy.authenticated
        && proxy.host == address.host
        && proxy.port.parse().ok() == Some(address.port)
}

fn owns(proxy: &SavedProxy, address: &ProxyAddress) -> bool {
    proxy.enabled && same_address(proxy, address)
}

fn current_proxies() -> Result<(Vec<String>, Vec<SavedProxy>), VelaError> {
    let services = active_services()?;
    let mut current = Vec::new();
    for service in &services {
        for kind in MANAGED_PROXY_KINDS {
            let proxy = parse(
                service,
                kind,
                &run(&[&format!("-get{}proxy", kind.name()), service])?,
            )?;
            if proxy.authenticated {
                return Err(VelaError::Unavailable(
                    "an authenticated system proxy cannot be replaced safely".into(),
                ));
            }
            current.push(proxy);
        }
    }
    Ok((services, current))
}

fn set_proxy(proxy: &SavedProxy, address: &ProxyAddress) -> Result<(), VelaError> {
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

fn reconcile_bypass_plan(
    saved: &ProxyOwnership,
    current: Vec<SavedBypass>,
) -> (Vec<SavedBypass>, Vec<String>) {
    let mut previous = saved.previous_bypass.clone();
    let mut reapply = Vec::new();
    for bypass in current {
        if bypass.domains == saved.address.bypass {
            continue;
        }
        if !previous.iter().any(|old| old.service == bypass.service) {
            previous.push(bypass.clone());
        }
        reapply.push(bypass.service);
    }
    (previous, reapply)
}

fn restore(saved: &ProxyOwnership) -> Result<(), VelaError> {
    let mut error = None;
    let mut restored_services = Vec::new();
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
            if !restored_services
                .iter()
                .any(|service| service == &proxy.service)
            {
                restored_services.push(proxy.service.clone());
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
            Ok::<_, VelaError>(())
        })();
        if let Err(e) = result {
            error = Some(e);
        }
    }
    for bypass in &saved.previous_bypass {
        let result = (|| {
            let current = current_bypass(&bypass.service)?;
            let owned_service = restored_services
                .iter()
                .any(|service| service == &bypass.service);
            if owned_service || current.domains == saved.address.bypass {
                set_bypass(&bypass.service, &bypass.domains)?;
            }
            Ok::<_, VelaError>(())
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
        save: &dyn Fn(&[u8]) -> Result<(), VelaError>,
    ) -> Result<(), VelaError> {
        let mut owned = self
            .saved
            .lock()
            .map_err(|_| VelaError::Unavailable("proxy state lock failed".into()))?;
        if let Some(saved) = owned.as_mut() {
            if saved.address == *address {
                return Ok(());
            }
            let updated = ProxyOwnership {
                address: address.clone(),
                previous: saved.previous.clone(),
                previous_bypass: saved.previous_bypass.clone(),
            };
            save(&serde_json::to_vec(&updated).map_err(|_| VelaError::Response)?)?;
            *saved = updated;
            // Apply bypass rules before switching proxy ports so apps never observe an empty bypass list.
            for bypass in &saved.previous_bypass {
                set_bypass(&bypass.service, &address.bypass)?;
            }
            for proxy in &saved.previous {
                set_proxy(proxy, address)?;
            }
            return Ok(());
        }
        let (services, previous) = current_proxies()?;
        let mut previous_bypass = Vec::with_capacity(services.len());
        for service in &services {
            previous_bypass.push(current_bypass(service)?);
        }
        let saved = ProxyOwnership {
            address: address.clone(),
            previous,
            previous_bypass,
        };
        save(&serde_json::to_vec(&saved).map_err(|_| VelaError::Response)?)?;
        let saved = owned.insert(saved);
        // Write bypass domains before enabling proxies so System Proxy + TUN coexistence
        // immediately exempts loopback and 198.18.0.0/15 on the very first SCDynamicStore event.
        for bypass in &saved.previous_bypass {
            if let Err(error) = set_bypass(&bypass.service, &address.bypass) {
                if restore(saved).is_ok() {
                    *owned = None;
                }
                return Err(error);
            }
        }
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

    fn update_bypass(
        &self,
        bypass: &[String],
        save: &dyn Fn(&[u8]) -> Result<(), VelaError>,
    ) -> Result<(), VelaError> {
        let mut owned = self
            .saved
            .lock()
            .map_err(|_| VelaError::Unavailable("proxy state lock failed".into()))?;
        let Some(saved) = owned.as_mut() else {
            return Ok(());
        };
        let services = active_services()?;
        let mut previous_bypass = saved.previous_bypass.clone();
        for service in &services {
            if !previous_bypass
                .iter()
                .any(|entry| &entry.service == service)
            {
                previous_bypass.push(current_bypass(service)?);
            }
        }
        let mut next_address = saved.address.clone();
        next_address.bypass = bypass.to_vec();
        let updated = ProxyOwnership {
            address: next_address,
            previous: saved.previous.clone(),
            previous_bypass,
        };
        save(&serde_json::to_vec(&updated).map_err(|_| VelaError::Response)?)?;
        *saved = updated;
        for service in &services {
            set_bypass(service, &saved.address.bypass)?;
        }
        Ok(())
    }

    fn reconcile(&self, save: &dyn Fn(&[u8]) -> Result<(), VelaError>) -> Result<(), VelaError> {
        let mut owned = self
            .saved
            .lock()
            .map_err(|_| VelaError::Unavailable("proxy state lock failed".into()))?;
        let Some(saved) = owned.as_mut() else {
            return Ok(());
        };
        let (services, current) = current_proxies()?;
        let mut current_bypasses = Vec::with_capacity(services.len());
        for service in &services {
            current_bypasses.push(current_bypass(service)?);
        }
        let (previous, reapply) = reconcile_plan(saved, current);
        let (previous_bypass, reapply_bypass) = reconcile_bypass_plan(saved, current_bypasses);
        if previous != saved.previous || previous_bypass != saved.previous_bypass {
            let updated = ProxyOwnership {
                address: saved.address.clone(),
                previous,
                previous_bypass,
            };
            save(&serde_json::to_vec(&updated).map_err(|_| VelaError::Response)?)?;
            *saved = updated;
        }
        for proxy in &reapply {
            set_proxy(proxy, &saved.address)?;
        }
        for service in &reapply_bypass {
            set_bypass(service, &saved.address.bypass)?;
        }
        Ok(())
    }
    fn recover(&self, data: &[u8]) -> Result<(), VelaError> {
        let saved: ProxyOwnership =
            serde_json::from_slice(data).map_err(|_| VelaError::Response)?;
        if saved.address.host != "127.0.0.1"
            || saved.address.port == 0
            || saved.previous.iter().any(|proxy| proxy.authenticated)
        {
            return Err(VelaError::Response);
        }
        let mut owned = self
            .saved
            .lock()
            .map_err(|_| VelaError::Unavailable("proxy state lock failed".into()))?;
        restore(&saved)?;
        *owned = None;
        Ok(())
    }
    fn restore(&self) -> Result<(), VelaError> {
        let mut owned = self
            .saved
            .lock()
            .map_err(|_| VelaError::Unavailable("proxy state lock failed".into()))?;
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
    fn parses_saved_state_without_touching_host() -> Result<(), VelaError> {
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
            bypass: vec!["localhost".into()],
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
                bypass: vec!["127.0.0.1".into(), "localhost".into()],
            },
            previous: vec![previous.clone()],
            previous_bypass: vec![SavedBypass {
                service: "Wi-Fi".into(),
                domains: vec!["*.local".into()],
            }],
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

        let (prev_bypass, reapply_bypass) = reconcile_bypass_plan(
            &monitored,
            vec![
                SavedBypass {
                    service: "Wi-Fi".into(),
                    domains: vec!["127.0.0.1".into()],
                },
                SavedBypass {
                    service: "Ethernet".into(),
                    domains: vec![],
                },
            ],
        );
        assert_eq!(prev_bypass.len(), 2);
        assert_eq!(reapply_bypass, vec!["Wi-Fi", "Ethernet"]);
    }

    #[test]
    fn parses_bypass_domains_legacy_journal_and_ssid_redaction() -> Result<(), VelaError> {
        assert!(parse_bypass_output("There aren't any bypass domains set on Wi-Fi.\n").is_empty());
        assert_eq!(
            parse_bypass_output("*.local\n169.254/16\n"),
            vec!["*.local", "169.254/16"]
        );

        let legacy = br#"{"address":{"host":"127.0.0.1","port":7890},"previous":[]}"#;
        let decoded: ProxyOwnership =
            serde_json::from_slice(legacy).map_err(|_| VelaError::Response)?;
        assert!(decoded.address.bypass.is_empty());
        assert!(decoded.previous_bypass.is_empty());

        assert_eq!(parse_ipconfig_ssid("  SSID : <redacted>\n"), (None, true));
        assert_eq!(
            parse_ipconfig_ssid("  SSID : Vela-Lab\n"),
            (Some("Vela-Lab".into()), false)
        );
        assert_eq!(
            parse_airport_ssid("  SSID_STR : Home-5G\n"),
            (Some("Home-5G".into()), false)
        );
        assert_eq!(MANAGED_PROXY_KINDS, [ProxyKind::Web, ProxyKind::SecureWeb]);
        let with_legacy_socks = br#"{"address":{"host":"127.0.0.1","port":7897,"bypass":[]},"previous":[{"service":"Wi-Fi","kind":"SocksFirewall","enabled":false,"authenticated":false,"host":"","port":"0"}],"previous_bypass":[]}"#;
        let decoded_socks: ProxyOwnership =
            serde_json::from_slice(with_legacy_socks).map_err(|_| VelaError::Response)?;
        assert_eq!(decoded_socks.previous.len(), 1);
        assert_eq!(decoded_socks.previous[0].kind, ProxyKind::SocksFirewall);
        Ok(())
    }

    #[test]
    fn parses_scutil_dns_skipping_tun_fakeip_and_split_domains() {
        let sample = r#"
DNS configuration

resolver #1
  nameserver[0] : 198.18.0.2
  flags    : Supplemental, Request A records
  order    : 1

resolver #2
  nameserver[0] : 172.24.4.79
  nameserver[1] : 127.0.0.1
  if_index : 14 (en0)
  order    : 200000

resolver #3
  domain   : local
  nameserver[0] : 10.0.0.53
  options  : mdns

DNS configuration (for scoped queries)

resolver #1
  nameserver[0] : 172.24.4.79
  nameserver[1] : 172.24.4.80
  if_index : 14 (en0)
"#;
        assert_eq!(parse_scutil_dns(sample), vec!["172.24.4.79", "172.24.4.80"]);
    }
}
