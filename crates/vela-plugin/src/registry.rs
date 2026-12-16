use crate::external::ExternalPluginHost;
use crate::protobuf::ProtobufDecoderPlugin;
use crate::rules::YamlRulePackEngine;
use crate::traits::{
    DecodeConfidence, DecodedPayload, MockResponse, PayloadDirection, PayloadMeta,
    ProtocolDecoderPlugin, RequestContext, ResponseContext, TrafficPipelineHook,
};
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use vela_domain::{
    PLUGIN_CAPTURE, PLUGIN_DIAGNOSTICS, PLUGIN_GRAPHQL, PLUGIN_JWT, PLUGIN_PROTOBUF,
    PLUGIN_ROUTING, PLUGIN_SSE, PLUGIN_TOOLBOX, PLUGIN_YAML_RULES, PluginCapability, PluginHealth,
    PluginInfo, PluginKind, PluginOrigin, PluginPreferences, PluginRegistrySnapshot,
    ProtoMethodInfo, ProtobufConfig, ProtobufEndpointMapping, RulePackSummary, RuleTestInput,
    RuleTestResult, VelaError,
    decoders::{
        extract_jwts_from_text, parse_graphql_payload, parse_sse_stream, summarize_sse_events,
    },
    is_builtin_plugin,
};

/// Central host registry coordinating Layer 1 capability modules and Layer 2 pipeline/protocol plugins.
pub struct PluginRegistry {
    data_dir: PathBuf,
    prefs: RwLock<PluginPreferences>,
    pub rules: YamlRulePackEngine,
    pub protobuf: ProtobufDecoderPlugin,
    pub external: ExternalPluginHost,
}

impl PluginRegistry {
    pub fn new(data_dir: PathBuf) -> Self {
        let rules_dir = data_dir.join("rules.d");
        let plugins_dir = data_dir.join("plugins");
        let registry = Self {
            data_dir,
            prefs: RwLock::new(PluginPreferences::default()),
            rules: YamlRulePackEngine::new(rules_dir),
            protobuf: ProtobufDecoderPlugin::new(),
            external: ExternalPluginHost::new(plugins_dir),
        };
        registry.reload_all();
        registry
    }

    pub fn prefs_path(&self) -> PathBuf {
        self.data_dir.join("plugins.json")
    }

    pub fn protobuf_config_path(&self) -> PathBuf {
        self.data_dir.join("protobuf.yaml")
    }

    pub fn reload_all(&self) {
        if let Ok(raw) = std::fs::read_to_string(self.prefs_path())
            && let Ok(loaded) = serde_json::from_str::<PluginPreferences>(&raw)
            && let Ok(mut guard) = self.prefs.write()
        {
            *guard = loaded;
        }
        let _ = self.rules.reload_from_disk();
        self.external.reload();
        if let Ok(raw) = std::fs::read_to_string(self.protobuf_config_path())
            && let Ok(cfg) = serde_saphyr::from_str::<ProtobufConfig>(&raw)
        {
            let _ = self.protobuf.load_config(cfg, Some(&self.data_dir));
        }
    }

    pub fn is_enabled(&self, id: &str) -> bool {
        if is_builtin_plugin(id) {
            return true;
        }
        self.prefs.read().map(|p| p.is_enabled(id)).unwrap_or(true)
    }

