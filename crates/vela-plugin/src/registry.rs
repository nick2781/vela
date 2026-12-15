use crate::external::ExternalPluginHost;
use crate::protobuf::ProtobufDecoderPlugin;
use crate::rules::YamlRulePackEngine;
use crate::traits::{
    DecodeConfidence, DecodedPayload, MockResponse, PayloadMeta, ProtocolDecoderPlugin,
    RequestContext, ResponseContext, TrafficPipelineHook,
};
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use vela_domain::{
    PLUGIN_CAPTURE, PLUGIN_DIAGNOSTICS, PLUGIN_PROTOBUF, PLUGIN_ROUTING, PLUGIN_YAML_RULES,
    PluginCapability, PluginHealth, PluginInfo, PluginKind, PluginOrigin, PluginPreferences,
    PluginRegistrySnapshot, ProtoMethodInfo, ProtobufConfig, ProtobufEndpointMapping,
    RulePackSummary, RuleTestInput, RuleTestResult, VelaError,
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
        self.prefs.read().map(|p| p.is_enabled(id)).unwrap_or(true)
    }

    pub fn set_enabled(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<PluginRegistrySnapshot, VelaError> {
        // Capture is core to Vela's traffic analyzer identity, but Routing/YAML Rules/Protobuf/External can be toggled.
        if id == PLUGIN_CAPTURE && !enabled {
            return Err(VelaError::Configuration(
                "Capture module is a core capability and cannot be unloaded".into(),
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
                description: "Rule-based outbound routing, proxy groups, TUN mode, DNS & YAML profiles. Disable for pure analyzer mode.".into(),
                kind: PluginKind::Routing,
                origin: PluginOrigin::BuiltIn,
                capabilities: vec![PluginCapability::RoutingEngine],
                enabled: prefs.is_enabled(PLUGIN_ROUTING),
                toggleable: true,
                health: if prefs.is_enabled(PLUGIN_ROUTING) {
                    PluginHealth::Active
                } else {
                    PluginHealth::Disabled
                },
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
                capabilities: vec![PluginCapability::Diagnostics],
                enabled: prefs.is_enabled(PLUGIN_DIAGNOSTICS),
                toggleable: true,
                health: if prefs.is_enabled(PLUGIN_DIAGNOSTICS) {
                    PluginHealth::Active
                } else {
                    PluginHealth::Disabled
                },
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
                capabilities: vec![PluginCapability::TrafficPipeline],
                enabled: prefs.is_enabled(PLUGIN_YAML_RULES),
                toggleable: true,
                health: if prefs.is_enabled(PLUGIN_YAML_RULES) {
                    PluginHealth::Active
                } else {
                    PluginHealth::Disabled
                },
                source_path: Some(self.rules.rules_dir().to_string_lossy().into_owned()),
                hooks: vec!["on_request".into(), "on_mock".into(), "on_response".into()],
                ..PluginInfo::default()
            },
            PluginInfo {
                id: PLUGIN_PROTOBUF.into(),
                name: "Protobuf / RPC Decoder".into(),
                version,
                description: "Compiles .proto source directories in pure Rust to decode gRPC & HTTP+Protobuf payloads and enable binary JSON-patch rewriting.".into(),
                kind: PluginKind::ProtocolDecoder,
                origin: PluginOrigin::BuiltIn,
                capabilities: vec![PluginCapability::ProtocolDecoder],
                enabled: prefs.is_enabled(PLUGIN_PROTOBUF),
                toggleable: true,
                health: if !prefs.is_enabled(PLUGIN_PROTOBUF) {
                    PluginHealth::Disabled
                } else if let Some(msg) = pb_err.clone() {
                    PluginHealth::Error { message: msg }
                } else {
                    PluginHealth::Active
                },
                source_path: Some(self.protobuf_config_path().to_string_lossy().into_owned()),
                hooks: vec!["decode_payload".into(), "encode_payload".into()],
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

    pub fn install_official_plugin(
        &self,
        name: &str,
    ) -> Result<(PluginInfo, PluginRegistrySnapshot), VelaError> {
        let manifest = self.external.install_official_plugin(name)?;
        let snap = self.snapshot();
        let info = snap
            .plugins
            .iter()
            .find(|p| p.id == manifest.id)
            .cloned()
            .ok_or_else(|| {
                VelaError::Unavailable(format!(
                    "Installed official plugin `{}` did not appear after reload",
                    manifest.id
                ))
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
        self.external.try_decode(&prefs, meta, raw)
    }

    pub fn test_rule_yaml(&self, raw_yaml: &str, input: &RuleTestInput) -> RuleTestResult {
        let decoders = self.active_decoders();
        YamlRulePackEngine::test_yaml(raw_yaml, input, &decoders)
    }

    pub fn rule_pack_summaries(&self) -> Vec<RulePackSummary> {
        self.rules.summaries()
    }
}
