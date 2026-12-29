//! Owns Tokio, bounded commands, coalesced snapshots and all background work.
mod capture;
mod editor;
mod egress;
pub mod ipc;
mod lan;
mod live;
mod node_geo;
mod observability;
mod releases;
mod rule_tools;
mod tools;
pub use live::RuntimeOptions;
pub use live::dashboard_session::{
    request_process_focus as request_dashboard_process_focus,
    take_process_focus as take_dashboard_process_focus,
};
#[cfg(target_os = "macos")]
pub use releases::finish_app_update;
pub use releases::{AppUpdateState, ReleaseEntry, ReleaseInfo};
use std::{
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::{mpsc, oneshot, watch};
use vela_domain::*;
use vela_engine::MockSource;
pub use vela_platform::process_icon_png;
use vela_plugin::PluginRegistry;

/// Unified regex/structured capture filter helper exposed to UI without leaking `vela-plugin`.
pub fn matches_capture_filter(
    exchange: &CapturedExchange,
    query: &str,
    regex_mode: bool,
) -> Result<bool, VelaError> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(true);
    }
    let compiled = vela_plugin::CompiledMatcher::parse_filter_bar(trimmed, regex_mode)?;
    Ok(compiled.matches_exchange(exchange))
}

/// Converts the active Capture Filter Bar query into a ready-to-edit YAML Rule Pack template.
pub fn filter_bar_to_yaml_pack(query: &str, regex_mode: bool, pack_name: &str) -> String {
    let matcher = vela_plugin::CompiledMatcher::filter_bar_to_matcher(query, regex_mode);
    let pack = RulePack {
        version: 1,
        name: if pack_name.trim().is_empty() {
            "custom-rule-pack".into()
        } else {
            pack_name.trim().to_owned()
        },
        description: Some("Created from Capture Filter".into()),
        enabled: true,
        priority: 100,
        rules: vec![TrafficRule {
            id: "rule-1".into(),
            enabled: true,
            description: Some("Edit request/mock/response mutations below".into()),
            matcher,
            request: None,
            mock: None,
            map_local: None,
            response: Some(ResponseMutation {
                set_status: None,
                delay_ms: 0,
                set_headers: [("X-Vela-Rewritten".into(), "true".into())]
                    .into_iter()
                    .collect(),
                del_headers: Vec::new(),
                body_replace: None,
                json_patch: None,
                set_body: None,
            }),
        }],
    };
    serde_saphyr::to_string(&pack).unwrap_or_default()
}

pub fn validate_rule_pack_yaml(raw_yaml: &str) -> Result<RulePack, VelaError> {
    vela_plugin::YamlRulePackEngine::validate_yaml(raw_yaml)
}

pub fn serialize_protobuf_config_yaml(config: &ProtobufConfig) -> String {
    serde_saphyr::to_string(config).unwrap_or_default()
}

/// Scaffolds a new runnable external JSON-RPC plugin (`python`, `node`, or `sh`).
pub fn scaffold_external_plugin(
    parent_dir: &std::path::Path,
    name: &str,
    lang: &str,
) -> Result<PathBuf, VelaError> {
    vela_plugin::scaffold_plugin(parent_dir, name, lang)
}

