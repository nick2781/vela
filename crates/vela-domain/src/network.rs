use crate::{OutboundMode, VelaError};
use serde::{Deserialize, Serialize};

/// Default local & private network bypass domains applied when System Proxy is enabled.
pub const DEFAULT_BYPASS_DOMAINS: &[&str] = &[
    "127.0.0.1",
    "127.0.0.0/8",
    "localhost",
    "*.localhost",
    "*.local",
    "*.lan",
    "10.0.0.0/8",
    "100.64.0.0/10",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "169.254.0.0/16",
    "198.18.0.0/15",
    "::1",
    "fc00::/7",
    "fe80::/10",
];

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct ProxyBypassSettings {
    pub use_default: bool,
    pub custom: Vec<String>,
}

impl Default for ProxyBypassSettings {
    fn default() -> Self {
        Self {
            use_default: true,
            custom: Vec::new(),
        }
    }
}

impl ProxyBypassSettings {
    /// Returns the deduplicated effective list of bypass domains to apply to the OS.
    pub fn effective_domains(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.use_default {
            for entry in DEFAULT_BYPASS_DOMAINS {
                push_unique(&mut out, entry);
            }
        }
        for entry in &self.custom {
            let trimmed = entry.trim();
            if is_valid_bypass_entry(trimmed) {
                push_unique(&mut out, trimmed);
            }
        }
        out
    }

    /// Parses comma, semicolon, or newline separated custom bypass entries.
    pub fn parse_custom(text: &str) -> Result<Vec<String>, VelaError> {
        let mut parsed = Vec::new();
        for token in text.split([',', ';', '\n', '\r']) {
            let trimmed = token.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !is_valid_bypass_entry(trimmed) {
                return Err(VelaError::Configuration(format!(
                    "invalid bypass entry: {trimmed}"
                )));
            }
            push_unique(&mut parsed, trimmed);
        }
        Ok(parsed)
    }

    pub fn format_custom(&self) -> String {
        self.custom.join("\n")
    }
}

fn push_unique(list: &mut Vec<String>, item: &str) {
    if !list
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(item))
    {
        list.push(item.to_owned());
    }
}

