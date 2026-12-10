use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const CAPTURE_CAPACITY: usize = 500;
pub const MAX_CAPTURED_BODY_BYTES: usize = 256 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureHeader {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CaptureAction {
    #[default]
    Passthrough,
    Mitm,
    Mocked,
    Rewritten,
    Tunnel,
    Throttled,
    Dropped,
}

impl CaptureAction {
    pub fn label(self) -> &'static str {
        match self {
            Self::Passthrough => "HTTP",
            Self::Mitm => "MITM",
            Self::Mocked => "MOCK",
            Self::Rewritten => "REWRITE",
            Self::Tunnel => "TUNNEL",
            Self::Throttled => "THROTTLE",
            Self::Dropped => "DROPPED",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapturedExchange {
    pub id: u64,
    pub started_at_ms: i64,
    pub local_time: String,
    pub client_ip: String,
    pub method: String,
    pub scheme: String,
    pub host: String,
    pub path: String,
    pub url: String,
    pub status: Option<u16>,
    pub elapsed_ms: u64,
    pub request_headers: Vec<CaptureHeader>,
    pub response_headers: Vec<CaptureHeader>,
    pub request_body: String,
    pub response_body: String,
    pub request_bytes: usize,
    pub response_bytes: usize,
    pub action: CaptureAction,
    pub note: Option<String>,
}

impl CapturedExchange {
    pub fn to_curl(&self) -> String {
        let mut out = format!("curl -X {} {}", self.method, shell_quote(&self.url));
        for header in &self.request_headers {
            let lower = header.name.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "host" | "content-length" | "proxy-connection"
            ) {
                continue;
            }
            out.push_str(&format!(
                " \\\n  -H {}",
                shell_quote(&format!("{}: {}", header.name, header.value))
            ));
        }
        if !self.request_body.is_empty() {
            out.push_str(&format!(
                " \\\n  --data-raw {}",
                shell_quote(&self.request_body)
            ));
        }
        out
    }

    pub fn formatted_request_body(&self) -> String {
        pretty_body(&self.request_body)
    }

    pub fn formatted_response_body(&self) -> String {
        pretty_body(&self.response_body)
    }
}

fn pretty_body(raw: &str) -> String {
    let trimmed = raw.trim();
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && let Ok(val) = serde_json::from_str::<Value>(trimmed)
        && let Ok(pretty) = serde_json::to_string_pretty(&val)
    {
        return pretty;
    }
    raw.to_owned()
}

fn shell_quote(input: &str) -> String {
    format!("'{}'", input.replace('\'', "'\\''"))
}

fn format_iso_utc(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let millis = ms.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3600;
    let minute = (rem % 3600) / 60;
    let second = rem % 60;
    // Civil date from Unix epoch days (Howard Hinnant algorithm).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

pub fn export_har(exchanges: &[CapturedExchange]) -> String {
    let entries: Vec<Value> = exchanges
        .iter()
        .map(|ex| {
            let req_headers: Vec<Value> = ex
                .request_headers
                .iter()
                .map(|h| json!({ "name": h.name, "value": h.value }))
                .collect();
            let resp_headers: Vec<Value> = ex
                .response_headers
                .iter()
                .map(|h| json!({ "name": h.name, "value": h.value }))
                .collect();
            let content_type = ex
                .response_headers
                .iter()
                .find(|h| h.name.eq_ignore_ascii_case("content-type"))
                .map_or("application/octet-stream", |h| h.value.as_str());
            let started = format_iso_utc(ex.started_at_ms);
            json!({
                "startedDateTime": started,
                "time": ex.elapsed_ms,
                "request": {
                    "method": ex.method,
                    "url": ex.url,
                    "httpVersion": "HTTP/1.1",
                    "headers": req_headers,
                    "queryString": [],
                    "cookies": [],
                    "headersSize": -1,
                    "bodySize": ex.request_bytes,
                    "postData": if ex.request_body.is_empty() {
                        Value::Null
                    } else {
                        json!({ "mimeType": "text/plain", "text": ex.request_body })
                    },
                },
                "response": {
                    "status": ex.status.unwrap_or(0),
                    "statusText": "",
                    "httpVersion": "HTTP/1.1",
                    "headers": resp_headers,
                    "cookies": [],
                    "content": {
                        "size": ex.response_bytes,
                        "mimeType": content_type,
                        "text": ex.response_body,
                    },
                    "redirectURL": "",
                    "headersSize": -1,
                    "bodySize": ex.response_bytes,
                },
                "cache": {},
                "timings": {
                    "send": 0,
                    "wait": ex.elapsed_ms,
                    "receive": 0,
                },
                "comment": format!("client={} action={}", ex.client_ip, ex.action.label()),
            })
        })
        .collect();
    let har = json!({
        "log": {
            "version": "1.2",
            "creator": {
                "name": "Vela",
                "version": env!("CARGO_PKG_VERSION"),
            },
            "entries": entries,
        }
    });
    serde_json::to_string_pretty(&har).unwrap_or_else(|_| "{}".into())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MockRule {
    pub id: String,
    pub enabled: bool,
    pub url_pattern: String,
    pub status_code: u16,
    pub content_type: String,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RewriteKind {
    Redirect { target: String },
    SetRequestHeader { name: String, value: String },
    SetResponseHeader { name: String, value: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RewriteRule {
    pub id: String,
    pub enabled: bool,
    pub url_pattern: String,
    pub kind: RewriteKind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThrottlePreset {
    #[default]
    Off,
    Fast4G,
    Slow3G,
    LossyMobile,
    Custom,
}

impl ThrottlePreset {
    pub fn defaults(self) -> (u64, u64, u8) {
        match self {
            Self::Off => (0, 0, 0),
            Self::Fast4G => (40, 10_000, 0),
            Self::Slow3G => (250, 750, 0),
            Self::LossyMobile => (380, 1_500, 8),
            Self::Custom => (150, 2_000, 0),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThrottleConfig {
    pub preset: ThrottlePreset,
    pub latency_ms: u64,
    pub bandwidth_kbps: u64,
    pub packet_loss_pct: u8,
    /// Optional client IP filter (empty = apply to all captured clients).
    pub target_client_ip: String,
}

impl ThrottleConfig {
    pub fn is_active(&self) -> bool {
        self.preset != ThrottlePreset::Off
            && (self.latency_ms > 0 || self.bandwidth_kbps > 0 || self.packet_loss_pct > 0)
    }

    pub fn applies_to(&self, client_ip: &str) -> bool {
        if !self.is_active() {
            return false;
        }
        let filter = self.target_client_ip.trim();
        filter.is_empty() || filter == client_ip
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureConfig {
    pub enabled: bool,
    pub mitm_enabled: bool,
    pub takeover_system_proxy: bool,
    pub listen_port: u16,
    pub mitm_hosts: Vec<String>,
    pub mock_rules: Vec<MockRule>,
    pub rewrite_rules: Vec<RewriteRule>,
    pub throttle: ThrottleConfig,
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mitm_enabled: true,
            takeover_system_proxy: false,
            listen_port: 9098,
            mitm_hosts: vec!["httpbin.org".into(), "api.github.com".into()],
            mock_rules: Vec::new(),
            rewrite_rules: Vec::new(),
            throttle: ThrottleConfig::default(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CaptureSnapshot {
    pub running: bool,
    pub listen_addr: String,
    pub lan_addr: Option<String>,
    pub ca_url: Option<String>,
    pub ca_qr: Vec<Vec<bool>>,
    pub ca_fingerprint: String,
    pub config: CaptureConfig,
    pub exchanges: Vec<CapturedExchange>,
    pub total_captured: u64,
    pub last_error: Option<String>,
}

/// Wildcard glob matcher supporting `*` (case-insensitive).
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern = pattern.trim().to_ascii_lowercase();
    if pattern.is_empty() {
        return false;
    }
    let text = text.to_ascii_lowercase();
    if !pattern.contains('*') {
        return text.contains(&pattern);
    }
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut match_idx) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && p[pi] == t[ti] {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            pi += 1;
            match_idx = ti;
        } else if let Some(s) = star {
            pi = s + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

pub fn host_matches_mitm(host: &str, patterns: &[String]) -> bool {
    let host = host.trim().to_ascii_lowercase();
    patterns.iter().any(|raw| {
        let pat = raw.trim().to_ascii_lowercase();
        if pat.is_empty() {
            return false;
        }
        if pat == "*" || pat == host {
            return true;
        }
        if let Some(suffix) = pat.strip_prefix("*.") {
            return host == suffix || host.ends_with(&format!(".{suffix}"));
        }
        glob_match(&pat, &host)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_curl_and_har_and_matches_mitm_hosts() {
        assert!(host_matches_mitm(
            "api.example.com",
            &["*.example.com".into()]
        ));
        assert!(!host_matches_mitm("evil.com", &["*.example.com".into()]));
        assert!(glob_match("*/v1/users*", "https://api.test/v1/users?id=1"));

        let ex = CapturedExchange {
            id: 1,
            started_at_ms: 1_700_000_000_000,
            local_time: "12:00:00".into(),
            client_ip: "192.168.1.42".into(),
            method: "POST".into(),
            scheme: "https".into(),
            host: "api.example.com".into(),
            path: "/v1/items".into(),
            url: "https://api.example.com/v1/items".into(),
            status: Some(200),
            elapsed_ms: 84,
            request_headers: vec![CaptureHeader {
                name: "Content-Type".into(),
                value: "application/json".into(),
            }],
            response_headers: vec![CaptureHeader {
                name: "content-type".into(),
                value: "application/json".into(),
            }],
            request_body: r#"{"ok":true}"#.into(),
            response_body: r#"{"items":[1,2]}"#.into(),
            request_bytes: 11,
            response_bytes: 15,
            action: CaptureAction::Mitm,
            note: None,
        };
        let curl = ex.to_curl();
        assert!(curl.contains("curl -X POST 'https://api.example.com/v1/items'"));
        assert!(curl.contains("--data-raw '{\"ok\":true}'"));
        assert!(ex.formatted_response_body().contains('\n'));

        let har = export_har(&[ex]);
        let parsed: Value = serde_json::from_str(&har).unwrap_or_default();
        assert_eq!(parsed["log"]["version"], "1.2");
        assert_eq!(parsed["log"]["entries"][0]["response"]["status"], 200);
    }
}
