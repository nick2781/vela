use std::collections::BTreeMap;
use std::path::Path;
use vela_domain::{CaptureHeader, PluginHealth, PluginInfo, RuleHitRecord, VelaError};

/// Layer 1 built-in or external capability plugin contract.
pub trait CapabilityPlugin: Send + Sync {
    fn info(&self) -> PluginInfo;
    fn is_enabled(&self) -> bool;
    fn set_enabled(&mut self, enabled: bool);
    fn health(&self) -> PluginHealth;
}

/// Direction of an HTTP/RPC payload being decoded or encoded by a protocol plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PayloadDirection {
    Request,
    Response,
}

/// Metadata passed to a `ProtocolDecoderPlugin` to detect and decode payloads.
#[derive(Clone, Debug, Default)]
pub struct PayloadMeta {
    pub direction: Option<PayloadDirection>,
    pub method: String,
    pub url: String,
    pub host: String,
    pub path: String,
    pub content_type: String,
    pub headers: Vec<CaptureHeader>,
}

impl PayloadMeta {
    pub fn from_request(
        method: &str,
        url: &str,
        host: &str,
        path: &str,
        headers: &[CaptureHeader],
    ) -> Self {
        Self {
            direction: Some(PayloadDirection::Request),
            method: method.to_owned(),
            url: url.to_owned(),
            host: host.to_owned(),
            path: path.to_owned(),
            content_type: find_content_type(headers),
            headers: headers.to_vec(),
        }
    }

    pub fn from_response(
        method: &str,
        url: &str,
        host: &str,
        path: &str,
        headers: &[CaptureHeader],
    ) -> Self {
        Self {
            direction: Some(PayloadDirection::Response),
            method: method.to_owned(),
            url: url.to_owned(),
            host: host.to_owned(),
            path: path.to_owned(),
            content_type: find_content_type(headers),
            headers: headers.to_vec(),
        }
    }
}

pub fn find_content_type(headers: &[CaptureHeader]) -> String {
    headers
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case("content-type"))
        .map(|h| h.value.clone())
        .unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DecodeConfidence {
    None,
    Low,
    Medium,
    High,
}

/// Decoded representation of a binary/structured protocol payload.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DecodedPayload {
    /// Short display badge (`"gRPC"`, `"Protobuf"`, `"SSE"`, `"JWT"`, `"GraphQL"`, or custom plugin name).
    pub protocol: String,
    /// Full message type name if schema-resolved (e.g., `"user.v1.GetProfileResponse"`).
    pub message_type: Option<String>,
    /// Whether this payload used a gRPC 5-byte length-prefixed frame.
    pub grpc_framed: bool,
    /// Whether the gRPC frame was gzip-compressed.
    pub grpc_compressed: bool,
    /// Structured JSON representation of the decoded payload.
    pub json: serde_json::Value,
    /// Pretty-printed JSON representation for UI/CLI inspection.
    pub pretty_text: String,
    /// Whether decoding used an explicit `.proto` schema (vs schema-less wire fallback).
    pub schema_resolved: bool,
    /// Identifier of the plugin that produced this decode (e.g. `"vela.decoder.protobuf"` or `"ext.my-plugin"`).
    pub plugin_id: Option<String>,
    /// Human-readable name of the plugin that produced this decode.
    pub plugin_name: Option<String>,
}

/// Layer 2 protocol decoder plugin contract (built-in Protobuf/RPC or external JSON-RPC plugin).
pub trait ProtocolDecoderPlugin: Send + Sync {
    fn id(&self) -> &str;
    fn name(&self) -> &str;
    fn detect(&self, meta: &PayloadMeta, raw: &[u8]) -> DecodeConfidence;
    fn decode(&self, meta: &PayloadMeta, raw: &[u8]) -> Result<DecodedPayload, VelaError>;
    fn encode(&self, meta: &PayloadMeta, decoded: &DecodedPayload) -> Result<Vec<u8>, VelaError>;
}