pub fn is_valid_bypass_entry(entry: &str) -> bool {
    !entry.is_empty()
        && !entry.starts_with('-')
        && entry.len() <= 255
        && entry.chars().all(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(
                    ch,
                    '.' | '-' | '_' | '*' | ':' | '/' | '[' | ']' | '<' | '>'
                )
        })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum EnhancedServiceState {
    #[default]
    Unavailable,
    NotInstalled,
    Ready,
    NeedsUpdate,
    Incompatible,
    Busy,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct EnhancedServiceInfo {
    pub state: EnhancedServiceState,
    pub installed_version: Option<String>,
    pub bundled_version: Option<String>,
    pub core_outdated: bool,
    pub can_install: bool,
    pub can_uninstall: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct NetworkEnvironment {
    pub service: Option<String>,
    pub interface: Option<String>,
    pub ssid: Option<String>,
    pub gateway: Option<String>,
    pub is_wifi: bool,
    pub ssid_redacted: bool,
}

impl NetworkEnvironment {
    pub fn summary(&self) -> Option<String> {
        let mut parts = Vec::new();
        if let Some(ssid) = &self.ssid {
            parts.push(ssid.clone());
        } else if let Some(service) = &self.service {
            parts.push(service.clone());
        }
        if let Some(gateway) = &self.gateway {
            parts.push(gateway.clone());
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    pub fn preferred_match(&self) -> Option<(NetworkMatchKind, String)> {
        if let Some(ssid) = &self.ssid {
            return Some((NetworkMatchKind::Ssid, ssid.clone()));
        }
        if let Some(gateway) = &self.gateway {
            return Some((NetworkMatchKind::Gateway, gateway.clone()));
        }
        self.service
            .as_ref()
            .map(|service| (NetworkMatchKind::Service, service.clone()))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum NetworkMatchKind {
    #[default]
    Ssid,
    Gateway,
    Service,
}

impl NetworkMatchKind {
    pub const ALL: [Self; 3] = [Self::Ssid, Self::Gateway, Self::Service];
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct NetworkAutomationRule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub match_kind: NetworkMatchKind,
    pub pattern: String,
    pub mode: Option<OutboundMode>,
    pub system_proxy: Option<bool>,
}

impl Default for NetworkAutomationRule {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            enabled: true,
            match_kind: NetworkMatchKind::Ssid,
            pattern: String::new(),
            mode: None,
            system_proxy: None,
        }
    }
}

impl NetworkAutomationRule {
    pub fn matches(&self, env: &NetworkEnvironment) -> bool {
        if !self.enabled {
            return false;
        }
        let pattern = self.pattern.trim();
        if pattern.is_empty() {
            return false;
        }
        let candidate = match self.match_kind {
            NetworkMatchKind::Ssid => env.ssid.as_deref(),
            NetworkMatchKind::Gateway => env.gateway.as_deref(),
            NetworkMatchKind::Service => env.service.as_deref(),
        };
        candidate.is_some_and(|value| wildcard_matches_ignore_case(pattern, value.trim()))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct NetworkAutomationSettings {
    pub enabled: bool,
    pub rules: Vec<NetworkAutomationRule>,
}

impl NetworkAutomationSettings {
    pub fn first_match(&self, env: &NetworkEnvironment) -> Option<&NetworkAutomationRule> {
        if !self.enabled {
            return None;
        }
        self.rules.iter().find(|rule| rule.matches(env))
    }
}

fn wildcard_matches_ignore_case(pattern: &str, value: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let v: Vec<char> = value.to_lowercase().chars().collect();
    let (mut pi, mut vi) = (0, 0);
    let (mut star_idx, mut match_idx) = (None, 0);
    while vi < v.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == v[vi]) {
            pi += 1;
            vi += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_idx = Some(pi);
            match_idx = vi;
            pi += 1;
        } else if let Some(star) = star_idx {
            pi = star + 1;
            match_idx += 1;
            vi = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bypass_parsing_rejects_flag_injection_and_deduplicates() -> Result<(), VelaError> {
        let custom = ProxyBypassSettings::parse_custom("*.corp.local, 10.1.0.0/16\n*.CORP.LOCAL")?;
        assert_eq!(custom, vec!["*.corp.local", "10.1.0.0/16"]);
        assert!(ProxyBypassSettings::parse_custom("-setwebproxy").is_err());
        assert!(ProxyBypassSettings::parse_custom("bad host").is_err());

        let settings = ProxyBypassSettings {
            use_default: true,
            custom: vec!["localhost".into(), "internal.example".into()],
        };
        let effective = settings.effective_domains();
        assert!(effective.contains(&"127.0.0.1".into()));
        assert!(effective.contains(&"internal.example".into()));
        assert_eq!(
            effective
                .iter()
                .filter(|item| item.eq_ignore_ascii_case("localhost"))
                .count(),
            1
        );
        Ok(())
    }

    #[test]
    fn network_automation_matches_ssid_gateway_and_wildcards() {
        let env = NetworkEnvironment {
            service: Some("Wi-Fi".into()),
            interface: Some("en0".into()),
            ssid: Some("Office-5G".into()),
            gateway: Some("10.20.0.1".into()),
            is_wifi: true,
            ssid_redacted: false,
        };
        let ssid_rule = NetworkAutomationRule {
            id: "1".into(),
            name: "Office".into(),
            enabled: true,
            match_kind: NetworkMatchKind::Ssid,
            pattern: "office-*".into(),
            mode: Some(OutboundMode::Direct),
            system_proxy: Some(false),
        };
        assert!(ssid_rule.matches(&env));

        let gw_rule = NetworkAutomationRule {
            id: "2".into(),
            name: "Corp GW".into(),
            enabled: true,
            match_kind: NetworkMatchKind::Gateway,
            pattern: "10.20.*".into(),
            mode: Some(OutboundMode::Rule),
            system_proxy: None,
        };
        assert!(gw_rule.matches(&env));

        let settings = NetworkAutomationSettings {
            enabled: true,
            rules: vec![ssid_rule, gw_rule],
        };
        assert_eq!(settings.first_match(&env).map(|r| r.id.as_str()), Some("1"));
    }
}
