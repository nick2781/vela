use crate::{RuleHitRecord, RulePackSummary, VelaError};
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

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrpcClientRequest {
    pub endpoint: String,
    pub service: String,
    pub method: String,
    #[serde(default)]
    pub headers: Vec<CaptureHeader>,
    #[serde(default)]
    pub body_json: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

impl GrpcClientRequest {
    pub fn from_exchange(ex: &CapturedExchange) -> Self {
        let clean_path = ex
            .path
            .split('?')
            .next()
            .unwrap_or(&ex.path)
            .trim_start_matches('/');
        let (service, method) = clean_path
            .split_once('/')
            .map(|(s, m)| (s.to_owned(), m.to_owned()))
            .unwrap_or_default();
        let scheme = if ex.scheme.is_empty() {
            "https"
        } else {
            &ex.scheme
        };
        let endpoint = ex
            .url
            .split_once("://")
            .map(|(sch, rest)| {
                let authority = rest.split('/').next().unwrap_or(&ex.host);
                format!("{sch}://{authority}")
            })
            .unwrap_or_else(|| format!("{scheme}://{}", ex.host));
        let body_json = ex
            .decoded_request_body
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "{}".into());
        Self {
            endpoint,
            service,
            method,
            headers: ex
                .request_headers
                .iter()
                .filter(|h| {
                    !matches!(
                        h.name.to_ascii_lowercase().as_str(),
                        "host"
                            | "content-type"
                            | "content-length"
                            | "te"
                            | "connection"
                            | "proxy-connection"
                    )
                })
                .cloned()
                .collect(),
            body_json,
            timeout_ms: Some(15_000),
        }
    }
}

pub const CAPTURE_SESSION_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureSessionArchive {
    pub version: u32,
    #[serde(default)]
    pub exported_at_ms: i64,
    #[serde(default)]
    pub app_version: String,
    #[serde(default)]
    pub exchanges: Vec<CapturedExchange>,
}

/// Export captured exchanges to a versioned `.vela` JSON session archive preserving
/// full fidelity (`frames`, `response_trailers`, `http_version`, decoded bodies, rule hits).
pub fn export_session(exchanges: &[CapturedExchange]) -> String {
    let exported_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or_default();
    let archive = CaptureSessionArchive {
        version: CAPTURE_SESSION_VERSION,
        exported_at_ms,
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        exchanges: exchanges.to_vec(),
    };
    serde_json::to_string_pretty(&archive).unwrap_or_else(|_| "{}".into())
}

/// Import a versioned `.vela` capture session archive JSON string.
pub fn import_session(raw_json: &str) -> Result<Vec<CapturedExchange>, VelaError> {
    let archive: CaptureSessionArchive = serde_json::from_str(raw_json)
        .map_err(|e| VelaError::Configuration(format!("Invalid .vela session archive: {e}")))?;
    if archive.version == 0 || archive.version > CAPTURE_SESSION_VERSION {
        return Err(VelaError::Configuration(format!(
            "Unsupported .vela session archive version {}",
            archive.version
        )));
    }
    Ok(archive
        .exchanges
        .into_iter()
        .take(CAPTURE_CAPACITY)
        .collect())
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub response_trailers: Vec<CaptureHeader>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_version: Option<String>,
    pub request_body: String,
    pub response_body: String,
    pub request_bytes: usize,
    pub response_bytes: usize,
    pub action: CaptureAction,
    #[serde(default)]
    pub stream_kind: StreamKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<StreamFrame>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_image_base64: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub matched_rules: Vec<RuleHitRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_request_body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_response_body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol_tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decoded_request_body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decoded_response_body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decoded_request_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decoded_response_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decoded_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decoded_by_id: Option<String>,
    pub note: Option<String>,
}

impl CapturedExchange {
    pub fn is_decoded_by_external_plugin(&self) -> bool {
        self.decoded_by_id
            .as_deref()
            .is_some_and(|id| id.starts_with("ext."))
    }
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

