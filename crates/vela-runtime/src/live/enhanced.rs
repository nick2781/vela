use super::{Live, disk};
use serde_json::{Value, json};
use std::path::Path;
use vela_domain::{OutboundMode, ProxySnapshot, VelaError};
use vela_engine::{ControllerEndpoint, EngineClient};
use vela_service::enhanced::{SESSION_FILE, Service, Session};

fn expand_system_dns(config: &mut Value, system_dns: &[String]) {
    if system_dns.is_empty() {
        return;
    }
    let Some(dns) = config.get_mut("dns").and_then(Value::as_object_mut) else {
        return;
    };
    let expand_array = |arr: &mut Vec<Value>| {
        let mut out = Vec::with_capacity(arr.len() + system_dns.len());
        for item in arr.drain(..) {
            if item
                .as_str()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("system"))
            {
                for server in system_dns {
                    if !out
                        .iter()
                        .any(|existing: &Value| existing.as_str() == Some(server.as_str()))
                    {
                        out.push(Value::String(server.clone()));
                    }
                }
            } else {
                out.push(item);
            }
        }
        *arr = out;
    };
    for key in [
        "nameserver",
        "default-nameserver",
        "direct-nameserver",
        "proxy-server-nameserver",
        "fallback",
    ] {
        if let Some(arr) = dns.get_mut(key).and_then(Value::as_array_mut) {
            expand_array(arr);
        }
    }
    if let Some(policy) = dns
        .get_mut("nameserver-policy")
        .and_then(Value::as_object_mut)
    {
        for value in policy.values_mut() {
            if value
                .as_str()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("system"))
            {
                if system_dns.len() == 1 {
                    *value = Value::String(system_dns[0].clone());
                } else {
                    *value = Value::Array(system_dns.iter().cloned().map(Value::String).collect());
                }
            } else if let Some(arr) = value.as_array_mut() {
                expand_array(arr);
            }
        }
    }
}

pub(super) fn configuration(payload: &str, mode: OutboundMode) -> Result<Value, VelaError> {
    let mut config = vela_config::decode_yaml(payload)?;
    let system_dns = vela_platform::system_dns_servers();
    expand_system_dns(&mut config, &system_dns);
    let map = config.as_object_mut().ok_or_else(|| {
        VelaError::Configuration("Concord configuration must be a mapping".into())
    })?;
    let tun = map.entry("tun").or_insert_with(|| json!({}));
    let tun = tun.as_object_mut().ok_or_else(|| {
        VelaError::Configuration("TUN Mode requires a TUN configuration mapping".into())
    })?;
    tun.insert("enable".into(), json!(true));
    tun.insert("auto-route".into(), json!(true));
    tun.insert("auto-detect-interface".into(), json!(true));
    tun.entry("stack").or_insert_with(|| json!("mixed"));
    tun.entry("mtu").or_insert_with(|| json!(1500));
    tun.entry("route-exclude-address").or_insert_with(|| {
        json!([
            "127.0.0.0/8",
            "10.0.0.0/8",
            "172.16.0.0/12",
            "192.168.0.0/16",
            "100.64.0.0/10",
            "169.254.0.0/16",
            "224.0.0.0/4",
            "::1/128",
            "fc00::/7",
            "fe80::/10",
            "ff00::/8",
        ])
    });
    map.insert("mode".into(), json!(mode));
    Ok(config)
}

pub(super) async fn recover(home: &Path) -> Result<(), VelaError> {
    let journal = home.join(SESSION_FILE);
    let data = match tokio::fs::read(&journal).await {
        Ok(data) => data,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(VelaError::Io(error.kind().to_string())),
    };
    let session: Session = serde_json::from_slice(&data)
        .map_err(|_| VelaError::Configuration("TUN Mode recovery file is invalid".into()))?;
    session.stop().await?;
    remove_journal(&journal).await
}

async fn remove_journal(path: &Path) -> Result<(), VelaError> {
    match tokio::fs::remove_file(path).await {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(VelaError::Io(error.kind().to_string())),
    }
}

