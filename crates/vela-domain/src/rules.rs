use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Unified traffic matcher shared by Capture Filter Bar, YAML Rule Packs, and Protobuf Mappings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrafficMatcher {
    /// Glob (`*api*`) or regex (`/regex/` or `regex:pattern`) matched against full URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Glob or `/regex/` matched against host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// Glob or `/regex/` matched against path + query.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Single method (`"POST"`) or list (`["POST", "PUT"]`).
    #[serde(default, skip_serializing_if = "MethodFilter::is_empty")]
    pub method: MethodFilter,
    /// Status filter: exact (`"500"`), class (`"5xx"`), range (`"400-499"`), or comma list (`"401,403"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// Client app/process name glob or `/regex/`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<String>,
    /// Client IP glob or exact string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_ip: Option<String>,
    /// Header matchers (`header-name` -> glob or `/regex/`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// Query parameter matchers (`param` -> glob or `/regex/`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub query: BTreeMap<String, String>,
    /// Regex or substring matched against request/response body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_regex: Option<String>,
    /// Lightweight JSON path assertion (`$.data.flag=true` or `$.error` existence check).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_path: Option<String>,
}

impl TrafficMatcher {
    pub fn is_empty(&self) -> bool {
        self.url.as_deref().unwrap_or("").trim().is_empty()
            && self.host.as_deref().unwrap_or("").trim().is_empty()
            && self.path.as_deref().unwrap_or("").trim().is_empty()
            && self.method.is_empty()
            && self.status.as_deref().unwrap_or("").trim().is_empty()
            && self.process.as_deref().unwrap_or("").trim().is_empty()
            && self.client_ip.as_deref().unwrap_or("").trim().is_empty()
            && self.headers.is_empty()
            && self.query.is_empty()
            && self.body_regex.as_deref().unwrap_or("").trim().is_empty()
            && self.json_path.as_deref().unwrap_or("").trim().is_empty()
    }
}

/// Accepts either `"POST"` or `["POST", "PUT"]` in YAML/JSON.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MethodFilter {
    #[default]
    Any,
    Single(String),
    Many(Vec<String>),
}