    pub fn graphql_operation(&self) -> Option<String> {
        let trimmed = self.request_body.trim();
        let looks_graphql = self.path.to_ascii_lowercase().contains("graphql")
            || trimmed.contains("\"query\"")
            || trimmed.contains("\"operationName\"");
        if !looks_graphql || !trimmed.starts_with('{') {
            return None;
        }
        let val: Value = serde_json::from_str(trimmed).ok()?;
        if let Some(op) = val
            .get("operationName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(op.to_owned());
        }
        let query = val.get("query").and_then(Value::as_str)?;
        for kw in ["query ", "mutation ", "subscription "] {
            if let Some(rest) = query.trim_start().strip_prefix(kw) {
                let name: String = rest
                    .trim_start()
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if !name.is_empty() {
                    return Some(name);
                }
            }
        }
        Some("GraphQL".into())
    }

    pub fn response_image_mime(&self) -> Option<&str> {
        self.response_headers
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case("content-type"))
            .map(|h| h.value.split(';').next().unwrap_or("").trim())
            .filter(|mime| mime.to_ascii_lowercase().starts_with("image/"))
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

    pub fn to_fetch(&self) -> String {
        let mut headers = serde_json::Map::new();
        for header in &self.request_headers {
            let lower = header.name.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "host" | "content-length" | "proxy-connection" | "connection"
            ) {
                continue;
            }
            headers.insert(header.name.clone(), Value::String(header.value.clone()));
        }
        let mut opts = serde_json::Map::new();
        opts.insert("method".into(), Value::String(self.method.clone()));
        if !headers.is_empty() {
            opts.insert("headers".into(), Value::Object(headers));
        }
        if !self.request_body.is_empty() {
            opts.insert("body".into(), Value::String(self.request_body.clone()));
        }
        let opts_json = serde_json::to_string_pretty(&Value::Object(opts)).unwrap_or_default();
        format!(
            "const res = await fetch({}, {});\nconsole.log(res.status, await res.text());",
            serde_json::to_string(&self.url).unwrap_or_else(|_| format!("\"{}\"", self.url)),
            opts_json
        )
    }

    pub fn to_python_requests(&self) -> String {
        let mut out = String::from("import requests\n\n");
        let mut headers = serde_json::Map::new();
        for header in &self.request_headers {
            let lower = header.name.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "host" | "content-length" | "proxy-connection" | "connection"
            ) {
                continue;
            }
            headers.insert(header.name.clone(), Value::String(header.value.clone()));
        }
        out.push_str(&format!(
            "url = {}\n",
            serde_json::to_string(&self.url).unwrap_or_else(|_| format!("\"{}\"", self.url))
        ));
        let has_headers = !headers.is_empty();
        if has_headers {
            out.push_str(&format!(
                "headers = {}\n",
                serde_json::to_string_pretty(&Value::Object(headers)).unwrap_or_default()
            ));
        }
        if !self.request_body.is_empty() {
            out.push_str(&format!(
                "data = {}\n",
                serde_json::to_string(&self.request_body).unwrap_or_default()
            ));
        }
        let mut call_args = vec![
            serde_json::to_string(&self.method).unwrap_or_else(|_| "\"GET\"".into()),
            "url".into(),
        ];
        if has_headers {
            call_args.push("headers=headers".into());
        }
        if !self.request_body.is_empty() {
            call_args.push("data=data".into());
        }
        out.push_str(&format!(
            "\nresponse = requests.request({})\nprint(response.status_code, response.text)",
            call_args.join(", ")
        ));
        out
    }

    pub fn formatted_request_body(&self) -> String {
        if let Some(decoded) = self.decoded_request_body.as_deref()
            && !decoded.trim().is_empty()
        {
            return pretty_body(decoded);
        }
        pretty_body(&self.request_body)
    }

    pub fn formatted_response_body(&self) -> String {
        if let Some(decoded) = self.decoded_response_body.as_deref()
            && !decoded.trim().is_empty()
        {
            return pretty_body(decoded);
        }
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
            let http_version = ex.http_version.as_deref().unwrap_or("HTTP/1.1");
            json!({
                "startedDateTime": started,
                "time": ex.elapsed_ms,
                "request": {
                    "method": ex.method,
                    "url": ex.url,
                    "httpVersion": http_version,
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
                    "httpVersion": http_version,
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
    #[serde(default)]
    pub group: String,
    pub url_pattern: String,
    pub status_code: u16,
    pub content_type: String,
    pub body: String,
}

impl MockRule {
    pub fn group_label(&self) -> &str {
        let trimmed = self.group.trim();
        if trimmed.is_empty() {
            "Default"
        } else {
            trimmed
        }
    }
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
    #[serde(default)]
    pub group: String,
    pub url_pattern: String,
    pub kind: RewriteKind,
}

impl RewriteRule {
    pub fn group_label(&self) -> &str {
        let trimmed = self.group.trim();
        if trimmed.is_empty() {
            "Default"
        } else {
            trimmed
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BreakpointRule {
    pub id: String,
    pub enabled: bool,
    pub url_pattern: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default = "default_true")]
    pub break_request: bool,
    #[serde(default)]
    pub break_response: bool,
}

fn default_true() -> bool {
    true
}

impl BreakpointRule {
    pub fn matches(&self, method: &str, url: &str, phase: BreakpointPhase) -> bool {
        if !self.enabled {
            return false;
        }
        let phase_ok = match phase {
            BreakpointPhase::Request => self.break_request,
            BreakpointPhase::Response => self.break_response,
        };
        if !phase_ok {
            return false;
        }
        if let Some(expected_method) = self.method.as_deref()
            && !expected_method.trim().is_empty()
            && !expected_method.trim().eq_ignore_ascii_case(method)
        {
            return false;
        }
        glob_match(&self.url_pattern, url)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BreakpointPhase {
    Request,
    Response,
}

impl BreakpointPhase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Request => "REQUEST",
            Self::Response => "RESPONSE",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingBreakpoint {
    pub id: u64,
    pub phase: BreakpointPhase,
    pub client_ip: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_process: Option<String>,
    pub method: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    pub headers: Vec<CaptureHeader>,
    pub body: String,
    pub matched_rule: String,
    pub created_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "lowercase")]
pub enum BreakpointDecision {
    Continue {
        method: Option<String>,
        url: Option<String>,
        status: Option<u16>,
        headers: Vec<CaptureHeader>,
        body: String,
    },
    Abort,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureRuleBundle {
    #[serde(default = "default_bundle_version")]
    pub version: u32,
    #[serde(default)]
    pub mock_rules: Vec<MockRule>,
    #[serde(default)]
    pub rewrite_rules: Vec<RewriteRule>,
    #[serde(default)]
    pub breakpoints: Vec<BreakpointRule>,
}

fn default_bundle_version() -> u32 {
    1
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
    pub breakpoints: Vec<BreakpointRule>,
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
            breakpoints: Vec::new(),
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
    pub pending_breakpoints: Vec<PendingBreakpoint>,
    pub rule_packs: Vec<RulePackSummary>,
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

/// Parse `Cookie:` request headers into `(name, value)` pairs.
pub fn parse_request_cookies(headers: &[CaptureHeader]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for h in headers {
        if !h.name.eq_ignore_ascii_case("cookie") {
            continue;
        }
        for pair in h.value.split(';') {
            let trimmed = pair.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some((k, v)) = trimmed.split_once('=') {
                out.push((k.trim().to_owned(), v.trim().to_owned()));
            }
        }
    }
    out
}

/// Parse `Set-Cookie:` response headers into `(name, value + attrs)` pairs.
pub fn parse_response_cookies(headers: &[CaptureHeader]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for h in headers {
        if !h.name.eq_ignore_ascii_case("set-cookie") {
            continue;
        }
        let mut parts = h.value.split(';');
        let Some(first) = parts.next() else {
            continue;
        };
        if let Some((name, val)) = first.split_once('=') {
            let attrs: Vec<&str> = parts.map(str::trim).filter(|s| !s.is_empty()).collect();
            let display = if attrs.is_empty() {
                val.trim().to_owned()
            } else {
                format!("{}  ({})", val.trim(), attrs.join("; "))
            };
            out.push((name.trim().to_owned(), display));
        }
    }
    out
}

/// Parse URL-encoded or multipart form data into `(field, value)` pairs.
pub fn parse_form_fields(content_type: &str, body: &str) -> Option<Vec<(String, String)>> {
    let ct_lower = content_type.to_ascii_lowercase();
    if ct_lower.contains("application/x-www-form-urlencoded") {
        let trimmed = body.trim();
        if trimmed.is_empty() {
            return None;
        }
        let pairs: Vec<(String, String)> = trimmed
            .split('&')
            .filter(|s| !s.is_empty())
            .map(|pair| match pair.split_once('=') {
                Some((k, v)) => (percent_decode(k), percent_decode(v)),
                None => (percent_decode(pair), String::new()),
            })
            .collect();
        return if pairs.is_empty() { None } else { Some(pairs) };
    }
    if ct_lower.contains("multipart/form-data")
        && let Some(boundary) = content_type
            .split(';')
            .find_map(|p| p.trim().strip_prefix("boundary="))
            .map(|b| b.trim_matches('"'))
    {
        let delim = format!("--{boundary}");
        let mut out = Vec::new();
        for part in body.split(&delim) {
            let part = part.trim();
            if part.is_empty() || part == "--" {
                continue;
            }
            let Some((head, val)) = part
                .split_once("\r\n\r\n")
                .or_else(|| part.split_once("\n\n"))
            else {
                continue;
            };
            let name = head
                .split("name=\"")
                .nth(1)
                .and_then(|s| s.split('"').next())
                .unwrap_or("field");
            out.push((name.to_owned(), val.trim().to_owned()));
        }
        return if out.is_empty() { None } else { Some(out) };
    }
    None
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Import standard HAR 1.2 JSON (exported by Vela, Chrome DevTools, Charles, or Proxyman).
pub fn import_har(raw_json: &str) -> Result<Vec<CapturedExchange>, VelaError> {
    let root: Value = serde_json::from_str(raw_json)
        .map_err(|e| VelaError::Configuration(format!("Invalid HAR JSON: {e}")))?;
    let entries = root
        .pointer("/log/entries")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            VelaError::Configuration("HAR file is missing `log.entries` array".into())
        })?;
    let mut out = Vec::with_capacity(entries.len().min(CAPTURE_CAPACITY));
    for (idx, entry) in entries.iter().take(CAPTURE_CAPACITY).enumerate() {
        let req = &entry["request"];
        let resp = &entry["response"];
        let url = req["url"].as_str().unwrap_or("").to_owned();
        if url.is_empty() {
            continue;
        }
        let method = req["method"].as_str().unwrap_or("GET").to_owned();
        let scheme = if url.starts_with("wss://") {
            "wss"
        } else if url.starts_with("ws://") {
            "ws"
        } else if url.starts_with("https://") {
            "https"
        } else {
            "http"
        };
        let without_scheme = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
        let (host, path) = match without_scheme.find('/') {
            Some(pos) => (
                without_scheme[..pos].to_owned(),
                without_scheme[pos..].to_owned(),
            ),
            None => (without_scheme.to_owned(), "/".into()),
        };
        let parse_hdrs = |arr: Option<&Vec<Value>>| -> Vec<CaptureHeader> {
            arr.map(|list| {
                list.iter()
                    .filter_map(|item| {
                        Some(CaptureHeader {
                            name: item["name"].as_str()?.to_owned(),
                            value: item["value"].as_str().unwrap_or("").to_owned(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
        };
        let request_headers = parse_hdrs(req["headers"].as_array());
        let response_headers = parse_hdrs(resp["headers"].as_array());
        let request_body = req
            .pointer("/postData/text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let response_body = resp
            .pointer("/content/text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let encoding = resp
            .pointer("/content/encoding")
            .and_then(Value::as_str)
            .unwrap_or("");
        let mime = resp
            .pointer("/content/mimeType")
            .and_then(Value::as_str)
            .unwrap_or("");
        let response_image_base64 = if encoding.eq_ignore_ascii_case("base64")
            && mime.to_ascii_lowercase().starts_with("image/")
        {
            Some(response_body.clone())
        } else {
            None
        };
        let is_sse = mime.to_ascii_lowercase().contains("text/event-stream");
        let frames = if is_sse {
            parse_sse_frames(&response_body)
        } else {
            Vec::new()
        };
        let status = resp["status"].as_u64().filter(|s| *s > 0).map(|s| s as u16);
        let elapsed_ms = entry["time"]
            .as_f64()
            .map(|t| t.max(0.0).round() as u64)
            .unwrap_or(0);
        let started_raw = entry["startedDateTime"].as_str().unwrap_or("");
        let local_time = started_raw
            .split('T')
            .nth(1)
            .and_then(|s| s.get(..8))
            .unwrap_or("00:00:00")
            .to_owned();
        let request_bytes = req["bodySize"]
            .as_i64()
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(request_body.len());
        let response_bytes = resp
            .pointer("/content/size")
            .and_then(Value::as_i64)
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(response_body.len());
        let http_version = req["httpVersion"]
            .as_str()
            .or_else(|| resp["httpVersion"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        out.push(CapturedExchange {
            id: (idx + 1) as u64,
            started_at_ms: 0,
            local_time,
            client_ip: "HAR".into(),
            client_process: Some("HAR Import".into()),
            method,
            scheme: scheme.into(),
            host,
            path,
            url,
            status,
            elapsed_ms,
            request_headers,
            response_headers,
            http_version,
            request_body,
            response_body,
            request_bytes,
            response_bytes,
            action: if scheme == "https" {
                CaptureAction::Mitm
            } else {
                CaptureAction::Passthrough
            },
            stream_kind: if is_sse {
                StreamKind::Sse
            } else {
                StreamKind::None
            },
            frames,
            response_image_base64,
            note: Some("Imported from HAR".into()),
            ..CapturedExchange::default()
        });
    }
    Ok(out)
}

const B64_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn encode_base64(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(B64_TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64_TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(B64_TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut vals = Vec::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_whitespace() {
            continue;
        }
        if byte == b'=' {
            vals.push(0u8);
            continue;
        }
        let v = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        vals.push(v);
    }
    if !vals.len().is_multiple_of(4) {
        return None;
    }
    let padding = input
        .trim()
        .bytes()
        .rev()
        .take_while(|b| *b == b'=')
        .count();
    let mut out = Vec::with_capacity(vals.len() / 4 * 3);
    for chunk in vals.chunks(4) {
        let n = ((chunk[0] as u32) << 18)
            | ((chunk[1] as u32) << 12)
            | ((chunk[2] as u32) << 6)
            | (chunk[3] as u32);
        out.push(((n >> 16) & 0xff) as u8);
        out.push(((n >> 8) & 0xff) as u8);
        out.push((n & 0xff) as u8);
    }
    for _ in 0..padding.min(2) {
        out.pop();
    }
    Some(out)
}

fn is_sensitive_key(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("authorization")
        || lower.contains("cookie")
        || lower.contains("token")
        || lower.contains("secret")
        || lower.contains("api-key")
        || lower.contains("apikey")
        || lower.contains("api_key")
        || lower.contains("password")
        || lower.contains("passwd")
        || lower.contains("credential")
}

pub fn redact_header_value(name: &str, value: &str) -> String {
    if !is_sensitive_key(name) {
        return value.to_owned();
    }
    if let Some((scheme, rest)) = value.split_once(' ')
        && (scheme.eq_ignore_ascii_case("bearer") || scheme.eq_ignore_ascii_case("basic"))
    {
        return format!("{scheme} [REDACTED:{} chars]", rest.len());
    }
    format!("[REDACTED:{} chars]", value.len())
}

pub fn redact_url(url: &str) -> String {
    let Some((base, query)) = url.split_once('?') else {
        return url.to_owned();
    };
    let redacted_query = query
        .split('&')
        .map(|part| match part.split_once('=') {
            Some((k, v)) if is_sensitive_key(k) => {
                format!("{k}=[REDACTED:{}]", v.len())
            }
            _ => part.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("&");
    format!("{base}?{redacted_query}")
}

pub fn redact_body(body: &str) -> String {
    let trimmed = body.trim();
    if (trimmed.starts_with('{') || trimmed.starts_with('['))
        && let Ok(mut val) = serde_json::from_str::<Value>(trimmed)
    {
        redact_json_value(&mut val);
        if let Ok(pretty) = serde_json::to_string_pretty(&val) {
            return pretty;
        }
    }
    body.to_owned()
}

fn redact_json_value(val: &mut Value) {
    match val {
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if is_sensitive_key(k) && v.is_string() {
                    let len = v.as_str().map_or(0, str::len);
                    *v = Value::String(format!("[REDACTED:{len} chars]"));
                } else {
                    redact_json_value(v);
                }
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                redact_json_value(item);
            }
        }
        _ => {}
    }
}

/// Build a redacted incident bundle (Markdown + structured JSON) ready to paste to an AI or teammate.
pub fn build_incident_bundle(
    ex: &CapturedExchange,
    matched_rule: Option<&str>,
    dns_answers: &[String],
    proxy_mode: &str,
) -> (String, Value) {
    let safe_url = redact_url(&ex.url);
    let safe_req_headers: Vec<CaptureHeader> = ex
        .request_headers
        .iter()
        .map(|h| CaptureHeader {
            name: h.name.clone(),
            value: redact_header_value(&h.name, &h.value),
        })
        .collect();
    let safe_resp_headers: Vec<CaptureHeader> = ex
        .response_headers
        .iter()
        .map(|h| CaptureHeader {
            name: h.name.clone(),
            value: redact_header_value(&h.name, &h.value),
        })
        .collect();
    let safe_req_body = redact_body(&ex.request_body);
    let safe_resp_body = redact_body(&ex.response_body);

    let mut md = String::new();
    md.push_str(&format!(
        "## Vela Incident Bundle — #{} {} {}\n\n",
        ex.id, ex.method, safe_url
    ));
    md.push_str(&format!(
        "- **Status**: {}\n- **Duration**: {} ms\n- **Source**: {}\n- **Mode**: {} ({})\n",
        ex.status.map_or_else(|| "—".into(), |s| s.to_string()),
        ex.elapsed_ms,
        ex.source_label(),
        ex.action.label(),
        proxy_mode
    ));
    if let Some(op) = ex.graphql_operation() {
        md.push_str(&format!("- **GraphQL Operation**: `{op}`\n"));
    }
    if let Some(rule) = matched_rule {
        md.push_str(&format!("- **Matched Rule**: `{rule}`\n"));
    }
    if !dns_answers.is_empty() {
        md.push_str(&format!(
            "- **DNS Answers**: `{}`\n",
            dns_answers.join(", ")
        ));
    }
    md.push_str("\n### Request Headers (Redacted)\n```http\n");
    for h in &safe_req_headers {
        md.push_str(&format!("{}: {}\n", h.name, h.value));
    }
    md.push_str("```\n\n### Response Headers (Redacted)\n```http\n");
    for h in &safe_resp_headers {
        md.push_str(&format!("{}: {}\n", h.name, h.value));
    }
    md.push_str("```\n");
    if !safe_req_body.is_empty() {
        md.push_str("\n### Request Body (Redacted)\n```json\n");
        md.push_str(&safe_req_body);
        md.push_str("\n```\n");
    }
    if !safe_resp_body.is_empty() {
        md.push_str("\n### Response Body (Redacted)\n```json\n");
        md.push_str(&safe_resp_body);
        md.push_str("\n```\n");
    }

    let json_val = json!({
        "id": ex.id,
        "method": ex.method,
        "url": safe_url,
        "status": ex.status,
        "elapsed_ms": ex.elapsed_ms,
        "source": ex.source_label(),
        "graphql_operation": ex.graphql_operation(),
        "routing": {
            "mode": proxy_mode,
            "matched_rule": matched_rule,
            "dns_answers": dns_answers,
        },
        "request_headers": safe_req_headers,
        "response_headers": safe_resp_headers,
        "request_body": safe_req_body,
        "response_body": safe_resp_body,
        "markdown": md,
    });
    (md, json_val)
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
            response_image_base64: None,
            note: None,
            ..CapturedExchange::default()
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

        let har = export_har(std::slice::from_ref(&ex));
        let parsed: Value = serde_json::from_str(&har).unwrap_or_default();
        assert_eq!(parsed["log"]["version"], "1.2");
        assert_eq!(parsed["log"]["entries"][0]["response"]["status"], 200);

        let imported = import_har(&har).unwrap_or_default();
        assert_eq!(imported.len(), 1);
        assert_eq!(imported[0].url, ex.url);
        assert_eq!(imported[0].status, Some(200));

        // GraphQL operation detection
        let mut gql = ex.clone();
        gql.path = "/graphql".into();
        gql.request_body =
            r#"{"operationName":"GetOrderList","query":"query GetOrderList { orders { id } }"}"#
                .into();
        assert_eq!(gql.graphql_operation().as_deref(), Some("GetOrderList"));

        // Cookies & form parsing
        let req_cookies = parse_request_cookies(&[CaptureHeader {
            name: "Cookie".into(),
            value: "session=abc123; theme=dark".into(),
        }]);
        assert_eq!(req_cookies.len(), 2);
        assert_eq!(req_cookies[0], ("session".into(), "abc123".into()));
        let form = parse_form_fields(
            "application/x-www-form-urlencoded",
            "user=nick&role=dev%20ops",
        )
        .unwrap_or_default();
        assert_eq!(form[1], ("role".into(), "dev ops".into()));

        // Base64 round-trip
        let raw = b"Vela PNG preview bytes!";
        let b64 = encode_base64(raw);
        assert_eq!(decode_base64(&b64).as_deref(), Some(raw.as_slice()));

        // Redaction & incident bundle
        let mut secret_ex = ex;
        secret_ex.request_headers.push(CaptureHeader {
            name: "Authorization".into(),
            value: "Bearer super-secret-token-987654".into(),
        });
        let (md, bundle_json) = build_incident_bundle(
            &secret_ex,
            Some("DOMAIN-SUFFIX,example.com -> PROXY"),
            &["198.51.100.1".into()],
            "rule",
        );
        assert!(!md.contains("super-secret-token-987654"));
        assert!(md.contains("REDACTED"));
        assert_eq!(bundle_json["routing"]["mode"], "rule");
    }

    #[test]
    fn round_trips_vela_session_archive_and_builds_grpc_request() {
        let ex = CapturedExchange {
            id: 7,
            method: "POST".into(),
            scheme: "https".into(),
            host: "rpc.example.test".into(),
            path: "/user.v1.UserService/GetProfile".into(),
            url: "https://rpc.example.test:8443/user.v1.UserService/GetProfile".into(),
            status: Some(200),
            http_version: Some("HTTP/2".into()),
            protocol_tag: Some("gRPC".into()),
            request_headers: vec![
                CaptureHeader {
                    name: "content-type".into(),
                    value: "application/grpc".into(),
                },
                CaptureHeader {
                    name: "x-tenant".into(),
                    value: "acme".into(),
                },
            ],
            response_trailers: vec![
                CaptureHeader {
                    name: "grpc-status".into(),
                    value: "0".into(),
                },
                CaptureHeader {
                    name: "grpc-message".into(),
                    value: "ok".into(),
                },
            ],
            decoded_request_body: Some(r#"{"userId":"u_7"}"#.into()),
            decoded_response_body: Some(r#"{"name":"Alice"}"#.into()),
            stream_kind: StreamKind::Sse,
            frames: vec![StreamFrame {
                seq: 1,
                offset_ms: 10,
                direction: FrameDirection::Event,
                event_type: Some("delta".into()),
                opcode: "sse".into(),
                payload: "hello".into(),
                bytes: 5,
            }],
            ..CapturedExchange::default()
        };

        let grpc_req = GrpcClientRequest::from_exchange(&ex);
        assert_eq!(grpc_req.endpoint, "https://rpc.example.test:8443");
        assert_eq!(grpc_req.service, "user.v1.UserService");
        assert_eq!(grpc_req.method, "GetProfile");
        assert_eq!(grpc_req.headers.len(), 1);
        assert_eq!(grpc_req.headers[0].name, "x-tenant");
        assert!(grpc_req.body_json.contains("u_7"));

        let serialized = export_session(std::slice::from_ref(&ex));
        let restored = import_session(&serialized).unwrap_or_default();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].http_version.as_deref(), Some("HTTP/2"));
        assert_eq!(restored[0].response_trailers.len(), 2);
        assert_eq!(restored[0].frames.len(), 1);
        assert_eq!(
            restored[0].decoded_response_body.as_deref(),
            Some(r#"{"name":"Alice"}"#)
        );

        assert!(import_session(r#"{"version":999,"exchanges":[]}"#).is_err());
    }
}