impl Live {
    pub(super) async fn set_enhanced(&mut self, enabled: bool) -> Result<(), VelaError> {
        if enabled == self.enhanced.is_some() {
            return self.refresh().await;
        }
        let selection = self.proxies.clone();
        let mode = self.settings.mode;
        if !enabled {
            self.stop_enhanced().await?;
            return self.resume_sidecar(mode, &selection).await;
        }
        let repo = self.repo.clone();
        let config = disk(move || {
            let payload = repo.runtime_payload()?.ok_or_else(|| {
                VelaError::Unavailable("Start the Vela sidecar before enabling TUN Mode".into())
            })?;
            configuration(&payload, mode)
        })
        .await?;
        let core_path = self
            .core
            .as_ref()
            .map(|core| core.executable().to_path_buf());
        let mut session = Service::prepare(self.repo.root(), core_path)
            .await?
            .session()?;
        let client = EngineClient::new(
            ControllerEndpoint::parse(&session.controller_url())?,
            Some(session.secret()),
        )?;
        let sidecar = self.core.as_mut().ok_or(VelaError::CommandUnavailable)?;
        let journal = self.repo.root().join(SESSION_FILE);
        let bytes = serde_json::to_vec(&session).map_err(|_| {
            VelaError::Configuration("Could not record the TUN Mode session".into())
        })?;
        disk(move || vela_config::write_atomic(&journal, &bytes)).await?;

        let mixed_port = self.settings.mixed_port;
        let result = async {
            sidecar.stop().await?;
            super::wait_for_port_release(mixed_port).await;
            session.start(config).await
        }
        .await;
        self.enhanced = Some(session);
        let result = async {
            result?;
            self.client = client;
            self.wait_for_core().await?;
            if !self.settings.tun {
                return Err(VelaError::Unavailable(
                    "Concord did not enable its TUN interface".into(),
                ));
            }
            self.restore_selectors(&selection).await
        }
        .await;
        if let Err(error) = result {
            self.stop_enhanced().await?;
            self.resume_sidecar(mode, &selection).await?;
            return Err(error);
        }
        self.refresh_service_status().await;
        Ok(())
    }

    pub(super) async fn refresh_service_status(&mut self) {
        if !self.settings.managed_core {
            return;
        }
        let core_path = self
            .core
            .as_ref()
            .map(|core| core.executable().to_path_buf());
        let info = vela_service::enhanced::inspect(core_path).await;
        self.settings.managed_tun_available = vela_service::enhanced::available();
        self.settings.enhanced_service = info;
    }

    pub(super) async fn reinstall_service(&mut self) -> Result<(), VelaError> {
        if !self.settings.managed_core {
            return Err(VelaError::Unavailable(
                "Privileged service management requires a Vela-managed core".into(),
            ));
        }
        let was_enhanced = self.enhanced.is_some();
        let selection = self.proxies.clone();
        let mode = self.settings.mode;
        if was_enhanced {
            self.stop_enhanced().await?;
            self.resume_sidecar(mode, &selection).await?;
        }
        let core_path = self
            .core
            .as_ref()
            .map(|core| core.executable().to_path_buf());
        let result = vela_service::enhanced::reinstall(self.repo.root(), core_path).await;
        self.refresh_service_status().await;
        result
    }

    pub(super) async fn uninstall_service(&mut self) -> Result<(), VelaError> {
        if !self.settings.managed_core {
            return Err(VelaError::Unavailable(
                "Privileged service management requires a Vela-managed core".into(),
            ));
        }
        let was_enhanced = self.enhanced.is_some();
        let selection = self.proxies.clone();
        let mode = self.settings.mode;
        if was_enhanced {
            self.stop_enhanced().await?;
            self.resume_sidecar(mode, &selection).await?;
        }
        let result = vela_service::enhanced::uninstall().await;
        self.refresh_service_status().await;
        result
    }