    pub fn set_enabled(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<PluginRegistrySnapshot, VelaError> {
        if is_builtin_plugin(id) && !enabled {
            return Err(VelaError::Configuration(
                "Built-in plugins are always active and cannot be disabled".into(),
            ));
        }
        if let Ok(mut guard) = self.prefs.write() {
            guard.set_enabled(id, enabled);
            if let Some(parent) = self.prefs_path().parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Ok(json) = serde_json::to_string_pretty(&*guard) {
                let _ = std::fs::write(self.prefs_path(), json);
            }
        }
        Ok(self.snapshot())
    }

    pub fn save_protobuf_config(
        &self,
        config: ProtobufConfig,
    ) -> Result<PluginRegistrySnapshot, VelaError> {
        let yaml = serde_saphyr::to_string(&config).map_err(|e| {
            VelaError::Configuration(format!("Failed to serialize protobuf.yaml: {e}"))
        })?;
        if let Some(parent) = self.protobuf_config_path().parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(self.protobuf_config_path(), yaml)
            .map_err(|e| VelaError::Io(e.to_string()))?;
        let _ = self.protobuf.load_config(config, Some(&self.data_dir));
        Ok(self.snapshot())
    }

    pub fn save_protobuf_yaml(&self, raw_yaml: &str) -> Result<PluginRegistrySnapshot, VelaError> {
        let cfg: ProtobufConfig = serde_saphyr::from_str(raw_yaml)
            .map_err(|e| VelaError::Configuration(format!("Invalid protobuf.yaml: {e}")))?;
        if let Some(parent) = self.protobuf_config_path().parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(self.protobuf_config_path(), raw_yaml)
            .map_err(|e| VelaError::Io(e.to_string()))?;
        self.protobuf.load_config(cfg, Some(&self.data_dir))?;
        Ok(self.snapshot())
    }

    pub fn snapshot(&self) -> PluginRegistrySnapshot {
        let prefs = self.prefs.read().map(|p| p.clone()).unwrap_or_default();
        let (pb_cfg, pb_files, pb_msgs, pb_err) = self.protobuf.stats();
        let (pb_services, pb_message_names) = self.protobuf.schema_inventory();
        let version = env!("CARGO_PKG_VERSION").to_owned();

        let mut plugins = vec![
            PluginInfo {
                id: PLUGIN_CAPTURE.into(),
                name: "Traffic Capture & MITM".into(),
                version: version.clone(),
                description: "Desktop, mobile & iOS Simulator HTTPS/SSE/WebSocket capture proxy with breakpoints and throttling.".into(),
                kind: PluginKind::Capture,
                origin: PluginOrigin::BuiltIn,
                official: true,
                ui_surfaces: vec!["Sidebar · Capture".into()],
                capabilities: vec![PluginCapability::TrafficCapture],
                enabled: true,
                toggleable: false,
                health: PluginHealth::Active,
                source_path: None,
                hooks: vec!["mitm_proxy".into(), "breakpoints".into(), "throttle".into()],
                ..PluginInfo::default()
            },
            PluginInfo {
                id: PLUGIN_ROUTING.into(),
                name: "Policy Routing Engine".into(),
                version: version.clone(),
                description: "Rule-based outbound routing, proxy groups, TUN mode, DNS & YAML profiles.".into(),
                kind: PluginKind::Routing,
                origin: PluginOrigin::BuiltIn,
                official: true,
                ui_surfaces: vec!["Sidebar · Policies & Rules".into()],
                capabilities: vec![PluginCapability::RoutingEngine],
                enabled: true,
                toggleable: false,
                health: PluginHealth::Active,
                source_path: None,
                hooks: vec!["system_proxy".into(), "tun".into(), "policy_rules".into()],
                ..PluginInfo::default()
            },
            PluginInfo {
                id: PLUGIN_DIAGNOSTICS.into(),
                name: "Network Diagnostics".into(),
                version: version.clone(),
                description: "Exit IP / ASN egress audit, DNS stream & resolver queries, and endpoint reachability probes.".into(),
                kind: PluginKind::Diagnostics,
                origin: PluginOrigin::BuiltIn,
                official: true,
                ui_surfaces: vec!["Sidebar · Probe".into()],
                capabilities: vec![PluginCapability::Diagnostics],
                enabled: true,
                toggleable: false,
                health: PluginHealth::Active,
                source_path: None,
                hooks: vec!["egress_audit".into(), "dns_probe".into()],
                ..PluginInfo::default()
            },
            PluginInfo {
                id: PLUGIN_YAML_RULES.into(),
                name: "Declarative YAML Rule Packs".into(),
                version: version.clone(),
                description: "Regex & structured traffic matcher with automated Request/Response Rewrite, JSON Patch, Mock & Agent TTL packs.".into(),
                kind: PluginKind::RuleEngine,
                origin: PluginOrigin::BuiltIn,
                official: true,
                ui_surfaces: vec!["Sidebar · Rewrite".into()],
                capabilities: vec![PluginCapability::TrafficPipeline],
                enabled: true,
                toggleable: false,
                health: PluginHealth::Active,
                source_path: Some(self.rules.rules_dir().to_string_lossy().into_owned()),
                hooks: vec!["on_request".into(), "on_mock".into(), "on_response".into()],
                ..PluginInfo::default()
            },
            PluginInfo {
                id: PLUGIN_PROTOBUF.into(),
                name: "Protobuf / RPC Decoder".into(),
                version: version.clone(),
                description: "Compiles .proto source directories in pure Rust to decode gRPC & HTTP+Protobuf payloads and enable binary JSON-patch rewriting.".into(),
                kind: PluginKind::ProtocolDecoder,
                origin: PluginOrigin::BuiltIn,
                official: true,
                ui_surfaces: vec!["Capture · Protobuf & gRPC".into()],
                capabilities: vec![PluginCapability::ProtocolDecoder],
                enabled: true,
                toggleable: false,
                health: if let Some(msg) = pb_err.clone() {
                    PluginHealth::Error { message: msg }
                } else {
                    PluginHealth::Active
                },
                source_path: Some(self.protobuf_config_path().to_string_lossy().into_owned()),
                hooks: vec!["decode_payload".into(), "encode_payload".into()],
                ..PluginInfo::default()
            },
            PluginInfo {
                id: PLUGIN_SSE.into(),
                name: "SSE Decoder".into(),
                version: version.clone(),
                description: "General-purpose Server-Sent Events (text/event-stream) parser for all SSE streams (event, id, retry, multi-line data, JSON formatting) plus automatic AI streaming transcript aggregation.".into(),
                kind: PluginKind::ProtocolDecoder,
                origin: PluginOrigin::BuiltIn,
                official: true,
                ui_surfaces: vec!["Capture · SSE Tab".into()],
                capabilities: vec![PluginCapability::ProtocolDecoder],
                enabled: true,
                toggleable: false,
                health: PluginHealth::Active,
                source_path: None,
                hooks: vec!["decode_payload".into()],
                ..PluginInfo::default()
            },
            PluginInfo {
                id: PLUGIN_JWT.into(),
                name: "JWT Inspector".into(),
                version: version.clone(),
                description: "Detects and decodes JWT tokens in Authorization: Bearer headers, cookies, query params, and JSON bodies: header, claims, and exp/iat/nbf expiry status.".into(),
                kind: PluginKind::ProtocolDecoder,
                origin: PluginOrigin::BuiltIn,
                official: true,
                ui_surfaces: vec!["Capture · JWT Tab".into()],
                capabilities: vec![PluginCapability::ProtocolDecoder],
                enabled: true,
                toggleable: false,
                health: PluginHealth::Active,
                source_path: None,
                hooks: vec!["decode_payload".into()],
                ..PluginInfo::default()
            },
            PluginInfo {
                id: PLUGIN_GRAPHQL.into(),
                name: "GraphQL Inspector".into(),
                version: version.clone(),
                description: "Extracts GraphQL operation type (query/mutation/subscription), operation name, top-level fields, variables, and formatted query.".into(),
                kind: PluginKind::ProtocolDecoder,
                origin: PluginOrigin::BuiltIn,
                official: true,
                ui_surfaces: vec!["Capture · GraphQL Tab".into()],
                capabilities: vec![PluginCapability::ProtocolDecoder],
                enabled: true,
                toggleable: false,
                health: PluginHealth::Active,
                source_path: None,
                hooks: vec!["decode_payload".into()],
                ..PluginInfo::default()
            },
            PluginInfo {
                id: PLUGIN_TOOLBOX.into(),
                name: "Codec Toolbox".into(),
                version,
                description: "Enables the built-in Tools sidebar workbench for URL, Base64, JWT Encode/Decode/Sign, JSON, Timestamp, and Hash/HMAC utilities.".into(),
                kind: PluginKind::Toolbox,
                origin: PluginOrigin::BuiltIn,
                official: true,
                ui_surfaces: vec!["Sidebar · Tools".into()],
                capabilities: vec![PluginCapability::Toolbox],
                enabled: true,
                toggleable: false,
                health: PluginHealth::Active,
                source_path: None,
                hooks: vec!["sidebar_tools".into()],
                ..PluginInfo::default()
            },
        ];

        plugins.extend(self.external.list_infos(&prefs));

        PluginRegistrySnapshot {
            plugins,
            plugins_dir: self.external.plugins_dir().to_string_lossy().into_owned(),
            rules_dir: self.rules.rules_dir().to_string_lossy().into_owned(),
            protobuf_config_path: self.protobuf_config_path().to_string_lossy().into_owned(),
            protobuf_config: pb_cfg,
            protobuf_loaded_files: pb_files,
            protobuf_message_types: pb_msgs,
            protobuf_services: pb_services,
            protobuf_messages: pb_message_names,
            protobuf_error: pb_err,
        }
    }

    pub fn install_external_plugin(
        &self,
        source_dir: &Path,
        symlink: bool,
    ) -> Result<(PluginInfo, PluginRegistrySnapshot), VelaError> {
        let manifest = self.external.install_from_path(source_dir, symlink)?;
        let snap = self.snapshot();
        let info = snap
            .plugins
            .iter()
            .find(|p| p.id == manifest.id)
            .cloned()
            .ok_or_else(|| {
                VelaError::Unavailable(format!(
                    "Installed plugin `{}` did not appear after reload",
                    manifest.id
                ))
            })?;
        Ok((info, snap))
    }

    /// Enables a built-in official Rust plugin by slug or ID (legacy official Python plugins are now built-in).
    pub fn install_official_plugin(
        &self,
        name: &str,
    ) -> Result<(PluginInfo, PluginRegistrySnapshot), VelaError> {
        let builtin_id = match name.trim().to_ascii_lowercase().as_str() {
            "sse" | "llm-sse-decoder" | "ext.llm-sse-decoder" | PLUGIN_SSE => PLUGIN_SSE,
            "jwt" | "jwt-inspector" | "ext.jwt-inspector" | PLUGIN_JWT => PLUGIN_JWT,
            "graphql" | "graphql-inspector" | "ext.graphql-inspector" | PLUGIN_GRAPHQL => {
                PLUGIN_GRAPHQL
            }
            "toolbox" | "codec" | "codec-toolbox" | PLUGIN_TOOLBOX => PLUGIN_TOOLBOX,
            other => {
                return Err(VelaError::Configuration(format!(
                    "Official plugin `{other}` is now built into Vela in pure Rust. Enable one of: {PLUGIN_SSE}, {PLUGIN_JWT}, {PLUGIN_GRAPHQL}, {PLUGIN_TOOLBOX}"
                )));
            }
        };
        let snap = self.set_enabled(builtin_id, true)?;
        let info = snap
            .plugins
            .iter()
            .find(|p| p.id == builtin_id)
            .cloned()
            .ok_or_else(|| {
                VelaError::Unavailable(format!("Built-in plugin `{builtin_id}` not found"))
            })?;
        Ok((info, snap))
    }

    pub fn remove_external_plugin(
        &self,
        id: &str,
    ) -> Result<(bool, PluginRegistrySnapshot), VelaError> {
        if id.starts_with("vela.") {
            return Err(VelaError::Configuration(format!(
                "Built-in plugin `{id}` cannot be removed; use disable instead"
            )));
        }
        let removed = self.external.remove_plugin(id)?;
        Ok((removed, self.snapshot()))
    }

    pub fn test_external_plugin(
        &self,
        id: &str,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, VelaError> {
        self.external.test_plugin(id, method, params)
    }

    pub fn protobuf_add_dir(&self, dir: String) -> Result<PluginRegistrySnapshot, VelaError> {
        let trimmed = dir.trim().to_owned();
        if trimmed.is_empty() {
            return Err(VelaError::Configuration(
                "Directory path cannot be empty".into(),
            ));
        }
        let (mut cfg, _, _, _) = self.protobuf.stats();
        if !cfg.include_dirs.iter().any(|d| d == &trimmed) {
            cfg.include_dirs.push(trimmed);
        }
        self.save_protobuf_config(cfg)
    }

    pub fn protobuf_remove_dir(&self, dir: &str) -> Result<PluginRegistrySnapshot, VelaError> {
        let (mut cfg, _, _, _) = self.protobuf.stats();
        cfg.include_dirs.retain(|d| d != dir.trim());
        self.save_protobuf_config(cfg)
    }

    pub fn protobuf_add_mapping(
        &self,
        mapping: ProtobufEndpointMapping,
    ) -> Result<PluginRegistrySnapshot, VelaError> {
        let (mut cfg, _, _, _) = self.protobuf.stats();
        if !mapping.id.is_empty() {
            cfg.mappings.retain(|m| m.id != mapping.id);
        }
        cfg.mappings.push(mapping);
        self.save_protobuf_config(cfg)
    }

    pub fn protobuf_remove_mapping(&self, id: &str) -> Result<PluginRegistrySnapshot, VelaError> {
        let (mut cfg, _, _, _) = self.protobuf.stats();
        cfg.mappings.retain(|m| m.id != id);
        self.save_protobuf_config(cfg)
    }

    pub fn protobuf_decode_sample(
        &self,
        message_type: Option<&str>,
        raw: &[u8],
    ) -> Result<DecodedPayload, VelaError> {
        self.protobuf.decode_by_type(message_type, raw)
    }

    pub fn list_grpc_methods(&self) -> Vec<ProtoMethodInfo> {
        self.protobuf.list_grpc_methods()
    }

    pub fn encode_grpc_request(
        &self,
        service: &str,
        method: &str,
        body_json: &str,
    ) -> Result<Vec<u8>, VelaError> {
        self.protobuf
            .encode_grpc_request(service, method, body_json)
    }

    pub fn decode_grpc_response(
        &self,
        service: &str,
        method: &str,
        frame_bytes: &[u8],
    ) -> Result<String, VelaError> {
        self.protobuf
            .decode_grpc_response(service, method, frame_bytes)
    }

    fn active_decoders(&self) -> Vec<&dyn ProtocolDecoderPlugin> {
        let mut decoders: Vec<&dyn ProtocolDecoderPlugin> = Vec::new();
        if self.is_enabled(PLUGIN_PROTOBUF) {
            decoders.push(&self.protobuf);
        }
        decoders
    }

    pub fn run_request_pipeline(&self, req: &mut RequestContext) -> Result<(), VelaError> {
        if self.is_enabled(PLUGIN_YAML_RULES) {
            let decoders = self.active_decoders();
            self.rules.on_request(req, &decoders)?;
        }
        let prefs = self.prefs.read().map(|p| p.clone()).unwrap_or_default();
        self.external.rewrite_request(&prefs, req);
        Ok(())
    }

    pub fn run_mock_pipeline(
        &self,
        req: &RequestContext,
    ) -> Result<Option<MockResponse>, VelaError> {
        if self.is_enabled(PLUGIN_YAML_RULES) {
            return self.rules.on_mock(req);
        }
        Ok(None)
    }

    pub fn run_response_pipeline(
        &self,
        req: &RequestContext,
        res: &mut ResponseContext,
    ) -> Result<(), VelaError> {
        if self.is_enabled(PLUGIN_YAML_RULES) {
            let decoders = self.active_decoders();
            self.rules.on_response(req, res, &decoders)?;
        }
        let prefs = self.prefs.read().map(|p| p.clone()).unwrap_or_default();
        self.external.rewrite_response(&prefs, req, res);
        Ok(())
    }

    pub fn decode_payload(&self, meta: &PayloadMeta, raw: &[u8]) -> Option<DecodedPayload> {
        if raw.is_empty() {
            return None;
        }
        if self.is_enabled(PLUGIN_PROTOBUF)
            && self.protobuf.detect(meta, raw) > DecodeConfidence::None
            && let Ok(decoded) = self.protobuf.decode(meta, raw)
        {
            return Some(decoded);
        }
        let prefs = self.prefs.read().map(|p| p.clone()).unwrap_or_default();
        if let Some(ext_decoded) = self.external.try_decode(&prefs, meta, raw) {
            return Some(ext_decoded);
        }

        let raw_str = std::str::from_utf8(raw).ok()?;
        let ct_lower = meta.content_type.to_ascii_lowercase();

        // Built-in SSE Decoder
        if self.is_enabled(PLUGIN_SSE)
            && (ct_lower.contains("text/event-stream")
                || raw_str.starts_with("data:")
                || raw_str.starts_with("event:"))
        {
            let events = parse_sse_stream(raw_str);
            if !events.is_empty() {
                let summary = summarize_sse_events(&events);
                let json = serde_json::json!({
                    "summary": summary,
                    "events": events,
                });
                let pretty_text =
                    serde_json::to_string_pretty(&json).unwrap_or_else(|_| json.to_string());
                return Some(DecodedPayload {
                    protocol: "SSE".into(),
                    message_type: Some("Server-Sent Events".into()),
                    grpc_framed: false,
                    grpc_compressed: false,
                    json,
                    pretty_text,
                    schema_resolved: true,
                    plugin_id: Some(PLUGIN_SSE.into()),
                    plugin_name: Some("SSE Decoder".into()),
                });
            }
        }

        // Built-in GraphQL Inspector (request payloads)
        if self.is_enabled(PLUGIN_GRAPHQL)
            && meta.direction != Some(PayloadDirection::Response)
            && let Some(parsed) = parse_graphql_payload(raw_str, &meta.path)
        {
            let op_label = match parsed.operation_name.as_deref() {
                Some(name) => format!("{} {name}", parsed.operation_type),
                None => parsed.operation_type.clone(),
            };
            let json = serde_json::to_value(&parsed).unwrap_or(serde_json::Value::Null);
            let pretty_text =
                serde_json::to_string_pretty(&json).unwrap_or_else(|_| json.to_string());
            return Some(DecodedPayload {
                protocol: "GraphQL".into(),
                message_type: Some(op_label),
                grpc_framed: false,
                grpc_compressed: false,
                json,
                pretty_text,
                schema_resolved: true,
                plugin_id: Some(PLUGIN_GRAPHQL.into()),
                plugin_name: Some("GraphQL Inspector".into()),
            });
        }

        // Built-in JWT Inspector
        if self.is_enabled(PLUGIN_JWT) {
            let side = match meta.direction {
                Some(PayloadDirection::Request) => "Request",
                Some(PayloadDirection::Response) => "Response",
                None => "Payload",
            };
            let findings = extract_jwts_from_text(side, raw_str);
            if !findings.is_empty() {
                let count = findings.len();
                let label = if count == 1 {
                    "JWT (1 token)".to_owned()
                } else {
                    format!("JWT ({count} tokens)")
                };
                let json = serde_json::json!({ "tokens": findings });
                let pretty_text =
                    serde_json::to_string_pretty(&json).unwrap_or_else(|_| json.to_string());
                return Some(DecodedPayload {
                    protocol: "JWT".into(),
                    message_type: Some(label),
                    grpc_framed: false,
                    grpc_compressed: false,
                    json,
                    pretty_text,
                    schema_resolved: true,
                    plugin_id: Some(PLUGIN_JWT.into()),
                    plugin_name: Some("JWT Inspector".into()),
                });
            }
        }

        None
    }

    pub fn test_rule_yaml(&self, raw_yaml: &str, input: &RuleTestInput) -> RuleTestResult {
        let decoders = self.active_decoders();
        YamlRulePackEngine::test_yaml(raw_yaml, input, &decoders)
    }

    pub fn rule_pack_summaries(&self) -> Vec<RulePackSummary> {
        self.rules.summaries()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vela_domain::{JwtAlgorithm, encode_jwt};

    #[test]
    fn registers_all_nine_builtin_official_plugins_with_ui_surfaces()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        // Even if a legacy plugins.json listed built-in plugins as disabled, they stay always active.
        std::fs::write(
            dir.path().join("plugins.json"),
            r#"{"disabled_plugins":["vela.routing","vela.decoder.sse","vela.tools.codec"]}"#,
        )?;
        let registry = PluginRegistry::new(dir.path().to_path_buf());
        let snap = registry.snapshot();

        let expected_ids = [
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
        assert_eq!(snap.plugins.len(), expected_ids.len());
        for id in expected_ids {
            assert!(is_builtin_plugin(id));
            assert!(registry.is_enabled(id), "{id} must always be enabled");
            let p = snap
                .plugins
                .iter()
                .find(|item| item.id == id)
                .ok_or_else(|| format!("missing built-in plugin {id}"))?;
            assert!(p.official, "{id} should be official");
            assert_eq!(p.origin, PluginOrigin::BuiltIn);
            assert!(p.enabled, "{id} must be enabled in snapshot");
            assert!(!p.toggleable, "{id} must be non-toggleable");
            assert!(!p.ui_surfaces.is_empty(), "{id} missing ui_surfaces");
            let err = registry.set_enabled(id, false);
            assert!(err.is_err(), "disabling built-in {id} must fail");
        }
        Ok(())
    }

    #[test]
    fn builtin_decoders_stay_active_while_external_plugins_remain_toggleable()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let registry = PluginRegistry::new(dir.path().to_path_buf());

        // Built-in SSE
        let sse_meta = PayloadMeta {
            direction: Some(PayloadDirection::Response),
            content_type: "text/event-stream".into(),
            ..PayloadMeta::default()
        };
        let sse_raw = b"event: tick\ndata: {\"price\":42}\n\n";
        let decoded_sse = registry
            .decode_payload(&sse_meta, sse_raw)
            .ok_or("expected SSE decode")?;
        assert_eq!(decoded_sse.protocol, "SSE");
        assert_eq!(decoded_sse.plugin_id.as_deref(), Some(PLUGIN_SSE));
        assert!(registry.set_enabled(PLUGIN_SSE, false).is_err());
        assert!(registry.decode_payload(&sse_meta, sse_raw).is_some());

        // Built-in GraphQL
        let gql_meta = PayloadMeta {
            direction: Some(PayloadDirection::Request),
            path: "/graphql".into(),
            content_type: "application/json".into(),
            ..PayloadMeta::default()
        };
        let gql_raw = br#"{"operationName":"GetUser","query":"query GetUser { user { id } }"}"#;
        let decoded_gql = registry
            .decode_payload(&gql_meta, gql_raw)
            .ok_or("expected GraphQL decode")?;
        assert_eq!(decoded_gql.protocol, "GraphQL");
        assert_eq!(decoded_gql.plugin_id.as_deref(), Some(PLUGIN_GRAPHQL));
        assert!(registry.set_enabled(PLUGIN_GRAPHQL, false).is_err());

        // Built-in JWT
        let tok = encode_jwt(
            r#"{"alg":"HS256","typ":"JWT"}"#,
            r#"{"sub":"u_99","exp":1900000000}"#,
            "demo-secret",
            JwtAlgorithm::Hs256,
        )
        .unwrap_or_default();
        let jwt_meta = PayloadMeta {
            direction: Some(PayloadDirection::Response),
            content_type: "application/json".into(),
            ..PayloadMeta::default()
        };
        let jwt_raw = format!(r#"{{"access_token":"{tok}"}}"#);
        let decoded_jwt = registry
            .decode_payload(&jwt_meta, jwt_raw.as_bytes())
            .ok_or("expected JWT decode")?;
        assert_eq!(decoded_jwt.protocol, "JWT");
        assert_eq!(decoded_jwt.plugin_id.as_deref(), Some(PLUGIN_JWT));
        assert!(registry.set_enabled(PLUGIN_JWT, false).is_err());

        // External custom plugin remains toggleable
        #[cfg(unix)]
        {
            let work = tempfile::tempdir()?;
            let ext_src = crate::scaffold_plugin(work.path(), "toggle-sh", "shell")?;
            let (ext_info, _) = registry.install_external_plugin(&ext_src, false)?;
            assert!(ext_info.toggleable);
            assert!(ext_info.enabled);

            let ext_meta = PayloadMeta {
                direction: Some(PayloadDirection::Response),
                content_type: "application/x-custom".into(),
                ..PayloadMeta::default()
            };
            let decoded_ext = registry
                .decode_payload(&ext_meta, b"custom-frame")
                .ok_or("expected external plugin decode when enabled")?;
            assert_eq!(decoded_ext.plugin_id.as_deref(), Some("ext.toggle-sh"));

            let snap_off = registry.set_enabled("ext.toggle-sh", false)?;
            assert!(!snap_off.is_enabled("ext.toggle-sh"));
            assert!(
                registry
                    .decode_payload(&ext_meta, b"custom-frame")
                    .is_none()
            );

            let snap_on = registry.set_enabled("ext.toggle-sh", true)?;
            assert!(snap_on.is_enabled("ext.toggle-sh"));
            assert!(
                registry
                    .decode_payload(&ext_meta, b"custom-frame")
                    .is_some()
            );
        }
        Ok(())
    }
}
