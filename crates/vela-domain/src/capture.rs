use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashSet};

pub const CAPTURE_CAPACITY: usize = 500;
pub const MAX_CAPTURED_BODY_BYTES: usize = 256 * 1024;
pub const MAX_CAPTURED_FRAMES: usize = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamKind {
    #[default]
    None,
    Sse,
    WebSocket,
}

impl StreamKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Sse => "SSE",
            Self::WebSocket => "WS",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameDirection {
    #[default]
    Inbound,
    Outbound,
    Event,
}

impl FrameDirection {
    pub fn arrow(self) -> &'static str {
        match self {
            Self::Inbound => "↓",
            Self::Outbound => "↑",
            Self::Event => "⚡",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamFrame {
    pub seq: u64,
    pub offset_ms: u64,
    pub direction: FrameDirection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_type: Option<String>,
    pub opcode: String,
    pub payload: String,
    pub bytes: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimulatorDevice {
    pub udid: String,
    pub name: String,
    pub runtime: String,
    pub state: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposeRequest {
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: Vec<CaptureHeader>,
    #[serde(default)]
    pub body: String,
}

impl ComposeRequest {
    pub fn from_exchange(ex: &CapturedExchange) -> Self {
        Self {
            method: if ex.method.eq_ignore_ascii_case("CONNECT") {
                "GET".into()
            } else {
                ex.method.clone()
            },
            url: ex.url.clone(),
            headers: ex
                .request_headers
                .iter()
                .filter(|h| {
                    !matches!(
                        h.name.to_ascii_lowercase().as_str(),
                        "host" | "content-length" | "proxy-connection" | "connection"
                    )
                })
                .cloned()
                .collect(),
            body: ex.request_body.clone(),
        }
    }
}

pub fn parse_headers_text(raw: &str) -> Vec<CaptureHeader> {
    raw.lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                return None;
            }
            let (name, value) = trimmed.split_once(':')?;
            let name = name.trim();
            if name.is_empty() {
                return None;
            }
            Some(CaptureHeader {
                name: name.to_owned(),
                value: value.trim().to_owned(),
            })
        })
        .collect()
}

pub fn format_headers_text(headers: &[CaptureHeader]) -> String {
    headers
        .iter()
        .map(|h| format!("{}: {}", h.name, h.value))
        .collect::<Vec<_>>()
        .join("\n")
}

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_process: Option<String>,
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
    #[serde(default)]
    pub stream_kind: StreamKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<StreamFrame>,
    pub note: Option<String>,
}

impl CapturedExchange {
    pub fn source_label(&self) -> String {
        if let Some(proc_name) = self.client_process.as_deref()
            && !proc_name.trim().is_empty()
        {
            return proc_name.to_owned();
        }
        if matches!(self.client_ip.as_str(), "127.0.0.1" | "::1" | "localhost") {
            "This Mac".into()
        } else {
            self.client_ip.clone()
        }
    }