/// Generates a starter declarative YAML Rule Pack directly from a captured exchange.
pub fn exchange_to_yaml_pack(exchange: &CapturedExchange) -> String {
    let safe_slug: String = exchange
        .host
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let pack_name = format!(
        "capture-{}-{}",
        exchange.id,
        safe_slug
            .trim_matches('-')
            .chars()
            .take(24)
            .collect::<String>()
    );
    let url_pattern = if exchange.path.is_empty() || exchange.path == "/" {
        format!("*{}*", exchange.host)
    } else {
        let base_path = exchange.path.split('?').next().unwrap_or(&exchange.path);
        format!("*{}{}*", exchange.host, base_path)
    };
    let (json_patch, set_body) = if let Some(decoded) = exchange
        .decoded_response_body
        .as_deref()
        .or((!exchange.response_body.is_empty()).then_some(exchange.response_body.as_str()))
    {
        if serde_json::from_str::<serde_json::Value>(decoded).is_ok() {
            (Some(serde_json::json!({ "vela_patched": true })), None)
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };
    let pack = RulePack {
        version: 1,
        name: pack_name,
        description: Some(format!(
            "Generated from capture #{} ({} {})",
            exchange.id, exchange.method, exchange.url
        )),
        enabled: true,
        priority: 50,
        rules: vec![TrafficRule {
            id: format!("rule-{}", exchange.id),
            enabled: true,
            description: Some("Edit request headers, mock response, or response patch".into()),
            matcher: TrafficMatcher {
                method: MethodFilter::Single(exchange.method.clone()),
                url: Some(url_pattern),
                host: Some(exchange.host.clone()),
                ..Default::default()
            },
            request: None,
            mock: None,
            map_local: None,
            response: Some(ResponseMutation {
                set_status: None,
                delay_ms: 0,
                set_headers: [("X-Vela-Rewritten".into(), "true".into())]
                    .into_iter()
                    .collect(),
                del_headers: Vec::new(),
                body_replace: None,
                json_patch,
                set_body,
            }),
        }],
    };
    serde_saphyr::to_string(&pack).unwrap_or_default()
}

enum RuntimeCommand {
    Action(AppCommand),
    OpenProfile {
        id: String,
        reply: oneshot::Sender<Result<ProfileWorkspace, VelaError>>,
    },
    SaveProfile {
        edit: ProfileEdit,
        reply: oneshot::Sender<Result<ProfileSave, VelaError>>,
    },
    ImportVerge {
        directory: Option<PathBuf>,
        reply: oneshot::Sender<Result<ProfileMigration, VelaError>>,
    },
    Providers {
        kind: ProviderKind,
        update: Option<String>,
        reply: oneshot::Sender<Result<Vec<Provider>, VelaError>>,
    },
    PreviewRule {
        target: String,
        reply: oneshot::Sender<Result<RulePreview, VelaError>>,
    },
    CheckEgress(oneshot::Sender<Result<EgressReport, VelaError>>),
    CheckProxyEgress {
        proxy: String,
        reply: oneshot::Sender<Result<EgressReport, VelaError>>,
    },
    ProbeEndpoint {
        target: String,
        reply: oneshot::Sender<Result<EndpointProbeReport, VelaError>>,
    },
    AddQuickRule {
        rule: String,
        reply: oneshot::Sender<Result<usize, VelaError>>,
    },
    UpdateCaptureConfig {
        config: CaptureConfig,
        reply: oneshot::Sender<Result<(), VelaError>>,
    },
    ReplayCapture {
        exchange: Box<CapturedExchange>,
        reply: oneshot::Sender<Result<CapturedExchange, VelaError>>,
    },
    ComposeCapture {
        request: Box<ComposeRequest>,
        reply: oneshot::Sender<Result<CapturedExchange, VelaError>>,
    },
    InstallMacCa {
        reply: oneshot::Sender<Result<String, VelaError>>,
    },
    InstallSimulatorCa {
        udid: Option<String>,
        reply: oneshot::Sender<Result<String, VelaError>>,
    },
    ListBootedSimulators {
        reply: oneshot::Sender<Vec<SimulatorDevice>>,
    },
    ResolveBreakpoint {
        id: u64,
        decision: BreakpointDecision,
        reply: oneshot::Sender<Result<(), VelaError>>,
    },
    ImportHar {
        path: PathBuf,
        reply: oneshot::Sender<Result<usize, VelaError>>,
    },
    ExportRuleBundle {
        path: PathBuf,
        bundle: CaptureRuleBundle,
        reply: oneshot::Sender<Result<(), VelaError>>,
    },
    ImportRuleBundle {
        path: PathBuf,
        reply: oneshot::Sender<Result<CaptureRuleBundle, VelaError>>,
    },
    ClearCaptures,
    ClearDnsStream,
    ExportHar {
        path: PathBuf,
        exchanges: Vec<CapturedExchange>,
        reply: oneshot::Sender<Result<(), VelaError>>,
    },
    CheckAppUpdate,
    DownloadAppUpdate {
        version: String,
    },
    InstallAppUpdate {
        version: String,
        dashboard_open: bool,
        reply: oneshot::Sender<Result<(), VelaError>>,
    },
    QueryDns {
        name: String,
        kind: DnsRecordType,
        reply: oneshot::Sender<Result<DnsResponse, VelaError>>,
    },
    FlushResolver {
        cache: ResolverCache,
        reply: oneshot::Sender<Result<(), VelaError>>,
    },
    ExportLogs {
        path: PathBuf,
        snapshot: Arc<LogSnapshot>,
        filter: LogFilter,
        reply: oneshot::Sender<Result<(), VelaError>>,
    },
    ExportRules {
        path: PathBuf,
        rules: Vec<Rule>,
        reply: oneshot::Sender<Result<(), VelaError>>,
    },
    ExportProfile {
        id: String,
        path: PathBuf,
        reply: oneshot::Sender<Result<(), VelaError>>,
    },
    ExportText {
        path: PathBuf,
        content: String,
        reply: oneshot::Sender<Result<(), VelaError>>,
    },
    ImportText {
        path: PathBuf,
        reply: oneshot::Sender<Result<String, VelaError>>,
    },
    ImportRules {
        path: PathBuf,
        reply: oneshot::Sender<Result<usize, VelaError>>,
    },
    ClearImportedRules {
        reply: oneshot::Sender<Result<(), VelaError>>,
    },
    ResetProfileOverrides {
        id: String,
        reply: oneshot::Sender<Result<(), VelaError>>,
    },
    SetPluginEnabled {
        id: String,
        enabled: bool,
        reply: oneshot::Sender<Result<PluginRegistrySnapshot, VelaError>>,
    },
    ReloadPlugins {
        reply: oneshot::Sender<PluginRegistrySnapshot>,
    },
    SaveProtobufYaml {
        raw_yaml: String,
        reply: oneshot::Sender<Result<PluginRegistrySnapshot, VelaError>>,
    },
    SaveProtobufConfig {
        config: ProtobufConfig,
        reply: oneshot::Sender<Result<PluginRegistrySnapshot, VelaError>>,
    },
    ApplyRulePackYaml {
        raw_yaml: String,
        ephemeral: bool,
        ttl_secs: Option<u64>,
        reply: oneshot::Sender<Result<RulePackSummary, VelaError>>,
    },
    SetRulePackEnabled {
        name: String,
        enabled: bool,
        reply: oneshot::Sender<Result<RulePackSummary, VelaError>>,
    },
    RemoveRulePack {
        name: String,
        reply: oneshot::Sender<Result<bool, VelaError>>,
    },
    ClearEphemeralRulePacks {
        reply: oneshot::Sender<usize>,
    },
    TestRulePackYaml {
        raw_yaml: String,
        input: RuleTestInput,
        reply: oneshot::Sender<RuleTestResult>,
    },
    ReloadRulePacks {
        reply: oneshot::Sender<Result<usize, VelaError>>,
    },
    InstallExternalPlugin {
        path: PathBuf,
        symlink: bool,
        reply: oneshot::Sender<Result<(PluginInfo, PluginRegistrySnapshot), VelaError>>,
    },
    RemoveExternalPlugin {
        id: String,
        reply: oneshot::Sender<Result<(bool, PluginRegistrySnapshot), VelaError>>,
    },
    TestExternalPlugin {
        id: String,
        method: String,
        params: serde_json::Value,
        reply: oneshot::Sender<Result<serde_json::Value, VelaError>>,
    },
    ProtobufAddDir {
        dir: String,
        reply: oneshot::Sender<Result<PluginRegistrySnapshot, VelaError>>,
    },
    ProtobufRemoveDir {
        dir: String,
        reply: oneshot::Sender<Result<PluginRegistrySnapshot, VelaError>>,
    },
    ProtobufAddMapping {
        mapping: ProtobufEndpointMapping,
        reply: oneshot::Sender<Result<PluginRegistrySnapshot, VelaError>>,
    },
    ProtobufRemoveMapping {
        id: String,
        reply: oneshot::Sender<Result<PluginRegistrySnapshot, VelaError>>,
    },
    ProtobufDecodeSample {
        message_type: Option<String>,
        raw: Vec<u8>,
        reply: oneshot::Sender<Result<serde_json::Value, VelaError>>,
    },
    InvokeGrpcClient {
        req: GrpcClientRequest,
        reply: oneshot::Sender<Result<CapturedExchange, VelaError>>,
    },
    ListGrpcMethods {
        reply: oneshot::Sender<Vec<ProtoMethodInfo>>,
    },
    ExportSession {
        path: PathBuf,
        exchanges: Vec<CapturedExchange>,
        reply: oneshot::Sender<Result<(), VelaError>>,
    },
    ImportSession {
        path: PathBuf,
        reply: oneshot::Sender<Result<usize, VelaError>>,
    },
    InstallOfficialPlugin {
        name: String,
        reply: oneshot::Sender<Result<(PluginInfo, PluginRegistrySnapshot), VelaError>>,
    },
}

#[derive(Clone)]
pub struct RuntimeHandle {
    commands: mpsc::Sender<RuntimeCommand>,
    pub telemetry: watch::Receiver<Arc<TelemetrySnapshot>>,
    pub proxies: watch::Receiver<Arc<ProxySnapshot>>,
    pub connections: watch::Receiver<Arc<ConnectionSnapshot>>,
    pub rules: watch::Receiver<Arc<RuleSnapshot>>,
    pub profiles: watch::Receiver<Arc<ProfileSnapshot>>,
    pub logs: watch::Receiver<Arc<LogSnapshot>>,
    pub settings: watch::Receiver<Arc<SettingsSnapshot>>,
    pub update: watch::Receiver<Arc<AppUpdateState>>,
    pub capture: watch::Receiver<Arc<CaptureSnapshot>>,
    pub dns_stream: watch::Receiver<Arc<DnsStreamSnapshot>>,
    pub stability: watch::Receiver<Arc<StabilitySnapshot>>,
    pub traffic_history: watch::Receiver<Arc<TrafficHistorySnapshot>>,
    pub node_geo: watch::Receiver<Arc<NodeGeoSnapshot>>,
    pub reopen_dashboard: watch::Receiver<bool>,
    stop: watch::Sender<bool>,
    stopped: watch::Receiver<bool>,
}

impl RuntimeHandle {
    /// Never blocks the foreground thread; saturation is an explicit error.
    pub fn send(&self, command: AppCommand) -> Result<(), VelaError> {
        self.commands
            .try_send(RuntimeCommand::Action(command))
            .map_err(|_| VelaError::CommandUnavailable)
    }
    pub async fn open_profile_editor(&self, id: String) -> Result<ProfileWorkspace, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::OpenProfile { id, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn save_profile_document(&self, edit: ProfileEdit) -> Result<ProfileSave, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::SaveProfile { edit, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn import_verge(
        &self,
        directory: Option<PathBuf>,
    ) -> Result<ProfileMigration, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ImportVerge { directory, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn providers(
        &self,
        kind: ProviderKind,
        update: Option<String>,
    ) -> Result<Vec<Provider>, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::Providers {
                kind,
                update,
                reply,
            })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn preview_rule(&self, target: String) -> Result<RulePreview, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::PreviewRule { target, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn check_egress(&self) -> Result<EgressReport, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::CheckEgress(reply))
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn check_proxy_egress(&self, proxy: String) -> Result<EgressReport, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::CheckProxyEgress { proxy, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn probe_endpoint(&self, target: String) -> Result<EndpointProbeReport, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ProbeEndpoint { target, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn add_quick_rule(&self, rule: String) -> Result<usize, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::AddQuickRule { rule, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn update_capture_config(&self, config: CaptureConfig) -> Result<(), VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::UpdateCaptureConfig { config, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn replay_capture(
        &self,
        exchange: CapturedExchange,
    ) -> Result<CapturedExchange, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ReplayCapture {
                exchange: Box::new(exchange),
                reply,
            })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn compose_capture(
        &self,
        request: ComposeRequest,
    ) -> Result<CapturedExchange, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ComposeCapture {
                request: Box::new(request),
                reply,
            })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn install_mac_ca(&self) -> Result<String, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::InstallMacCa { reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn install_simulator_ca(&self, udid: Option<String>) -> Result<String, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::InstallSimulatorCa { udid, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn resolve_breakpoint(
        &self,
        id: u64,
        decision: BreakpointDecision,
    ) -> Result<(), VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ResolveBreakpoint {
                id,
                decision,
                reply,
            })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn import_har_file(&self, path: PathBuf) -> Result<usize, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ImportHar { path, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn export_rule_bundle(
        &self,
        path: PathBuf,
        bundle: CaptureRuleBundle,
    ) -> Result<(), VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ExportRuleBundle {
                path,
                bundle,
                reply,
            })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn import_rule_bundle(&self, path: PathBuf) -> Result<CaptureRuleBundle, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ImportRuleBundle { path, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn list_booted_simulators(&self) -> Vec<SimulatorDevice> {
        let (reply, result) = oneshot::channel();
        if self
            .commands
            .try_send(RuntimeCommand::ListBootedSimulators { reply })
            .is_err()
        {
            return Vec::new();
        }
        result.await.unwrap_or_default()
    }
    pub fn cli_install_status(&self) -> Option<PathBuf> {
        ipc::cli_install_status()
    }
    pub fn install_cli(&self) -> Result<PathBuf, VelaError> {
        ipc::install_cli_symlink()
    }
    pub fn install_agent_skill(&self) -> Result<Vec<PathBuf>, VelaError> {
        ipc::install_agent_skill()
    }
    pub fn agent_skill_markdown(&self) -> &'static str {
        ipc::agent_skill_markdown()
    }
    pub fn clear_captures(&self) {
        let _ = self.commands.try_send(RuntimeCommand::ClearCaptures);
    }
    pub fn clear_dns_stream(&self) {
        let _ = self.commands.try_send(RuntimeCommand::ClearDnsStream);
    }
    pub async fn export_har(
        &self,
        path: PathBuf,
        exchanges: Vec<CapturedExchange>,
    ) -> Result<(), VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ExportHar {
                path,
                exchanges,
                reply,
            })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub fn trigger_update_check(&self) {
        let _ = self.commands.try_send(RuntimeCommand::CheckAppUpdate);
    }
    pub fn download_app_update(&self, version: String) {
        let _ = self
            .commands
            .try_send(RuntimeCommand::DownloadAppUpdate { version });
    }
    pub async fn install_app_update(
        &self,
        version: String,
        dashboard_open: bool,
    ) -> Result<(), VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::InstallAppUpdate {
                version,
                dashboard_open,
                reply,
            })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn query_dns(
        &self,
        name: String,
        kind: DnsRecordType,
    ) -> Result<DnsResponse, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::QueryDns { name, kind, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn flush_resolver_cache(&self, cache: ResolverCache) -> Result<(), VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::FlushResolver { cache, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn export_logs(
        &self,
        path: PathBuf,
        snapshot: Arc<LogSnapshot>,
        filter: LogFilter,
    ) -> Result<(), VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ExportLogs {
                path,
                snapshot,
                filter,
                reply,
            })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn export_rules(&self, path: PathBuf, rules: Vec<Rule>) -> Result<(), VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ExportRules { path, rules, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn export_profile(&self, id: String, path: PathBuf) -> Result<(), VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ExportProfile { id, path, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn export_text(&self, path: PathBuf, content: String) -> Result<(), VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ExportText {
                path,
                content,
                reply,
            })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn import_text(&self, path: PathBuf) -> Result<String, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ImportText { path, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn import_rules(&self, path: PathBuf) -> Result<usize, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ImportRules { path, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn clear_imported_rules(&self) -> Result<(), VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ClearImportedRules { reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn reset_profile_overrides(&self, id: String) -> Result<(), VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ResetProfileOverrides { id, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn set_plugin_enabled(
        &self,
        id: String,
        enabled: bool,
    ) -> Result<PluginRegistrySnapshot, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::SetPluginEnabled { id, enabled, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn reload_plugins(&self) -> Result<PluginRegistrySnapshot, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ReloadPlugins { reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)
    }
    pub async fn save_protobuf_yaml(
        &self,
        raw_yaml: String,
    ) -> Result<PluginRegistrySnapshot, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::SaveProtobufYaml { raw_yaml, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn save_protobuf_config(
        &self,
        config: ProtobufConfig,
    ) -> Result<PluginRegistrySnapshot, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::SaveProtobufConfig { config, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn apply_rule_pack_yaml(
        &self,
        raw_yaml: String,
        ephemeral: bool,
        ttl_secs: Option<u64>,
    ) -> Result<RulePackSummary, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ApplyRulePackYaml {
                raw_yaml,
                ephemeral,
                ttl_secs,
                reply,
            })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn set_rule_pack_enabled(
        &self,
        name: String,
        enabled: bool,
    ) -> Result<RulePackSummary, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::SetRulePackEnabled {
                name,
                enabled,
                reply,
            })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn remove_rule_pack(&self, name: String) -> Result<bool, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::RemoveRulePack { name, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn clear_ephemeral_rule_packs(&self) -> Result<usize, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ClearEphemeralRulePacks { reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)
    }
    pub async fn test_rule_pack_yaml(
        &self,
        raw_yaml: String,
        input: RuleTestInput,
    ) -> Result<RuleTestResult, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::TestRulePackYaml {
                raw_yaml,
                input,
                reply,
            })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)
    }
    pub async fn reload_rule_packs(&self) -> Result<usize, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ReloadRulePacks { reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn install_external_plugin(
        &self,
        path: PathBuf,
        symlink: bool,
    ) -> Result<(PluginInfo, PluginRegistrySnapshot), VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::InstallExternalPlugin {
                path,
                symlink,
                reply,
            })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn remove_external_plugin(
        &self,
        id: String,
    ) -> Result<(bool, PluginRegistrySnapshot), VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::RemoveExternalPlugin { id, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn test_external_plugin(
        &self,
        id: String,
        method: String,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::TestExternalPlugin {
                id,
                method,
                params,
                reply,
            })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    /// Convenience UI smoke-test helper that avoids exposing `serde_json` to `vela-ui`.
    pub async fn test_external_plugin_sample(&self, id: String) -> Result<u64, VelaError> {
        let params = serde_json::json!({
            "url": "https://api.example.test/v1/demo",
            "method": "POST",
            "direction": "response",
            "content_type": "application/octet-stream",
            "headers": [],
            "payload_base64": "SGVsbG8gVmVsYQ=="
        });
        let val = self
            .test_external_plugin(id, "decode_payload".into(), params)
            .await?;
        Ok(val["elapsed_ms"].as_u64().unwrap_or(0))
    }
    pub async fn protobuf_add_dir(&self, dir: String) -> Result<PluginRegistrySnapshot, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ProtobufAddDir { dir, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn protobuf_remove_dir(
        &self,
        dir: String,
    ) -> Result<PluginRegistrySnapshot, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ProtobufRemoveDir { dir, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn protobuf_add_mapping(
        &self,
        mapping: ProtobufEndpointMapping,
    ) -> Result<PluginRegistrySnapshot, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ProtobufAddMapping { mapping, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn protobuf_remove_mapping(
        &self,
        id: String,
    ) -> Result<PluginRegistrySnapshot, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ProtobufRemoveMapping { id, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn protobuf_decode_sample(
        &self,
        message_type: Option<String>,
        raw: Vec<u8>,
    ) -> Result<serde_json::Value, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ProtobufDecodeSample {
                message_type,
                raw,
                reply,
            })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn invoke_grpc_client(
        &self,
        req: GrpcClientRequest,
    ) -> Result<CapturedExchange, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::InvokeGrpcClient { req, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn list_grpc_methods(&self) -> Result<Vec<ProtoMethodInfo>, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ListGrpcMethods { reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)
    }
    pub async fn export_session(
        &self,
        path: PathBuf,
        exchanges: Vec<CapturedExchange>,
    ) -> Result<(), VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ExportSession {
                path,
                exchanges,
                reply,
            })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn import_session(&self, path: PathBuf) -> Result<usize, VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::ImportSession { path, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn install_official_plugin(
        &self,
        name: String,
    ) -> Result<(PluginInfo, PluginRegistrySnapshot), VelaError> {
        let (reply, result) = oneshot::channel();
        self.commands
            .try_send(RuntimeCommand::InstallOfficialPlugin { name, reply })
            .map_err(|_| VelaError::CommandUnavailable)?;
        result.await.map_err(|_| VelaError::CommandUnavailable)?
    }
    pub async fn shutdown(&self) {
        let _ = self.stop.send(true);
        let mut stopped = self.stopped.clone();
        while !*stopped.borrow_and_update() {
            if stopped.changed().await.is_err() {
                break;
            }
        }
    }
}

pub struct RuntimeEngine {
    runtime: Option<tokio::runtime::Runtime>,
    pub handle: RuntimeHandle,
}

impl RuntimeEngine {
    pub fn start(mock: bool) -> Result<Self, VelaError> {
        Self::start_options(RuntimeOptions {
            mock,
            ..Default::default()
        })
    }

    pub fn start_options(options: RuntimeOptions) -> Result<Self, VelaError> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("vela-worker")
            .build()
            .map_err(|e| VelaError::Io(e.to_string()))?;
        let (senders, handle, commands, stop) = channels();
        let ipc_stop = stop.requested.clone();
        if !options.dashboard_client {
            let ipc_handle = handle.clone();
            let socket_override = options
                .data_home
                .as_ref()
                .map(|dir| dir.join("vela-ctl.sock"));
            runtime.spawn(async move {
                ipc::spawn_server(ipc_handle, socket_override, ipc_stop);
            });
        }
        if options.mock {
            let mock_update = mock_update_state_from_env();
            senders.update.send_replace(Arc::new(mock_update.clone()));
            runtime.spawn(run_mock(
                options.mock_stress,
                mock_update,
                senders,
                commands,
                stop,
            ));
        } else if options.dashboard_client {
            runtime.spawn(live::dashboard_session::run_dashboard_client(
                options, senders, commands, stop,
            ));
        } else {
            runtime.spawn(live::run(options, senders, commands, stop));
        }
        Ok(Self {
            runtime: Some(runtime),
            handle,
        })
    }
}

impl Drop for RuntimeEngine {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            // Dropping a Tokio Runtime waits for workers. Never do that on GPUI.
            runtime.shutdown_background();
        }
    }
}

#[derive(Clone)]
struct Publishers {
    telemetry: watch::Sender<Arc<TelemetrySnapshot>>,
    proxies: watch::Sender<Arc<ProxySnapshot>>,
    connections: watch::Sender<Arc<ConnectionSnapshot>>,
    rules: watch::Sender<Arc<RuleSnapshot>>,
    profiles: watch::Sender<Arc<ProfileSnapshot>>,
    logs: watch::Sender<Arc<LogSnapshot>>,
    settings: watch::Sender<Arc<SettingsSnapshot>>,
    update: watch::Sender<Arc<AppUpdateState>>,
    capture: watch::Sender<Arc<CaptureSnapshot>>,
    dns_stream: watch::Sender<Arc<DnsStreamSnapshot>>,
    stability: watch::Sender<Arc<StabilitySnapshot>>,
    traffic_history: watch::Sender<Arc<TrafficHistorySnapshot>>,
    node_geo: watch::Sender<Arc<NodeGeoSnapshot>>,
    reopen_dashboard: watch::Sender<bool>,
}

struct StopSignal {
    requested: watch::Receiver<bool>,
    complete: watch::Sender<bool>,
}

fn channels() -> (
    Publishers,
    RuntimeHandle,
    mpsc::Receiver<RuntimeCommand>,
    StopSignal,
) {
    let (commands, receiver) = mpsc::channel(64);
    let (telemetry_tx, telemetry) = watch::channel(Arc::default());
    let (proxies_tx, proxies) = watch::channel(Arc::default());
    let (connections_tx, connections) = watch::channel(Arc::default());
    let (rules_tx, rules) = watch::channel(Arc::default());
    let (profiles_tx, profiles) = watch::channel(Arc::default());
    let (logs_tx, logs) = watch::channel(Arc::default());
    let (settings_tx, settings) = watch::channel(Arc::default());
    let (update_tx, update) = watch::channel(Arc::default());
    let (capture_tx, capture) = watch::channel(Arc::default());
    let (dns_stream_tx, dns_stream) = watch::channel(Arc::default());
    let (stability_tx, stability) = watch::channel(Arc::default());
    let (traffic_history_tx, traffic_history) = watch::channel(Arc::default());
    let (node_geo_tx, node_geo) = watch::channel(Arc::default());
    let (reopen_dashboard_tx, reopen_dashboard) = watch::channel(false);
    let (stop, requested) = watch::channel(false);
    let (complete, stopped) = watch::channel(false);
    (
        Publishers {
            telemetry: telemetry_tx,
            proxies: proxies_tx,
            connections: connections_tx,
            rules: rules_tx,
            profiles: profiles_tx,
            logs: logs_tx,
            settings: settings_tx,
            update: update_tx,
            capture: capture_tx,
            dns_stream: dns_stream_tx,
            stability: stability_tx,
            traffic_history: traffic_history_tx,
            node_geo: node_geo_tx,
            reopen_dashboard: reopen_dashboard_tx,
        },
        RuntimeHandle {
            commands,
            telemetry,
            proxies,
            connections,
            rules,
            profiles,
            logs,
            settings,
            update,
            capture,
            dns_stream,
            stability,
            traffic_history,
            node_geo,
            reopen_dashboard,
            stop,
            stopped,
        },
        receiver,
        StopSignal {
            requested,
            complete,
        },
    )
}

#[derive(Default)]
struct Aggregator {
    telemetry: TelemetrySnapshot,
    samples: VecDeque<TrafficSample>,
    connections: ConnectionSnapshot,
    logs: VecDeque<LogEntry>,
}

impl Aggregator {
    fn ingest(&mut self, traffic: TrafficSample, active: Vec<Connection>) {
        self.telemetry.revision += 1;
        self.telemetry.upload_total += traffic.upload;
        self.telemetry.download_total += traffic.download;
        self.telemetry.traffic = traffic.clone();
        self.samples.push_back(traffic);
        while self.samples.len() > TELEMETRY_CAPACITY {
            self.samples.pop_front();
        }
        self.telemetry.history = self.samples.iter().cloned().collect();
        self.set_connections(active);
    }

    fn set_connections(&mut self, active: Vec<Connection>) {
        let mut active = active;
        // The controller tracks sockets in a map and can return a different order.
        active.sort_unstable_by(|a, b| start_ms(b).cmp(&start_ms(a)).then_with(|| a.id.cmp(&b.id)));
        let observed_at_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|time| i64::try_from(time.as_millis()).ok())
            .unwrap_or_default();
        self.telemetry.active_connections = active.len();
        if self.connections.active == active {
            if self.connections.observed_at_ms / 1000 != observed_at_ms / 1000
                && active.iter().any(|connection| connection.started.is_some())
            {
                self.connections.observed_at_ms = observed_at_ms;
                self.connections.revision += 1;
            }
            return;
        }
        let ids: std::collections::HashSet<_> = active.iter().map(|c| c.id.as_str()).collect();
        self.connections.history.extend(
            self.connections
                .active
                .iter()
                .rev()
                .filter(|old| !ids.contains(old.id.as_str()))
                .cloned()
                .map(|mut closed| {
                    closed.ended_at_ms = Some(observed_at_ms);
                    closed
                }),
        );
        let excess = self
            .connections
            .history
            .len()
            .saturating_sub(CONNECTION_CAPACITY);
        self.connections.history.drain(..excess);
        let [by_process, by_domain, by_policy] = rank_connections(&active);
        self.connections.by_process = by_process;
        self.connections.by_domain = by_domain;
        self.connections.by_policy = by_policy;
        self.connections.active = active;
        self.connections.observed_at_ms = observed_at_ms;
        rebuild_request_catalog(&mut self.connections);
        self.connections.revision += 1;
    }

    fn clear_history(&mut self) {
        self.connections.history.clear();
        rebuild_request_catalog(&mut self.connections);
        self.connections.revision += 1;
    }

    fn disconnect(&mut self, id: Option<&str>) {
        let active = self
            .connections
            .active
            .iter()
            .filter(|c| id.is_some_and(|id| c.id != id))
            .cloned()
            .collect();
        self.set_connections(active);
    }

    fn log(&mut self, level: LogLevel, message: String) {
        let sequence = self.logs.back().map_or(1, |e| e.sequence + 1);
        self.logs.push_back(LogEntry {
            sequence,
            level,
            search_index: message.to_lowercase(),
            message,
        });
        while self.logs.len() > LOG_CAPACITY {
            self.logs.pop_front();
        }
    }
}

fn start_ms(connection: &Connection) -> Option<i64> {
    connection.started.as_ref().map(|started| started.unix_ms)
}

fn rebuild_request_catalog(snapshot: &mut ConnectionSnapshot) {
    let mut processes = BTreeMap::new();
    let mut domains = BTreeMap::new();
    let mut devices: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut recent = Vec::with_capacity(snapshot.active.len() + snapshot.history.len());
    for (closed, connections) in [(false, &snapshot.active), (true, &snapshot.history)] {
        for (index, connection) in connections.iter().enumerate() {
            for (facets, name) in [
                (&mut processes, connection.process.as_str()),
                (&mut domains, connection.host.as_str()),
            ] {
                let facet: &mut (usize, usize) = facets.entry(name).or_default();
                if closed {
                    facet.1 += 1;
                } else {
                    facet.0 += 1;
                }
            }
            let device_facet = devices.entry(connection.device_label()).or_default();
            if closed {
                device_facet.1 += 1;
            } else {
                device_facet.0 += 1;
            }
            let row = if closed {
                ConnectionRow::Closed(index)
            } else {
                ConnectionRow::Active(index)
            };
            recent.push((start_ms(connection), row));
        }
    }
    recent.sort_by_key(|(start, _)| std::cmp::Reverse(*start));
    snapshot.recent = recent.into_iter().map(|(_, row)| row).collect();
    let facets = |groups: BTreeMap<&str, (usize, usize)>| {
        let mut groups: Vec<_> = groups
            .into_iter()
            .map(|(name, (active, closed))| ConnectionFacet {
                name: name.to_owned(),
                active,
                closed,
            })
            .collect();
        groups.sort_by_key(|group| std::cmp::Reverse(group.active + group.closed));
        groups
    };
    let mut device_groups: Vec<_> = devices
        .into_iter()
        .map(|(name, (active, closed))| ConnectionFacet {
            name,
            active,
            closed,
        })
        .collect();
    device_groups.sort_by_key(|group| std::cmp::Reverse(group.active + group.closed));
    snapshot.processes = facets(processes);
    snapshot.domains = facets(domains);
    snapshot.devices = device_groups;
}

fn rank_connections(active: &[Connection]) -> [Vec<TrafficRank>; 3] {
    let mut groups: [BTreeMap<&str, TrafficRank>; 3] = Default::default();
    for connection in active {
        let policy = connection.chains.first().map_or("", String::as_str);
        let categories = [&*connection.process, &*connection.host, policy];
        for (ranking, key) in groups.iter_mut().zip(categories) {
            let item = ranking.entry(key).or_default();
            item.connections += 1;
            item.upload = item.upload.saturating_add(connection.upload);
            item.download = item.download.saturating_add(connection.download);
        }
    }
    groups.map(|group| {
        let mut entries: Vec<_> = group
            .into_iter()
            .map(|(name, mut entry)| {
                entry.name = name.to_owned();
                entry
            })
            .collect();
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.total()));
        entries
    })
}

fn next_demo_version() -> String {
    let mut parts = env!("CARGO_PKG_VERSION").split('.');
    match (
        parts.next().and_then(|v| v.parse::<u64>().ok()),
        parts.next().and_then(|v| v.parse::<u64>().ok()),
        parts
            .next()
            .and_then(|v| v.split('-').next())
            .and_then(|v| v.parse::<u64>().ok()),
    ) {
        (Some(major), Some(minor), Some(patch)) => format!("{major}.{minor}.{}", patch + 1),
        _ => "9.9.9".to_owned(),
    }
}

fn demo_release(version: &str) -> ReleaseInfo {
    let notes = "## Highlights\n- Automatic startup update prompt with Skip This Version & Restart & Update\n- macOS Notification Center & menu bar status indicator for ready updates\n- Background pre-download and instant Restart & Update".to_owned();
    let published_at = Some("2026-12-18".to_owned());
    ReleaseInfo {
        version: version.to_owned(),
        published_at: published_at.clone(),
        notes: notes.clone(),
        changelog: vec![ReleaseEntry {
            version: version.to_owned(),
            published_at,
            notes,
        }],
    }
}

fn mock_update_state(value: Option<&str>) -> AppUpdateState {
    let version = next_demo_version();
    match value.map(|v| v.trim().to_ascii_lowercase()).as_deref() {
        Some("available") => AppUpdateState::Available {
            release: demo_release(&version),
        },
        Some("downloading") => AppUpdateState::Downloading {
            release: demo_release(&version),
            downloaded: 48_600_000,
            total: Some(74_200_000),
        },
        Some("verifying") => AppUpdateState::Verifying {
            release: demo_release(&version),
        },
        Some("ready") => AppUpdateState::ReadyToInstall {
            release: demo_release(&version),
        },
        Some("checking") => AppUpdateState::Checking,
        _ => AppUpdateState::OfflineDemo,
    }
}

fn mock_update_state_from_env() -> AppUpdateState {
    let value = std::env::var("VELA_MOCK_UPDATE").ok();
    mock_update_state(value.as_deref())
}

async fn run_mock(
    stress: bool,
    mock_update: AppUpdateState,
    tx: Publishers,
    mut commands: mpsc::Receiver<RuntimeCommand>,
    mut stop: StopSignal,
) {
    let mut settings = SettingsSnapshot {
        mock: true,
        connected: true,
        system_proxy: std::env::var("VELA_MOCK_PROTECTED").as_deref() == Ok("1"),
        managed_core: true,
        managed_tun_available: cfg!(target_os = "macos"),
        enhanced_service: if cfg!(target_os = "macos") {
            EnhancedServiceInfo {
                state: EnhancedServiceState::Ready,
                installed_version: Some("2.8.2".into()),
                bundled_version: Some("2.8.2".into()),
                core_outdated: false,
                can_install: true,
                can_uninstall: true,
            }
        } else {
            EnhancedServiceInfo::default()
        },
        network_env: NetworkEnvironment {
            service: Some("Wi-Fi".into()),
            interface: Some("en0".into()),
            ssid: Some("Vela-Office".into()),
            gateway: Some("192.168.10.1".into()),
            is_wifi: true,
            ssid_redacted: false,
        },
        core_version: if stress {
            "Concord 0.1.1 · Mock stress".into()
        } else {
            "Concord 0.1.1 · Mock".into()
        },
        core_warnings: if std::env::var("VELA_MOCK_CORE_WARN").as_deref() == Ok("1") {
            vec![CoreWarning {
                level: "warning".into(),
                code: "proxy_quarantined".into(),
                path: "proxies.Legacy-Broken-01".into(),
                message: "Legacy-Broken-01: unsupported cipher option; node isolated while profile stays active".into(),
                subject_name: Some("Legacy-Broken-01".into()),
            }]
        } else {
            Vec::new()
        },
        route_modules: vec![
            RouteModule {
                id: "demo-surge-adblock".into(),
                name: "Surge Ad-Filter".into(),
                description: "Blocks common ad & telemetry domains via native .sgmodule rules"
                    .into(),
                format: RouteModuleFormat::Sgmodule,
                source: Some("https://modules.example.test/ad-filter.sgmodule".into()),
                file_name: "demo-surge-adblock.sgmodule".into(),
                enabled: true,
                updated_at: 1_798_400_000,
            },
            RouteModule {
                id: "demo-loon-rewrite".into(),
                name: "Loon URL Rewrite".into(),
                description: "Redirects legacy mobile links to desktop URLs".into(),
                format: RouteModuleFormat::Loon,
                source: Some("https://modules.example.test/mobile-redirect.plugin".into()),
                file_name: "demo-loon-rewrite.plugin".into(),
                enabled: false,
                updated_at: 1_798_390_000,
            },
        ],
        ..Default::default()
    };
    let mock_plugin_dir = std::env::temp_dir().join("vela-mock-plugins");
    let demo_proto_dir = mock_plugin_dir.join("demo_protos");
    let _ = std::fs::create_dir_all(&demo_proto_dir);
    let _ = std::fs::write(
        demo_proto_dir.join("user.proto"),
        r#"syntax = "proto3";
package user.v1;

service UserService {
  rpc GetProfile (GetProfileRequest) returns (GetProfileResponse);
  rpc UpdateQuota (UpdateQuotaRequest) returns (GetProfileResponse);
}

message GetProfileRequest {
  string uid = 1;
  bool include_entitlements = 2;
}

message UpdateQuotaRequest {
  string uid = 1;
  int64 quota = 2;
}

message GetProfileResponse {
  string uid = 1;
  string tier = 2;
  bool is_vip = 3;
  int64 quota = 4;
}
"#,
    );
    let demo_plugins = Arc::new(PluginRegistry::new(mock_plugin_dir));
    let _ = demo_plugins.save_protobuf_config(ProtobufConfig {
        include_dirs: vec![demo_proto_dir.to_string_lossy().into_owned()],
        files: Vec::new(),
        mappings: vec![ProtobufEndpointMapping {
            id: "user-profile-rpc".into(),
            matcher: TrafficMatcher {
                url: Some("*/user.v1.UserService/GetProfile*".into()),
                method: MethodFilter::Single("POST".into()),
                ..Default::default()
            },
            request_type: Some("user.v1.GetProfileRequest".into()),
            response_type: Some("user.v1.GetProfileResponse".into()),
        }],
    });
    let _ = demo_plugins.rules.apply_yaml(
        r#"version: 1
name: checkout-debug
description: Canary header injection + Protobuf VIP patch
enabled: true
priority: 10
rules:
  - id: canary-header
    match:
      method: POST
      url: "/^https://rpc\\.example\\.test/user\\.v1\\.UserService/"
    request:
      set_headers:
        X-Canary: "1"
  - id: patch-vip-proto
    match:
      url: "*/user.v1.UserService/GetProfile"
      status: "200"
    response:
      json_patch:
        isVip: true
        quota: 9999
"#,
        true,
        Some(1800),
    );
    settings.plugins = demo_plugins.snapshot();
    tx.settings.send_replace(Arc::new(settings.clone()));
    let mut proxies = MockSource::proxies();
    let mut source = MockSource::default();
    let mut state = Aggregator::default();
    if stress {
        seed_pressure_fixture(&mut state, &mut proxies, &mut source);
        tx.connections
            .send_replace(Arc::new(state.connections.clone()));
    }
    tx.proxies.send_replace(Arc::new(proxies.clone()));
    tx.profiles.send_replace(Arc::new(ProfileSnapshot {
        profiles: vec![Profile {
            id: "demo".into(),
            name: "Vela Demo".into(),
            source: "mock".into(),
            subscription: Some(SubscriptionUsage {
                upload: 18 * 1024 * 1024 * 1024,
                download: 124 * 1024 * 1024 * 1024,
                total: Some(300 * 1024 * 1024 * 1024),
                expires_at: Some(1_799_539_200),
            }),
            refreshable: true,
        }],
        selected: Some("demo".into()),
    }));
    let demo_rules = vec![
        Rule {
            kind: "DOMAIN-SUFFIX".into(),
            payload: "github.com".into(),
            policy: "Proxy".into(),
            disabled: false,
        },
        Rule {
            kind: "MATCH".into(),
            payload: String::new(),
            policy: "DIRECT".into(),
            disabled: false,
        },
    ];
    tx.rules.send_replace(Arc::new(RuleSnapshot {
        rules: demo_rules.clone(),
        imported_count: 0,
    }));
    let mut demo_capture = capture::demo_snapshot(None, demo_plugins.rule_pack_summaries());
    tx.capture.send_replace(Arc::new(demo_capture.clone()));
    let mut demo_dns = observability::demo_dns_stream();
    tx.dns_stream.send_replace(Arc::new(demo_dns.clone()));
    let demo_stability = observability::demo_stability();
    tx.stability.send_replace(Arc::new(demo_stability));
    tx.traffic_history
        .send_replace(Arc::new(observability::demo_traffic_history()));
    tx.node_geo
        .send_replace(Arc::new(node_geo::demo_node_geo()));
    let mut demo_documents = ProfileDocuments {
        base: vela_config::DIRECT_PROFILE.into(),
        ..Default::default()
    };
    let mut telemetry_tick = tokio::time::interval(Duration::from_secs(1));
    let mut log_tick = tokio::time::interval(Duration::from_millis(100));
    telemetry_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    log_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut logs_dirty = stress;
    loop {
        tokio::select! {
            _ = stop.requested.changed() => { let _ = stop.complete.send(true); break; }
            _ = telemetry_tick.tick() => {
                let (traffic, mut connections) = source.sample();
                for (i, conn) in connections.iter_mut().enumerate() {
                    if i % 4 == 0 {
                        conn.source = Some(std::net::SocketAddr::from(([192, 168, 1, 42], 51000 + i as u16)));
                    }
                }
                let previous_revision = state.connections.revision;
                state.ingest(traffic, connections);
                state.telemetry.memory = 48 * 1024 * 1024;
                tx.telemetry.send_replace(Arc::new(state.telemetry.clone()));
                if previous_revision != state.connections.revision {
                    tx.connections.send_replace(Arc::new(state.connections.clone()));
                }
                let revision = state.telemetry.revision;
                let level = match revision % 8 {
                    0 => LogLevel::Warning,
                    1..=3 => LogLevel::Debug,
                    _ => LogLevel::Info,
                };
                state.log(level, format!("mock sample {revision}"));
                logs_dirty = true;
            }
            _ = log_tick.tick(), if logs_dirty => {
                tx.logs.send_replace(Arc::new(LogSnapshot { entries: state.logs.iter().cloned().collect() }));
                logs_dirty = false;
            }
            command = commands.recv() => {
                let Some(command) = command else { break };
                let command = match command {
                    RuntimeCommand::Action(command) => command,
                    RuntimeCommand::OpenProfile { id, reply } => {
                        let documents = demo_documents.clone();
                        let result = live::disk(move || Ok(editor::populate_preview(
                            editor::demo_workspace(id, documents)?, serde_json::json!({}),
                        ))).await;
                        let _ = reply.send(result);
                        continue;
                    }
                    RuntimeCommand::SaveProfile { edit, reply } => {
                        let documents = demo_documents.clone();
                        let result = live::disk(move || {
                            let mut workspace = editor::demo_workspace(edit.id.clone(), documents)?;
                            editor::apply_draft(&mut workspace, &edit)?;
                            Ok(match editor::compile(&workspace, serde_json::json!({})) {
                                Ok(compiled) => (Some(workspace.documents), ProfileSave {
                                    effective: Some(compiled.preview),
                                    effective_hosts: Some(compiled.hosts),
                                    diagnostics: compiled.diagnostics,
                                    ..Default::default()
                                }),
                                Err(diagnostics) => (None, editor::rejected(diagnostics)),
                            })
                        }).await;
                        let _ = reply.send(result.map(|(documents, result)| {
                            if let Some(documents) = documents { demo_documents = documents; }
                            result
                        }));
                        continue;
                    }
                    RuntimeCommand::ImportVerge { reply, .. } => {
                        let _ = reply.send(Err(VelaError::Unavailable(
                            "Clash Verge Rev import requires a Vela data folder".into(),
                        )));
                        continue;
                    }
                    RuntimeCommand::Providers { kind, reply, .. } => {
                        let _ = reply.send(Ok(rule_tools::mock_providers(kind)));
                        continue;
                    }
                    RuntimeCommand::PreviewRule { target, reply } => {
                        let rules = tx.rules.borrow().clone();
                        let providers = rule_tools::mock_providers(ProviderKind::Rules);
                        let _ = reply.send(rule_tools::preview(&target, &rules.rules, &providers));
                        continue;
                    }
                    RuntimeCommand::CheckEgress(reply) => {
                        let _ = reply.send(Ok(egress::demo()));
                        continue;
                    }
                    RuntimeCommand::CheckProxyEgress { proxy, reply } => {
                        let _ = reply.send(Ok(egress::demo_for_proxy(proxy)));
                        continue;
                    }
                    RuntimeCommand::ProbeEndpoint { target, reply } => {
                        let _ = reply.send(egress::demo_probe(&target));
                        continue;
                    }
                    RuntimeCommand::AddQuickRule { rule, reply } => {
                        match tools::parse_rules_source(&rule) {
                            Ok(lines) => {
                                let mut current = tx.rules.borrow().rules.clone();
                                for line in &lines {
                                    current.insert(0, tools::rule_from_line(line));
                                }
                                let imported = tx.rules.borrow().imported_count + lines.len();
                                tx.rules.send_replace(Arc::new(RuleSnapshot {
                                    rules: current,
                                    imported_count: imported,
                                }));
                                let _ = reply.send(Ok(imported));
                            }
                            Err(err) => {
                                let _ = reply.send(Err(err));
                            }
                        }
                        continue;
                    }
                    RuntimeCommand::UpdateCaptureConfig { config, reply } => {
                        demo_capture =
                            capture::demo_snapshot(Some(config), demo_plugins.rule_pack_summaries());
                        tx.capture.send_replace(Arc::new(demo_capture.clone()));
                        let _ = reply.send(Ok(()));
                        continue;
                    }
                    RuntimeCommand::ReplayCapture { exchange, reply } => {
                        let mut replayed = *exchange;
                        demo_capture.total_captured += 1;
                        replayed.id = demo_capture.total_captured;
                        replayed.note = Some("Replayed (offline demo)".into());
                        demo_capture.exchanges.insert(0, replayed.clone());
                        tx.capture.send_replace(Arc::new(demo_capture.clone()));
                        let _ = reply.send(Ok(replayed));
                        continue;
                    }
                    RuntimeCommand::ComposeCapture { request, reply } => {
                        let req = *request;
                        demo_capture.total_captured += 1;
                        let url = req.url.trim().to_owned();
                        let scheme = if url.starts_with("https://") {
                            "https"
                        } else {
                            "http"
                        };
                        let without_scheme = url
                            .strip_prefix("https://")
                            .or_else(|| url.strip_prefix("http://"))
                            .unwrap_or(&url);
                        let (host, path) = match without_scheme.find('/') {
                            Some(idx) => (
                                without_scheme[..idx].to_owned(),
                                without_scheme[idx..].to_owned(),
                            ),
                            None => (without_scheme.to_owned(), "/".into()),
                        };
                        let composed = CapturedExchange {
                            id: demo_capture.total_captured,
                            started_at_ms: 1_765_000_140_000,
                            local_time: "10:42:38".into(),
                            client_ip: "127.0.0.1".into(),
                            client_process: Some("Vela Composer".into()),
                            method: req.method.to_ascii_uppercase(),
                            scheme: scheme.into(),
                            host,
                            path,
                            url,
                            status: Some(200),
                            elapsed_ms: 42,
                            request_headers: req.headers,
                            response_headers: vec![CaptureHeader {
                                name: "content-type".into(),
                                value: "application/json; charset=utf-8".into(),
                            }],
                            request_bytes: req.body.len(),
                            request_body: req.body,
                            response_body: r#"{"ok":true,"demo":true,"composed":true}"#.into(),
                            response_bytes: 38,
                            action: CaptureAction::Mitm,
                            stream_kind: StreamKind::None,
                            frames: Vec::new(),
                            response_image_base64: None,
                            note: Some("Composed (offline demo)".into()),
                            ..CapturedExchange::default()
                        };
                        demo_capture.exchanges.insert(0, composed.clone());
                        tx.capture.send_replace(Arc::new(demo_capture.clone()));
                        let _ = reply.send(Ok(composed));
                        continue;
                    }
                    RuntimeCommand::InstallMacCa { reply } => {
                        let _ = reply.send(Ok("Demo mode: macOS Root CA trust simulated.".into()));
                        continue;
                    }
                    RuntimeCommand::InstallSimulatorCa { udid, reply } => {
                        let label = udid.unwrap_or_else(|| "iPhone 16 Pro (Demo)".into());
                        let _ = reply.send(Ok(format!(
                            "Demo mode: Vela Root CA installed to simulator {label}."
                        )));
                        continue;
                    }
                    RuntimeCommand::ListBootedSimulators { reply } => {
                        tokio::spawn(async move {
                            let _ = reply.send(capture::list_booted_simulators().await);
                        });
                        continue;
                    }
                    RuntimeCommand::ResolveBreakpoint { id, reply, .. } => {
                        demo_capture.pending_breakpoints.retain(|bp| bp.id != id);
                        tx.capture.send_replace(Arc::new(demo_capture.clone()));
                        let _ = reply.send(Ok(()));
                        continue;
                    }
                    RuntimeCommand::ImportHar { path, reply } => {
                        let raw = std::fs::read_to_string(&path)
                            .map_err(|e| VelaError::Io(e.kind().to_string()));
                        let result = raw.and_then(|text| import_har(&text)).map(|items| {
                            let count = items.len();
                            for mut ex in items.into_iter().rev() {
                                demo_capture.total_captured += 1;
                                ex.id = demo_capture.total_captured;
                                demo_capture.exchanges.insert(0, ex);
                            }
                            tx.capture.send_replace(Arc::new(demo_capture.clone()));
                            count
                        });
                        let _ = reply.send(result);
                        continue;
                    }
                    RuntimeCommand::ExportRuleBundle { path, bundle, reply } => {
                        let content = serde_json::to_string_pretty(&bundle)
                            .unwrap_or_else(|_| "{}".into());
                        tokio::spawn(async move {
                            let _ = reply.send(tools::export_text(path, content).await);
                        });
                        continue;
                    }
                    RuntimeCommand::ImportRuleBundle { path, reply } => {
                        let result = std::fs::read_to_string(&path)
                            .map_err(|e| VelaError::Io(e.kind().to_string()))
                            .and_then(|raw| {
                                serde_json::from_str::<CaptureRuleBundle>(&raw)
                                    .map_err(|e| VelaError::Configuration(e.to_string()))
                            });
                        let _ = reply.send(result);
                        continue;
                    }
                    RuntimeCommand::ClearCaptures => {
                        demo_capture.exchanges.clear();
                        tx.capture.send_replace(Arc::new(demo_capture.clone()));
                        continue;
                    }
                    RuntimeCommand::ClearDnsStream => {
                        demo_dns.events.clear();
                        tx.dns_stream.send_replace(Arc::new(demo_dns.clone()));
                        continue;
                    }
                    RuntimeCommand::ExportHar { path, exchanges, reply } => {
                        let content = export_har(&exchanges);
                        tokio::spawn(async move {
                            let _ = reply.send(tools::export_text(path, content).await);
                        });
                        continue;
                    }
                    RuntimeCommand::CheckAppUpdate => {
                        tx.update.send_replace(Arc::new(mock_update.clone()));
                        continue;
                    }
                    RuntimeCommand::DownloadAppUpdate { version } => {
                        let release = tx
                            .update
                            .borrow()
                            .release()
                            .filter(|r| r.version == version)
                            .cloned()
                            .unwrap_or_else(|| demo_release(&version));
                        tx.update
                            .send_replace(Arc::new(AppUpdateState::ReadyToInstall { release }));
                        continue;
                    }
                    RuntimeCommand::InstallAppUpdate { reply, .. } => {
                        let _ = reply.send(Err(VelaError::CommandUnavailable));
                        continue;
                    }
                    RuntimeCommand::QueryDns { name, kind, reply } => {
                        let res = tools::mock_query(&name, kind);
                        if let Ok(resp) = &res {
                            let answer = resp
                                .answers
                                .first()
                                .map_or_else(|| "—".into(), |a| a.data.clone());
                            demo_dns.events.insert(
                                0,
                                DnsQueryEvent {
                                    id: demo_dns.events.len() as u64 + 1,
                                    timestamp: "now".into(),
                                    domain: name,
                                    record_type: kind.name().into(),
                                    answer,
                                    upstream: "Mock DNS".into(),
                                    elapsed_ms: Some(12),
                                    cached: false,
                                },
                            );
                            tx.dns_stream.send_replace(Arc::new(demo_dns.clone()));
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::FlushResolver { reply, .. } => {
                        let _ = reply.send(Ok(()));
                        continue;
                    }
                    RuntimeCommand::ExportLogs { path, snapshot, filter, reply } => {
                        tokio::spawn(async move {
                            let _ = reply.send(tools::export_logs(path, snapshot, filter).await);
                        });
                        continue;
                    }
                    RuntimeCommand::ExportRules { path, rules, reply } => {
                        tokio::spawn(async move {
                            let _ = reply.send(tools::export_rules(path, rules).await);
                        });
                        continue;
                    }
                    RuntimeCommand::ExportProfile { path, reply, .. } => {
                        let content = vela_config::compose_documents(
                            "Vela Demo",
                            &demo_documents,
                            serde_json::json!({}),
                            &mut Vec::new(),
                        )
                        .and_then(vela_config::effective_preview)
                        .unwrap_or_else(|_| demo_documents.base.clone());
                        tokio::spawn(async move {
                            let _ = reply.send(tools::export_text(path, content).await);
                        });
                        continue;
                    }
                    RuntimeCommand::ExportText { path, content, reply } => {
                        tokio::spawn(async move {
                            let _ = reply.send(tools::export_text(path, content).await);
                        });
                        continue;
                    }
                    RuntimeCommand::ImportText { path, reply } => {
                        tokio::spawn(async move {
                            let _ = reply.send(tools::import_text(path).await);
                        });
                        continue;
                    }
                    RuntimeCommand::ImportRules { path, reply } => {
                        match tools::import_rules_file(path).await {
                            Ok(lines) => {
                                let count = lines.len();
                                let mut combined: Vec<Rule> =
                                    lines.iter().map(|line| tools::rule_from_line(line)).collect();
                                combined.extend(demo_rules.clone());
                                tx.rules.send_replace(Arc::new(RuleSnapshot {
                                    rules: combined,
                                    imported_count: count,
                                }));
                                let _ = reply.send(Ok(count));
                            }
                            Err(error) => {
                                let _ = reply.send(Err(error));
                            }
                        }
                        continue;
                    }
                    RuntimeCommand::ClearImportedRules { reply } => {
                        tx.rules.send_replace(Arc::new(RuleSnapshot {
                            rules: demo_rules.clone(),
                            imported_count: 0,
                        }));
                        let _ = reply.send(Ok(()));
                        continue;
                    }
                    RuntimeCommand::ResetProfileOverrides { reply, .. } => {
                        demo_documents.profile_merge.clear();
                        demo_documents.profile_script.clear();
                        tx.rules.send_replace(Arc::new(RuleSnapshot {
                            rules: demo_rules.clone(),
                            imported_count: 0,
                        }));
                        let _ = reply.send(Ok(()));
                        continue;
                    }
                    RuntimeCommand::SetPluginEnabled { id, enabled, reply } => {
                        let res = demo_plugins.set_enabled(&id, enabled);
                        if let Ok(snap) = &res {
                            settings.plugins = snap.clone();
                            tx.settings.send_replace(Arc::new(settings.clone()));
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::ReloadPlugins { reply } => {
                        demo_plugins.reload_all();
                        let snap = demo_plugins.snapshot();
                        settings.plugins = snap.clone();
                        tx.settings.send_replace(Arc::new(settings.clone()));
                        demo_capture.rule_packs = demo_plugins.rule_pack_summaries();
                        tx.capture.send_replace(Arc::new(demo_capture.clone()));
                        let _ = reply.send(snap);
                        continue;
                    }
                    RuntimeCommand::SaveProtobufYaml { raw_yaml, reply } => {
                        let res = demo_plugins.save_protobuf_yaml(&raw_yaml);
                        if let Ok(snap) = &res {
                            settings.plugins = snap.clone();
                            tx.settings.send_replace(Arc::new(settings.clone()));
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::SaveProtobufConfig { config, reply } => {
                        let res = demo_plugins.save_protobuf_config(config);
                        if let Ok(snap) = &res {
                            settings.plugins = snap.clone();
                            tx.settings.send_replace(Arc::new(settings.clone()));
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::ApplyRulePackYaml {
                        raw_yaml,
                        ephemeral,
                        ttl_secs,
                        reply,
                    } => {
                        let res = demo_plugins.rules.apply_yaml(&raw_yaml, ephemeral, ttl_secs);
                        demo_capture.rule_packs = demo_plugins.rule_pack_summaries();
                        tx.capture.send_replace(Arc::new(demo_capture.clone()));
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::SetRulePackEnabled {
                        name,
                        enabled,
                        reply,
                    } => {
                        let res = demo_plugins.rules.set_pack_enabled(&name, enabled);
                        demo_capture.rule_packs = demo_plugins.rule_pack_summaries();
                        tx.capture.send_replace(Arc::new(demo_capture.clone()));
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::RemoveRulePack { name, reply } => {
                        let res = demo_plugins.rules.remove_pack(&name);
                        demo_capture.rule_packs = demo_plugins.rule_pack_summaries();
                        tx.capture.send_replace(Arc::new(demo_capture.clone()));
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::ClearEphemeralRulePacks { reply } => {
                        let count = demo_plugins.rules.clear_ephemeral();
                        demo_capture.rule_packs = demo_plugins.rule_pack_summaries();
                        tx.capture.send_replace(Arc::new(demo_capture.clone()));
                        let _ = reply.send(count);
                        continue;
                    }
                    RuntimeCommand::TestRulePackYaml {
                        raw_yaml,
                        input,
                        reply,
                    } => {
                        let res = demo_plugins.test_rule_yaml(&raw_yaml, &input);
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::ReloadRulePacks { reply } => {
                        let res = demo_plugins.rules.reload_from_disk();
                        demo_capture.rule_packs = demo_plugins.rule_pack_summaries();
                        tx.capture.send_replace(Arc::new(demo_capture.clone()));
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::InstallExternalPlugin {
                        path,
                        symlink,
                        reply,
                    } => {
                        let res = demo_plugins.install_external_plugin(&path, symlink);
                        if let Ok((_, snap)) = &res {
                            settings.plugins = snap.clone();
                            tx.settings.send_replace(Arc::new(settings.clone()));
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::RemoveExternalPlugin { id, reply } => {
                        let res = demo_plugins.remove_external_plugin(&id);
                        if let Ok((_, snap)) = &res {
                            settings.plugins = snap.clone();
                            tx.settings.send_replace(Arc::new(settings.clone()));
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::TestExternalPlugin {
                        id,
                        method,
                        params,
                        reply,
                    } => {
                        let res = demo_plugins.test_external_plugin(&id, &method, params);
                        settings.plugins = demo_plugins.snapshot();
                        tx.settings.send_replace(Arc::new(settings.clone()));
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::ProtobufAddDir { dir, reply } => {
                        let res = demo_plugins.protobuf_add_dir(dir);
                        if let Ok(snap) = &res {
                            settings.plugins = snap.clone();
                            tx.settings.send_replace(Arc::new(settings.clone()));
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::ProtobufRemoveDir { dir, reply } => {
                        let res = demo_plugins.protobuf_remove_dir(&dir);
                        if let Ok(snap) = &res {
                            settings.plugins = snap.clone();
                            tx.settings.send_replace(Arc::new(settings.clone()));
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::ProtobufAddMapping { mapping, reply } => {
                        let res = demo_plugins.protobuf_add_mapping(mapping);
                        if let Ok(snap) = &res {
                            settings.plugins = snap.clone();
                            tx.settings.send_replace(Arc::new(settings.clone()));
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::ProtobufRemoveMapping { id, reply } => {
                        let res = demo_plugins.protobuf_remove_mapping(&id);
                        if let Ok(snap) = &res {
                            settings.plugins = snap.clone();
                            tx.settings.send_replace(Arc::new(settings.clone()));
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::InvokeGrpcClient { req, reply } => {
                        let endpoint = req.endpoint.trim().trim_end_matches('/').to_owned();
                        let service = req.service.trim().trim_start_matches('/').to_owned();
                        let method = req.method.trim().trim_start_matches('/').to_owned();
                        if endpoint.is_empty() || service.is_empty() || method.is_empty() {
                            let _ = reply.send(Err(VelaError::Configuration(
                                "gRPC endpoint, service, and method are required".into(),
                            )));
                            continue;
                        }
                        let scheme = if endpoint.starts_with("http://") {
                            "http"
                        } else {
                            "https"
                        };
                        let host = endpoint
                            .split_once("://")
                            .map_or(endpoint.as_str(), |(_, rest)| rest)
                            .split('/')
                            .next()
                            .unwrap_or("rpc.example.test")
                            .to_owned();
                        let full_path = format!("/{service}/{method}");
                        let url = format!("{endpoint}{full_path}");
                        demo_capture.total_captured += 1;
                        let req_json_val =
                            serde_json::from_str::<serde_json::Value>(req.body_json.trim())
                                .unwrap_or_else(|_| serde_json::json!({}));
                        let resp_json = serde_json::to_string_pretty(&serde_json::json!({
                            "ok": true,
                            "demo": true,
                            "service": service,
                            "method": method,
                            "echo": req_json_val,
                        }))
                        .unwrap_or_else(|_| "{}".into());
                        let mut req_headers = vec![
                            CaptureHeader {
                                name: "content-type".into(),
                                value: "application/grpc".into(),
                            },
                            CaptureHeader {
                                name: "te".into(),
                                value: "trailers".into(),
                            },
                        ];
                        req_headers.extend(req.headers);
                        let exchange = CapturedExchange {
                            id: demo_capture.total_captured,
                            started_at_ms: 1_765_000_145_000,
                            local_time: "10:42:43".into(),
                            client_ip: "127.0.0.1".into(),
                            client_process: Some("Vela gRPC Client".into()),
                            method: "POST".into(),
                            scheme: scheme.into(),
                            host,
                            path: full_path,
                            url,
                            status: Some(200),
                            elapsed_ms: 28,
                            request_headers: req_headers,
                            response_headers: vec![CaptureHeader {
                                name: "content-type".into(),
                                value: "application/grpc".into(),
                            }],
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
                            http_version: Some("HTTP/2".into()),
                            request_body: "<gRPC binary · 24 bytes>".into(),
                            response_body: "<gRPC binary · 64 bytes>".into(),
                            request_bytes: 24,
                            response_bytes: 64,
                            action: CaptureAction::Mitm,
                            protocol_tag: Some("gRPC".into()),
                            decoded_request_body: Some(if req.body_json.trim().is_empty() {
                                "{}".into()
                            } else {
                                req.body_json
                            }),
                            decoded_response_body: Some(resp_json),
                            note: Some("gRPC status 0 (offline demo)".into()),
                            ..CapturedExchange::default()
                        };
                        demo_capture.exchanges.insert(0, exchange.clone());
                        tx.capture.send_replace(Arc::new(demo_capture.clone()));
                        let _ = reply.send(Ok(exchange));
                        continue;
                    }
                    RuntimeCommand::ListGrpcMethods { reply } => {
                        let loaded = demo_plugins.list_grpc_methods();
                        let methods = if loaded.is_empty() {
                            demo_grpc_methods()
                        } else {
                            loaded
                        };
                        let _ = reply.send(methods);
                        continue;
                    }
                    RuntimeCommand::ExportSession {
                        path,
                        exchanges,
                        reply,
                    } => {
                        let content = export_session(&exchanges);
                        tokio::spawn(async move {
                            let _ = reply.send(tools::export_text(path, content).await);
                        });
                        continue;
                    }
                    RuntimeCommand::ImportSession { path, reply } => {
                        let res = std::fs::read_to_string(&path)
                            .map_err(|e| VelaError::Io(e.kind().to_string()))
                            .and_then(|raw| import_session(&raw))
                            .map(|items| {
                                let count = items.len();
                                for mut ex in items.into_iter().rev() {
                                    demo_capture.total_captured += 1;
                                    ex.id = demo_capture.total_captured;
                                    demo_capture.exchanges.insert(0, ex);
                                }
                                tx.capture.send_replace(Arc::new(demo_capture.clone()));
                                count
                            });
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::InstallOfficialPlugin { name, reply } => {
                        let res = demo_plugins.install_official_plugin(&name);
                        if let Ok((_, snap)) = &res {
                            settings.plugins = snap.clone();
                            tx.settings.send_replace(Arc::new(settings.clone()));
                        }
                        let _ = reply.send(res);
                        continue;
                    }
                    RuntimeCommand::ProtobufDecodeSample {
                        message_type,
                        raw,
                        reply,
                    } => {
                        let res = demo_plugins
                            .protobuf_decode_sample(message_type.as_deref(), &raw)
                            .map(|decoded| {
                                serde_json::json!({
                                    "protocol": decoded.protocol,
                                    "message_type": decoded.message_type,
                                    "grpc_framed": decoded.grpc_framed,
                                    "grpc_compressed": decoded.grpc_compressed,
                                    "schema_resolved": decoded.schema_resolved,
                                    "json": decoded.json,
                                    "pretty_text": decoded.pretty_text,
                                })
                            });
                        let _ = reply.send(res);
                        continue;
                    }
                };
                match command {
                    AppCommand::SetMode(mode) => settings.mode = mode,
                    AppCommand::SetSystemProxy(enabled) => settings.system_proxy = enabled,
                    AppCommand::SetTun(enabled) => settings.tun = enabled,
                    AppCommand::UpdateDesktop(setting) => settings.desktop.set(setting),
                    AppCommand::UpdateProxyBypass(bypass) => settings.proxy_bypass = bypass,
                    AppCommand::UpdateNetworkAutomation(automation) => {
                        settings.network_automation = automation;
                        if let Some(rule) = settings
                            .network_automation
                            .first_match(&settings.network_env)
                            .cloned()
                        {
                            settings.active_automation_rule = Some(if rule.name.trim().is_empty() {
                                rule.pattern
                            } else {
                                rule.name
                            });
                            if let Some(mode) = rule.mode {
                                settings.mode = mode;
                            }
                            if let Some(proxy_enabled) = rule.system_proxy {
                                settings.system_proxy = proxy_enabled;
                            }
                        } else {
                            settings.active_automation_rule = None;
                        }
                    }
                    AppCommand::ReinstallService => {
                        settings.enhanced_service.state = EnhancedServiceState::Ready;
                        settings.enhanced_service.installed_version =
                            settings.enhanced_service.bundled_version.clone();
                        settings.enhanced_service.core_outdated = false;
                        settings.managed_tun_available = true;
                    }
                    AppCommand::UninstallService => {
                        settings.tun = false;
                        settings.enhanced_service.state = EnhancedServiceState::NotInstalled;
                        settings.enhanced_service.installed_version = None;
                        settings.enhanced_service.core_outdated = false;
                    }
                    AppCommand::UseCustomCore(path) => settings.core_preference.custom = Some(path),
                    AppCommand::ResetBundledCore => {
                        settings.core_preference.custom = None;
                        settings.core_version = "Concord 0.1.1 · Mock".into();
                    }
                    AppCommand::ImportRouteModule { source, name } => {
                        let format = RouteModuleFormat::detect(&source, &source);
                        let label = if name.trim().is_empty() {
                            format!("{} Module", format.label())
                        } else {
                            name.trim().to_owned()
                        };
                        let id = format!("mock-mod-{}", settings.route_modules.len() + 1);
                        settings.route_modules.push(RouteModule {
                            id: id.clone(),
                            name: label,
                            description: "Imported module (demo)".into(),
                            format,
                            source: Some(source),
                            file_name: format!("{id}.{}", format.extension()),
                            enabled: true,
                            updated_at: 1_798_430_000,
                        });
                    }
                    AppCommand::ToggleRouteModule { id, enabled } => {
                        if let Some(m) = settings.route_modules.iter_mut().find(|m| m.id == id) {
                            m.enabled = enabled;
                        }
                    }
                    AppCommand::RemoveRouteModule { id } => {
                        settings.route_modules.retain(|m| m.id != id);
                    }
                    AppCommand::DismissCoreWarnings => {
                        settings.core_warnings.clear();
                    }
                    AppCommand::SetLoginItem(enabled) => {
                        settings.login_item = if enabled { LoginItemStatus::Enabled } else { LoginItemStatus::Disabled };
                    }
                    AppCommand::OpenLoginItemsSettings => {}
                    AppCommand::SetLanSharing(enabled) => {
                        settings.lan_proxy = enabled.then(lan::demo).transpose().unwrap_or_default();
                    }
                    AppCommand::SelectProxy { group, node } => {
                        if let Some(g) = proxies.groups.iter_mut().find(|g| g.name == group)
                            && g.nodes.iter().any(|n| n.name == node) { g.selected = node; }
                        tx.proxies.send_replace(Arc::new(proxies.clone()));
                    }
                    AppCommand::TestDelay { name } => {
                        for g in &mut proxies.groups {
                            for n in &mut g.nodes {
                                if n.name == name { n.delay_ms = Some(42); }
                            }
                        }
                        tx.proxies.send_replace(Arc::new(proxies.clone()));
                    }
                    AppCommand::TestAllDelays => {
                        tx.proxies.send_replace(Arc::new(proxies.clone()));
                    }
                    AppCommand::ImportProfile { .. } | AppCommand::ActivateProfile { .. }
                        | AppCommand::RefreshProfile { .. } | AppCommand::RenameProfile { .. }
                        | AppCommand::RemoveProfile { .. }
                        | AppCommand::StartCore | AppCommand::StopCore | AppCommand::OpenDataDirectory => {
                        settings.error = Some("unavailable_in_mock".into());
                        tx.settings.send_replace(Arc::new(settings.clone()));
                        continue;
                    }
                    AppCommand::ClearLogs => { state.logs.clear(); logs_dirty = true; }
                    AppCommand::ClearHistory => {
                        state.clear_history();
                        tx.connections.send_replace(Arc::new(state.connections.clone()));
                    }
                    AppCommand::Disconnect { id } => {
                        state.disconnect(Some(&id));
                        tx.connections.send_replace(Arc::new(state.connections.clone()));
                    }
                    AppCommand::DisconnectAll => {
                        state.disconnect(None);
                        tx.connections.send_replace(Arc::new(state.connections.clone()));
                    }
                    AppCommand::DismissError => {}
                    AppCommand::Refresh => {}
                    AppCommand::RememberDashboard(_) => {}
                }
                settings.error = None;
                tx.settings.send_if_modified(|value| {
                    if **value == settings { false } else { *value = Arc::new(settings.clone()); true }
                });
            }
        }
    }
}

fn demo_grpc_methods() -> Vec<ProtoMethodInfo> {
    vec![
        ProtoMethodInfo {
            service: "user.v1.UserService".into(),
            method: "GetProfile".into(),
            full_path: "/user.v1.UserService/GetProfile".into(),
            input_type: "user.v1.GetProfileRequest".into(),
            output_type: "user.v1.GetProfileResponse".into(),
            sample_request_json: "{\n  \"userId\": \"u_9842\",\n  \"includeRoles\": true\n}".into(),
        },
        ProtoMethodInfo {
            service: "order.v1.OrderService".into(),
            method: "CreateOrder".into(),
            full_path: "/order.v1.OrderService/CreateOrder".into(),
            input_type: "order.v1.CreateOrderRequest".into(),
            output_type: "order.v1.CreateOrderResponse".into(),
            sample_request_json:
                "{\n  \"customerId\": \"cust_42\",\n  \"sku\": \"vela-pro\",\n  \"quantity\": 1\n}"
                    .into(),
        },
    ]
}

fn seed_pressure_fixture(
    state: &mut Aggregator,
    proxies: &mut ProxySnapshot,
    source: &mut MockSource,
) {
    let (_, samples) = source.sample();
    let connections = (0..10_000)
        .zip(samples.iter().cycle())
        .map(|(index, sample)| {
            let mut connection = sample.clone();
            connection.id = format!("stress-{index}");
            connection.host = format!("host-{index}.example.test");
            connection.rule_payload = connection.host.clone();
            connection.search_index = (&connection).into();
            connection
        })
        .collect();
    state.set_connections(connections);
    state.set_connections(Vec::new());
    for index in 0..LOG_CAPACITY {
        state.log(
            LogLevel::Info,
            format!("offline pressure fixture event {index}"),
        );
    }
    if let Some(group) = proxies.groups.first_mut() {
        group.nodes.extend(
            (0..200_usize.saturating_sub(group.nodes.len())).map(|index| ProxyNode {
                name: format!("Test node {:03}", index + 1),
                protocol: "Shadowsocks".into(),
                delay_ms: Some(30 + (index as u32 * 17) % 525),
                dialer_proxy: None,
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregation_bounds_memory_and_only_revises_changed_connections() {
        let mut state = Aggregator::default();
        let c = Connection {
            id: "one".into(),
            host: "example.com".into(),
            download: 12,
            ..Default::default()
        };
        state.ingest(TrafficSample::default(), vec![c.clone()]);
        state.ingest(TrafficSample::default(), vec![c]);
        assert_eq!(state.connections.revision, 1);
        assert_eq!(state.connections.by_domain[0].name, "example.com");
        assert_eq!(state.connections.by_domain[0].total(), 12);
        for _ in 0..350 {
            state.ingest(TrafficSample::default(), vec![]);
        }
        assert_eq!(state.telemetry.history.len(), TELEMETRY_CAPACITY);
        assert_eq!(state.connections.history.len(), 1);
        assert_eq!(state.connections.recent, [ConnectionRow::Closed(0)]);
        let closed = state.connections.recent[0].get(&state.connections);
        assert!(closed.is_some_and(|connection| connection.ended_at_ms.is_some()));
        state.clear_history();
        assert!(state.connections.recent.is_empty());
        assert!(state.connections.processes.is_empty());
        assert!(state.connections.domains.is_empty());
        for _ in 0..5_010 {
            state.log(LogLevel::Info, "sample".into());
        }
        assert_eq!(state.logs.len(), LOG_CAPACITY);
    }

    #[test]
    fn mock_is_offline_and_commands_return_updated_snapshots() -> Result<(), VelaError> {
        let engine = RuntimeEngine::start(true)?;
        let mut settings = engine.handle.settings.clone();
        engine
            .handle
            .send(AppCommand::SetMode(OutboundMode::Global))?;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| VelaError::Io(e.to_string()))?;
        rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), async {
                while settings.borrow().mode != OutboundMode::Global {
                    settings.changed().await?;
                }
                Ok::<_, watch::error::RecvError>(())
            })
            .await
            .map_err(|e| VelaError::Io(e.to_string()))?
            .map_err(|e| VelaError::Io(e.to_string()))
        })?;
        assert!(settings.borrow().mock);
        assert!(settings.borrow().connected);
        assert!(!settings.borrow().system_proxy);
        let mut update = engine.handle.update.clone();
        engine.handle.trigger_update_check();
        rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(3), async {
                while *update.borrow() != Arc::new(AppUpdateState::OfflineDemo) {
                    update.changed().await?;
                }
                Ok::<_, watch::error::RecvError>(())
            })
            .await
            .map_err(|e| VelaError::Io(e.to_string()))?
            .map_err(|e| VelaError::Io(e.to_string()))
        })?;
        assert_eq!(*update.borrow(), Arc::new(AppUpdateState::OfflineDemo));
        Ok(())
    }

    #[test]
    fn mock_update_state_parses_all_deterministic_variants() {
        let expected = next_demo_version();
        assert_ne!(expected, env!("CARGO_PKG_VERSION"));
        assert_eq!(mock_update_state(None), AppUpdateState::OfflineDemo);
        assert_eq!(
            mock_update_state(Some("unknown")),
            AppUpdateState::OfflineDemo
        );
        assert_eq!(
            mock_update_state(Some("checking")),
            AppUpdateState::Checking
        );
        assert!(matches!(
            mock_update_state(Some("available")),
            AppUpdateState::Available { ref release } if release.version == expected
        ));
        assert!(matches!(
            mock_update_state(Some("downloading")),
            AppUpdateState::Downloading {
                ref release,
                downloaded: 48_600_000,
                total: Some(74_200_000),
            } if release.version == expected
        ));
        assert!(matches!(
            mock_update_state(Some("verifying")),
            AppUpdateState::Verifying { ref release } if release.version == expected
        ));
        assert!(matches!(
            mock_update_state(Some("ready")),
            AppUpdateState::ReadyToInstall { ref release } if release.version == expected
        ));
    }
}