/// Mutable request context passed through Layer 2 `TrafficPipelineHook`s.
#[derive(Clone, Debug, Default)]
pub struct RequestContext {
    pub method: String,
    pub url: String,
    pub original_url: Option<String>,
    pub host: String,
    pub path: String,
    pub client_ip: String,
    pub client_process: Option<String>,
    pub headers: Vec<CaptureHeader>,
    pub body: Vec<u8>,
    pub hits: Vec<RuleHitRecord>,
    pub mutated: bool,
}

impl RequestContext {
    pub fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn header_map(&self) -> BTreeMap<String, String> {
        let mut map = BTreeMap::new();
        for h in &self.headers {
            map.insert(h.name.to_ascii_lowercase(), h.value.clone());
        }
        map
    }

    pub fn set_header(&mut self, name: &str, value: &str) {
        if let Some(existing) = self
            .headers
            .iter_mut()
            .find(|h| h.name.eq_ignore_ascii_case(name))
        {
            existing.value = value.to_owned();
        } else {
            self.headers.push(CaptureHeader {
                name: name.to_owned(),
                value: value.to_owned(),
            });
        }
    }

    pub fn remove_header(&mut self, name: &str) -> bool {
        let before = self.headers.len();
        self.headers.retain(|h| !h.name.eq_ignore_ascii_case(name));
        self.headers.len() != before
    }
}

/// Mutable response context passed through Layer 2 `TrafficPipelineHook`s.
#[derive(Clone, Debug, Default)]
pub struct ResponseContext {
    pub status: u16,
    pub delay_ms: u64,
    pub headers: Vec<CaptureHeader>,
    pub body: Vec<u8>,
    pub hits: Vec<RuleHitRecord>,
    pub mutated: bool,
}

impl ResponseContext {
    pub fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn set_header(&mut self, name: &str, value: &str) {
        if let Some(existing) = self
            .headers
            .iter_mut()
            .find(|h| h.name.eq_ignore_ascii_case(name))
        {
            existing.value = value.to_owned();
        } else {
            self.headers.push(CaptureHeader {
                name: name.to_owned(),
                value: value.to_owned(),
            });
        }
    }

    pub fn remove_header(&mut self, name: &str) -> bool {
        let before = self.headers.len();
        self.headers.retain(|h| !h.name.eq_ignore_ascii_case(name));
        self.headers.len() != before
    }
}

/// Short-circuit local mock response returned by a pipeline hook.
#[derive(Clone, Debug)]
pub struct MockResponse {
    pub status: u16,
    pub delay_ms: u64,
    pub headers: Vec<CaptureHeader>,
    pub body: Vec<u8>,
    pub hit: RuleHitRecord,
}

/// Layer 2 pipeline interception contract (YAML Rule Packs or external rewriters).
pub trait TrafficPipelineHook: Send + Sync {
    fn id(&self) -> &str;
    fn priority(&self) -> i32 {
        100
    }
    fn on_request(
        &self,
        req: &mut RequestContext,
        decoders: &[&dyn ProtocolDecoderPlugin],
    ) -> Result<(), VelaError>;
    fn on_mock(&self, req: &RequestContext) -> Result<Option<MockResponse>, VelaError>;
    fn on_response(
        &self,
        req: &RequestContext,
        res: &mut ResponseContext,
        decoders: &[&dyn ProtocolDecoderPlugin],
    ) -> Result<(), VelaError>;
}

/// Helper to resolve relative fixture paths safely against a base directory.
pub fn resolve_relative_path(base_dir: Option<&Path>, raw: &str) -> std::path::PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return std::path::PathBuf::from(home).join(rest);
    }
    let path = std::path::PathBuf::from(trimmed);
    if path.is_absolute() {
        return path;
    }
    if let Some(base) = base_dir {
        base.join(path)
    } else {
        path
    }
}