    pub fn is_stream(&self) -> bool {
        self.stream_kind != StreamKind::None || !self.frames.is_empty()
    }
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

/// Parse an SSE (`text/event-stream`) payload into structured frames.
pub fn parse_sse_frames(raw: &str) -> Vec<StreamFrame> {
    let mut frames = Vec::new();
    let normalized = raw.replace("\r\n", "\n");
    for block in normalized.split("\n\n") {
        let trimmed = block.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut event_type: Option<String> = None;
        let mut data_lines = Vec::new();
        for line in trimmed.lines() {
            if line.starts_with(':') {
                continue;
            }
            if let Some(ev) = line.strip_prefix("event:") {
                let ev = ev.trim();
                if !ev.is_empty() {
                    event_type = Some(ev.to_owned());
                }
            } else if let Some(data) = line.strip_prefix("data:") {
                data_lines.push(data.strip_prefix(' ').unwrap_or(data));
            }
        }
        if data_lines.is_empty() && event_type.is_none() {
            continue;
        }
        let payload = data_lines.join("\n");
        let bytes = payload.len();
        frames.push(StreamFrame {
            seq: (frames.len() + 1) as u64,
            offset_ms: 0,
            direction: FrameDirection::Event,
            event_type: event_type.or_else(|| Some("message".into())),
            opcode: "sse".into(),
            payload,
            bytes,
        });
        if frames.len() >= MAX_CAPTURED_FRAMES {
            break;
        }
    }
    frames
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiffKind {
    Same,
    Added,
    Removed,
    Changed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffEntry {
    pub key: String,
    pub kind: DiffKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExchangeDiff {
    pub left_id: u64,
    pub right_id: u64,
    pub left_label: String,
    pub right_label: String,
    pub summary: Vec<DiffEntry>,
    pub request_headers: Vec<DiffEntry>,
    pub response_headers: Vec<DiffEntry>,
    pub request_body: Vec<DiffEntry>,
    pub response_body: Vec<DiffEntry>,
}

impl ExchangeDiff {
    pub fn total_changes(&self) -> usize {
        let count = |list: &[DiffEntry]| {
            list.iter()
                .filter(|item| item.kind != DiffKind::Same)
                .count()
        };
        count(&self.summary)
            + count(&self.request_headers)
            + count(&self.response_headers)
            + count(&self.request_body)
            + count(&self.response_body)
    }
}

pub fn diff_exchanges(left: &CapturedExchange, right: &CapturedExchange) -> ExchangeDiff {
    let mut summary = Vec::new();
    push_field_diff(&mut summary, "Method", &left.method, &right.method);
    push_field_diff(&mut summary, "URL", &left.url, &right.url);
    push_field_diff(
        &mut summary,
        "Status",
        &left
            .status
            .map_or_else(|| "—".into(), |code| code.to_string()),
        &right
            .status
            .map_or_else(|| "—".into(), |code| code.to_string()),
    );
    push_field_diff(
        &mut summary,
        "Duration",
        &format!("{} ms", left.elapsed_ms),
        &format!("{} ms", right.elapsed_ms),
    );
    push_field_diff(
        &mut summary,
        "Source",
        &left.source_label(),
        &right.source_label(),
    );

    ExchangeDiff {
        left_id: left.id,
        right_id: right.id,
        left_label: format!("#{} {} {}", left.id, left.method, left.path),
        right_label: format!("#{} {} {}", right.id, right.method, right.path),
        summary,
        request_headers: diff_headers(&left.request_headers, &right.request_headers),
        response_headers: diff_headers(&left.response_headers, &right.response_headers),
        request_body: diff_bodies(&left.request_body, &right.request_body),
        response_body: diff_bodies(&left.response_body, &right.response_body),
    }
}

fn push_field_diff(out: &mut Vec<DiffEntry>, key: &str, left: &str, right: &str) {
    let kind = if left == right {
        DiffKind::Same
    } else {
        DiffKind::Changed
    };
    out.push(DiffEntry {
        key: key.to_owned(),
        kind,
        left: Some(left.to_owned()),
        right: Some(right.to_owned()),
    });
}

fn diff_headers(left: &[CaptureHeader], right: &[CaptureHeader]) -> Vec<DiffEntry> {
    let mut left_map: BTreeMap<String, (String, String)> = BTreeMap::new();
    for h in left {
        left_map.insert(
            h.name.to_ascii_lowercase(),
            (h.name.clone(), h.value.clone()),
        );
    }
    let mut right_map: BTreeMap<String, (String, String)> = BTreeMap::new();
    for h in right {
        right_map.insert(
            h.name.to_ascii_lowercase(),
            (h.name.clone(), h.value.clone()),
        );
    }
    let keys: BTreeSet<String> = left_map.keys().chain(right_map.keys()).cloned().collect();
    let mut out = Vec::new();
    for key in keys {
        match (left_map.get(&key), right_map.get(&key)) {
            (Some((name, lv)), Some((_, rv))) => {
                if lv != rv {
                    out.push(DiffEntry {
                        key: name.clone(),
                        kind: DiffKind::Changed,
                        left: Some(lv.clone()),
                        right: Some(rv.clone()),
                    });
                }
            }
            (Some((name, lv)), None) => out.push(DiffEntry {
                key: name.clone(),
                kind: DiffKind::Removed,
                left: Some(lv.clone()),
                right: None,
            }),
            (None, Some((name, rv))) => out.push(DiffEntry {
                key: name.clone(),
                kind: DiffKind::Added,
                left: None,
                right: Some(rv.clone()),
            }),
            (None, None) => {}
        }
    }
    out
}

fn diff_bodies(left: &str, right: &str) -> Vec<DiffEntry> {
    if left.trim().is_empty() && right.trim().is_empty() {
        return Vec::new();
    }
    if let (Ok(lv), Ok(rv)) = (
        serde_json::from_str::<Value>(left.trim()),
        serde_json::from_str::<Value>(right.trim()),
    ) {
        let mut out = Vec::new();
        diff_json_values("$", &lv, &rv, &mut out);
        return out;
    }
    let left_lines: Vec<&str> = left.lines().collect();
    let right_lines: Vec<&str> = right.lines().collect();
    let max_len = left_lines.len().max(right_lines.len()).min(200);
    let mut out = Vec::new();
    for idx in 0..max_len {
        match (left_lines.get(idx), right_lines.get(idx)) {
            (Some(l), Some(r)) if l != r => out.push(DiffEntry {
                key: format!("line {}", idx + 1),
                kind: DiffKind::Changed,
                left: Some((*l).to_owned()),
                right: Some((*r).to_owned()),
            }),
            (Some(l), None) => out.push(DiffEntry {
                key: format!("line {}", idx + 1),
                kind: DiffKind::Removed,
                left: Some((*l).to_owned()),
                right: None,
            }),
            (None, Some(r)) => out.push(DiffEntry {
                key: format!("line {}", idx + 1),
                kind: DiffKind::Added,
                left: None,
                right: Some((*r).to_owned()),
            }),
            _ => {}
        }
    }
    out
}

fn diff_json_values(path: &str, left: &Value, right: &Value, out: &mut Vec<DiffEntry>) {
    if left == right || out.len() >= 200 {
        return;
    }
    match (left, right) {
        (Value::Object(lm), Value::Object(rm)) => {
            let keys: BTreeSet<&String> = lm.keys().chain(rm.keys()).collect();
            for key in keys {
                let child_path = format!("{path}.{key}");
                match (lm.get(key), rm.get(key)) {
                    (Some(lv), Some(rv)) => diff_json_values(&child_path, lv, rv, out),
                    (Some(lv), None) => out.push(DiffEntry {
                        key: child_path,
                        kind: DiffKind::Removed,
                        left: Some(compact_json_preview(lv)),
                        right: None,
                    }),
                    (None, Some(rv)) => out.push(DiffEntry {
                        key: child_path,
                        kind: DiffKind::Added,
                        left: None,
                        right: Some(compact_json_preview(rv)),
                    }),
                    (None, None) => {}
                }
            }
        }
        (Value::Array(la), Value::Array(ra)) => {
            let max_len = la.len().max(ra.len());
            for idx in 0..max_len {
                let child_path = format!("{path}[{idx}]");
                match (la.get(idx), ra.get(idx)) {
                    (Some(lv), Some(rv)) => diff_json_values(&child_path, lv, rv, out),
                    (Some(lv), None) => out.push(DiffEntry {
                        key: child_path,
                        kind: DiffKind::Removed,
                        left: Some(compact_json_preview(lv)),
                        right: None,
                    }),
                    (None, Some(rv)) => out.push(DiffEntry {
                        key: child_path,
                        kind: DiffKind::Added,
                        left: None,
                        right: Some(compact_json_preview(rv)),
                    }),
                    (None, None) => {}
                }
            }
        }
        _ => out.push(DiffEntry {
            key: path.to_owned(),
            kind: DiffKind::Changed,
            left: Some(compact_json_preview(left)),
            right: Some(compact_json_preview(right)),
        }),
    }
}

fn compact_json_preview(value: &Value) -> String {
    let raw = serde_json::to_string(value).unwrap_or_default();
    if raw.len() > 140 {
        format!("{}…", raw.chars().take(139).collect::<String>())
    } else {
        raw
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonValueKind {
    Object,
    Array,
    String,
    Number,
    Bool,
    Null,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonTreeRow {
    pub path: String,
    pub depth: usize,
    pub key: Option<String>,
    pub value_text: String,
    pub collapsible: bool,
    pub collapsed: bool,
    pub value_kind: JsonValueKind,
}

/// Flatten a JSON document into interactive collapsible tree rows.
/// Returns `None` if `raw` is not valid JSON.
pub fn flatten_json_tree(raw: &str, collapsed: &HashSet<String>) -> Option<Vec<JsonTreeRow>> {
    let trimmed = raw.trim();
    if !(trimmed.starts_with('{') || trimmed.starts_with('[')) {
        return None;
    }
    let val: Value = serde_json::from_str(trimmed).ok()?;
    let mut rows = Vec::new();
    flatten_json_node("$", 0, None, &val, collapsed, &mut rows);
    Some(rows)
}

fn flatten_json_node(
    path: &str,
    depth: usize,
    key: Option<String>,
    val: &Value,
    collapsed: &HashSet<String>,
    rows: &mut Vec<JsonTreeRow>,
) {
    if rows.len() >= 400 {
        return;
    }
    match val {
        Value::Object(map) => {
            let is_collapsed = collapsed.contains(path);
            let count = map.len();
            rows.push(JsonTreeRow {
                path: path.to_owned(),
                depth,
                key,
                value_text: if is_collapsed {
                    format!("{{ … {count} keys }}")
                } else if count == 0 {
                    "{}".into()
                } else {
                    format!("{{ {count} }}")
                },
                collapsible: count > 0,
                collapsed: is_collapsed,
                value_kind: JsonValueKind::Object,
            });
            if !is_collapsed {
                for (k, v) in map {
                    let child_path = format!("{path}.{k}");
                    flatten_json_node(&child_path, depth + 1, Some(k.clone()), v, collapsed, rows);
                }
            }
        }
        Value::Array(items) => {
            let is_collapsed = collapsed.contains(path);
            let count = items.len();
            rows.push(JsonTreeRow {
                path: path.to_owned(),
                depth,
                key,
                value_text: if is_collapsed {
                    format!("[ … {count} items ]")
                } else if count == 0 {
                    "[]".into()
                } else {
                    format!("[ {count} ]")
                },
                collapsible: count > 0,
                collapsed: is_collapsed,
                value_kind: JsonValueKind::Array,
            });
            if !is_collapsed {
                for (idx, item) in items.iter().enumerate() {
                    let child_path = format!("{path}[{idx}]");
                    flatten_json_node(
                        &child_path,
                        depth + 1,
                        Some(format!("[{idx}]")),
                        item,
                        collapsed,
                        rows,
                    );
                }
            }
        }
        Value::String(s) => rows.push(JsonTreeRow {
            path: path.to_owned(),
            depth,
            key,
            value_text: format!("{s:?}"),
            collapsible: false,
            collapsed: false,
            value_kind: JsonValueKind::String,
        }),
        Value::Number(n) => rows.push(JsonTreeRow {
            path: path.to_owned(),
            depth,
            key,
            value_text: n.to_string(),
            collapsible: false,
            collapsed: false,
            value_kind: JsonValueKind::Number,
        }),
        Value::Bool(b) => rows.push(JsonTreeRow {
            path: path.to_owned(),
            depth,
            key,
            value_text: b.to_string(),
            collapsible: false,
            collapsed: false,
            value_kind: JsonValueKind::Bool,
        }),
        Value::Null => rows.push(JsonTreeRow {
            path: path.to_owned(),
            depth,
            key,
            value_text: "null".into(),
            collapsible: false,
            collapsed: false,
            value_kind: JsonValueKind::Null,
        }),
    }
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
            client_process: Some("Cursor".into()),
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
            stream_kind: StreamKind::None,
            frames: Vec::new(),
            note: None,
        };
        let curl = ex.to_curl();
        assert!(curl.contains("curl -X POST 'https://api.example.com/v1/items'"));
        assert!(curl.contains("--data-raw '{\"ok\":true}'"));
        assert!(ex.formatted_response_body().contains('\n'));
        assert_eq!(ex.source_label(), "Cursor");

        let mut ex2 = ex.clone();
        ex2.id = 2;
        ex2.status = Some(500);
        ex2.response_body = r#"{"items":[1,3],"error":"timeout"}"#.into();
        let diff = diff_exchanges(&ex, &ex2);
        assert!(diff.total_changes() >= 3);
        assert!(
            diff.response_body
                .iter()
                .any(|d| d.key == "$.items[1]" && d.kind == DiffKind::Changed)
        );
        assert!(
            diff.response_body
                .iter()
                .any(|d| d.key == "$.error" && d.kind == DiffKind::Added)
        );

        let sse = parse_sse_frames("event: delta\ndata: {\"text\":\"hi\"}\n\ndata: [DONE]\n\n");
        assert_eq!(sse.len(), 2);
        assert_eq!(sse[0].event_type.as_deref(), Some("delta"));
        assert_eq!(sse[1].payload, "[DONE]");

        let mut collapsed = HashSet::new();
        let expanded_rows = flatten_json_tree(&ex.response_body, &collapsed).unwrap_or_default();
        assert_eq!(expanded_rows.len(), 4);
        collapsed.insert("$.items".into());
        let folded_rows = flatten_json_tree(&ex.response_body, &collapsed).unwrap_or_default();
        assert_eq!(folded_rows.len(), 2);

        let har = export_har(&[ex]);
        let parsed: Value = serde_json::from_str(&har).unwrap_or_default();
        assert_eq!(parsed["log"]["version"], "1.2");
        assert_eq!(parsed["log"]["entries"][0]["response"]["status"], 200);
    }
}