    pub(super) async fn stop_enhanced(&mut self) -> Result<(), VelaError> {
        if let Some(session) = &self.enhanced {
            let mixed_port = self.settings.mixed_port;
            session.stop().await?;
            super::wait_for_port_release(mixed_port).await;
            self.enhanced = None;
            self.client = self.normal_client.clone();
            self.settings.tun = false;
            self.settings.connected = false;
            if let Err(error) = remove_journal(&self.repo.root().join(SESSION_FILE)).await {
                tracing::warn!(%error, "stopped TUN Mode but did not remove its recovery journal");
            }
        }
        Ok(())
    }

    async fn resume_sidecar(
        &mut self,
        mode: OutboundMode,
        selection: &ProxySnapshot,
    ) -> Result<(), VelaError> {
        let result = async {
            let _ = self
                .core
                .as_mut()
                .ok_or(VelaError::CommandUnavailable)?
                .start()
                .await?;
            self.wait_for_core().await?;
            if self.settings.mode != mode {
                self.client.set_mode(mode).await?;
            }
            self.restore_selectors(selection).await
        }
        .await;
        if result.is_err() && !self.settings.connected {
            self.restore_system_proxy().await?;
        }
        result
    }

    async fn restore_selectors(&mut self, selection: &ProxySnapshot) -> Result<(), VelaError> {
        for group in &selection.groups {
            if group.kind == "Selector"
                && self.proxies.groups.iter().any(|current| {
                    current.name == group.name
                        && current.selected != group.selected
                        && current.nodes.iter().any(|node| node.name == group.selected)
                })
            {
                self.client
                    .select_proxy(&group.name, &group.selected)
                    .await?;
            }
        }
        self.refresh().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enhanced_preserves_proxy_and_tun_settings() -> Result<(), VelaError> {
        let config = configuration(
            "mixed-port: 17890\ntun:\n  enable: false\n  stack: system\n  strict-route: true\n",
            OutboundMode::Direct,
        )?;
        assert_eq!(config["mode"], "direct");
        assert_eq!(config["mixed-port"], 17890);
        assert_eq!(
            config["tun"],
            json!({
                "enable": true, "stack": "system", "strict-route": true,
                "auto-route": true, "auto-detect-interface": true, "mtu": 1500,
                "route-exclude-address": [
                    "127.0.0.0/8",
                    "10.0.0.0/8",
                    "172.16.0.0/12",
                    "192.168.0.0/16",
                    "100.64.0.0/10",
                    "169.254.0.0/16",
                    "224.0.0.0/4",
                    "::1/128",
                    "fc00::/7",
                    "fe80::/10",
                    "ff00::/8",
                ],
            })
        );
        Ok(())
    }

    #[test]
    fn expands_system_dns_placeholders_to_interface_upstreams() {
        let mut config = json!({
            "dns": {
                "enable": true,
                "nameserver": ["system", "https://dns.google/dns-query"],
                "direct-nameserver": ["system"],
                "proxy-server-nameserver": ["system"],
                "nameserver-policy": {
                    "+.corp.internal": "system",
                    "+.example.com": ["system", "1.1.1.1"]
                }
            }
        });
        expand_system_dns(&mut config, &["172.24.4.79".into(), "172.24.4.80".into()]);
        assert_eq!(
            config["dns"]["nameserver"],
            json!(["172.24.4.79", "172.24.4.80", "https://dns.google/dns-query"])
        );
        assert_eq!(
            config["dns"]["direct-nameserver"],
            json!(["172.24.4.79", "172.24.4.80"])
        );
        assert_eq!(
            config["dns"]["proxy-server-nameserver"],
            json!(["172.24.4.79", "172.24.4.80"])
        );
        assert_eq!(
            config["dns"]["nameserver-policy"]["+.corp.internal"],
            json!(["172.24.4.79", "172.24.4.80"])
        );
        assert_eq!(
            config["dns"]["nameserver-policy"]["+.example.com"],
            json!(["172.24.4.79", "172.24.4.80", "1.1.1.1"])
        );
    }
}