impl MethodFilter {
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Any => true,
            Self::Single(s) => s.trim().is_empty(),
            Self::Many(list) => list.iter().all(|s| s.trim().is_empty()),
        }
    }

    pub fn matches(&self, method: &str) -> bool {
        match self {
            Self::Any => true,
            Self::Single(expected) => {
                let expected = expected.trim();
                expected.is_empty() || expected.eq_ignore_ascii_case(method)
            }
            Self::Many(list) => {
                if list.is_empty() {
                    return true;
                }
                list.iter()
                    .any(|expected| expected.trim().eq_ignore_ascii_case(method))
            }
        }
    }

    pub fn as_list(&self) -> Vec<String> {
        match self {
            Self::Any => Vec::new(),
            Self::Single(s) if !s.trim().is_empty() => vec![s.trim().to_ascii_uppercase()],
            Self::Single(_) => Vec::new(),
            Self::Many(list) => list
                .iter()
                .map(|s| s.trim().to_ascii_uppercase())
                .filter(|s| !s.is_empty())
                .collect(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegexReplaceAction {
    pub regex: String,
    pub replace: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RequestMutation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url_rewrite: Option<RegexReplaceAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub set_headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub del_headers: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub set_query: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub del_query: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_replace: Option<RegexReplaceAction>,
    /// RFC 7396 JSON Merge Patch applied to JSON bodies or decoded Protobuf payloads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_patch: Option<serde_json::Value>,
    /// Replace full request body text directly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_body: Option<String>,
}

impl RequestMutation {
    pub fn is_empty(&self) -> bool {
        self.url_rewrite.is_none()
            && self.method.is_none()
            && self.set_headers.is_empty()
            && self.del_headers.is_empty()
            && self.set_query.is_empty()
            && self.del_query.is_empty()
            && self.body_replace.is_none()
            && self.json_patch.is_none()
            && self.set_body.is_none()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ResponseMutation {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_status: Option<u16>,
    /// Optional artificial response latency in milliseconds.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub delay_ms: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub set_headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub del_headers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_replace: Option<RegexReplaceAction>,
    /// RFC 7396 JSON Merge Patch applied to JSON bodies or decoded Protobuf payloads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub json_patch: Option<serde_json::Value>,
    /// Replace full response body text directly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_body: Option<String>,
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}

impl ResponseMutation {
    pub fn is_empty(&self) -> bool {
        self.set_status.is_none()
            && self.delay_ms == 0
            && self.set_headers.is_empty()
            && self.del_headers.is_empty()
            && self.body_replace.is_none()
            && self.json_patch.is_none()
            && self.set_body.is_none()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MapLocalAction {
    /// Path to a local file (absolute, `~/...`, or relative to the rule pack directory).
    #[serde(alias = "file")]
    pub path: String,
    /// HTTP status code returned to the client (defaults to 200).
    pub status: u16,
    /// Optional Content-Type override; auto-detected safely from file extension when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    /// Optional artificial latency in milliseconds before sending the local file response.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub delay_ms: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
}

impl Default for MapLocalAction {
    fn default() -> Self {
        Self {
            path: String::new(),
            status: 200,
            content_type: None,
            delay_ms: 0,
            headers: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MockAction {
    pub status: u16,
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub delay_ms: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Optional path to a local fixture file (resolved relative to pack directory or absolute).
    #[serde(alias = "file", default, skip_serializing_if = "Option::is_none")]
    pub body_file: Option<String>,
}

impl Default for MockAction {
    fn default() -> Self {
        Self {
            status: 200,
            delay_ms: 0,
            headers: BTreeMap::new(),
            content_type: None,
            body: None,
            body_file: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrafficRule {
    pub id: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(rename = "match")]
    pub matcher: TrafficMatcher,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<RequestMutation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mock: Option<MockAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map_local: Option<MapLocalAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<ResponseMutation>,
}

impl Default for TrafficRule {
    fn default() -> Self {
        Self {
            id: String::new(),
            enabled: true,
            description: None,
            matcher: TrafficMatcher::default(),
            request: None,
            mock: None,
            map_local: None,
            response: None,
        }
    }
}

/// Declarative YAML Rule Pack (`~/.vela/rules.d/*.yaml` or ephemeral Agent pack).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RulePack {
    pub version: u32,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub enabled: bool,
    pub priority: i32,
    #[serde(default)]
    pub rules: Vec<TrafficRule>,
}

impl Default for RulePack {
    fn default() -> Self {
        Self {
            version: 1,
            name: String::new(),
            description: None,
            enabled: true,
            priority: 100,
            rules: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RulePackSource {
    #[default]
    File,
    AgentEphemeral,
    UiBuiltin,
}

impl RulePackSource {
    pub const fn label(self) -> &'static str {
        match self {
            Self::File => "YAML File",
            Self::AgentEphemeral => "Agent TTL",
            Self::UiBuiltin => "UI",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleHitStage {
    #[default]
    Request,
    Mock,
    Response,
}

impl RuleHitStage {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Request => "REQ",
            Self::Mock => "MOCK",
            Self::Response => "RES",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleHitRecord {
    pub pack: String,
    pub rule_id: String,
    pub stage: RuleHitStage,
    pub summary: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulePackSummary {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub enabled: bool,
    pub priority: i32,
    pub source: RulePackSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<i64>,
    pub rule_count: usize,
    pub hit_count: u64,
    pub raw_yaml: String,
    pub rules: Vec<TrafficRule>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleTestInput {
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub status: Option<u16>,
    #[serde(default)]
    pub process: Option<String>,
    #[serde(default)]
    pub client_ip: Option<String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub request_body: String,
    #[serde(default)]
    pub response_body: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleTestResult {
    pub valid: bool,
    pub matched_hits: Vec<RuleHitRecord>,
    pub final_method: String,
    pub final_url: String,
    pub mocked: bool,
    pub mock_status: Option<u16>,
    pub final_status: Option<u16>,
    pub final_request_body: String,
    pub final_response_body: String,
    pub final_headers: BTreeMap<String, String>,
    pub errors: Vec<String>,
}
