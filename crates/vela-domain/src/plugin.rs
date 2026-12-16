use crate::TrafficMatcher;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Built-in capability & core plugin identifiers.
pub const PLUGIN_ROUTING: &str = "vela.routing";
pub const PLUGIN_CAPTURE: &str = "vela.capture";
pub const PLUGIN_DIAGNOSTICS: &str = "vela.diagnostics";
pub const PLUGIN_YAML_RULES: &str = "vela.rules.yaml";
pub const PLUGIN_PROTOBUF: &str = "vela.decoder.protobuf";
pub const PLUGIN_SSE: &str = "vela.decoder.sse";
pub const PLUGIN_JWT: &str = "vela.decoder.jwt";
pub const PLUGIN_GRAPHQL: &str = "vela.decoder.graphql";
pub const PLUGIN_TOOLBOX: &str = "vela.tools.codec";

/// All 9 built-in always-active Rust plugin identifiers.
pub const BUILTIN_PLUGINS: [&str; 9] = [
    PLUGIN_CAPTURE,
    PLUGIN_ROUTING,
    PLUGIN_DIAGNOSTICS,
    PLUGIN_YAML_RULES,
    PLUGIN_PROTOBUF,
    PLUGIN_SSE,
    PLUGIN_JWT,
    PLUGIN_GRAPHQL,
    PLUGIN_TOOLBOX,
];

/// Returns `true` when `id` is one of the 9 built-in always-on plugins.
pub fn is_builtin_plugin(id: &str) -> bool {
    BUILTIN_PLUGINS.contains(&id)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginKind {
    Routing,
    Capture,
    Diagnostics,
    RuleEngine,
    ProtocolDecoder,
    Toolbox,
    #[default]
    External,
}

impl PluginKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Routing => "Routing",
            Self::Capture => "Capture",
            Self::Diagnostics => "Diagnostics",
            Self::RuleEngine => "Rule Engine",
            Self::ProtocolDecoder => "Protocol Decoder",
            Self::Toolbox => "Toolbox",
            Self::External => "External",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginOrigin {
    #[default]
    BuiltIn,
    External,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginCapability {
    RoutingEngine,
    TrafficCapture,
    Diagnostics,
    TrafficPipeline,
    ProtocolDecoder,
    Toolbox,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PluginHealth {
    #[default]
    Active,
    Disabled,
    Error {
        message: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub kind: PluginKind,
    pub origin: PluginOrigin,
    #[serde(default)]
    pub official: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ui_surfaces: Vec<String>,
    #[serde(default)]
    pub capabilities: Vec<PluginCapability>,
    pub enabled: bool,
    pub toggleable: bool,
    pub health: PluginHealth,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_path: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hooks: Vec<String>,
    #[serde(default)]
    pub invocations: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_stderr: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginPreferences {
    pub disabled_plugins: BTreeSet<String>,
}

impl PluginPreferences {
    pub fn is_enabled(&self, id: &str) -> bool {
        if is_builtin_plugin(id) {
            return true;
        }
        !self.disabled_plugins.contains(id)
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) {
        if is_builtin_plugin(id) && !enabled {
            return;
        }
        if enabled {
            self.disabled_plugins.remove(id);
        } else {
            self.disabled_plugins.insert(id.to_owned());
        }
    }
}

/// Metadata & sample JSON skeleton for a compiled `.proto` gRPC service method.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtoMethodInfo {
    pub service: String,
    pub method: String,
    pub full_path: String,
    pub input_type: String,
    pub output_type: String,
    pub sample_request_json: String,
}

/// Maps HTTP+Protobuf endpoints to request/response Protobuf message full names.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProtobufEndpointMapping {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(rename = "match")]
    pub matcher: TrafficMatcher,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_type: Option<String>,
}

/// Declarative Protobuf / RPC schema configuration (`~/.vela/protobuf.yaml`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProtobufConfig {
    /// Directories searched for `.proto` source files and imports.
    pub include_dirs: Vec<String>,
    /// Optional explicit `.proto` entry files (relative to `include_dirs` or absolute).
    /// When empty, all `*.proto` files discovered inside `include_dirs` are compiled.
    pub files: Vec<String>,
    /// Explicit endpoint-to-message mappings for HTTP+Protobuf APIs.
    /// Standard gRPC paths (`/<pkg>.<Service>/<Method>`) are auto-resolved from compiled schemas.
    pub mappings: Vec<ProtobufEndpointMapping>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginRegistrySnapshot {
    pub plugins: Vec<PluginInfo>,
    pub plugins_dir: String,
    pub rules_dir: String,
    pub protobuf_config_path: String,
    pub protobuf_config: ProtobufConfig,
    pub protobuf_loaded_files: usize,
    pub protobuf_message_types: usize,
    #[serde(default)]
    pub protobuf_services: Vec<String>,
    #[serde(default)]
    pub protobuf_messages: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protobuf_error: Option<String>,
}

impl PluginRegistrySnapshot {
    pub fn is_enabled(&self, id: &str) -> bool {
        if is_builtin_plugin(id) {
            return true;
        }
        self.plugins
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.enabled)
            .unwrap_or(true)
    }
}
