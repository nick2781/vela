//! Pure contracts shared by the async engine and the desktop. No OS or UI types.
mod capture;
mod connection_details;
mod connection_search;
mod core;
pub mod decoders;
mod desktop;
mod network;
mod network_tools;
mod observability;
mod plugin;
mod profile_editor;
mod rules;
pub mod toolbox;
pub use capture::*;
pub use connection_details::{ConnectionFacet, ConnectionProtocol, ConnectionRow, ConnectionStart};
pub use connection_search::{ConnectionQuery, ConnectionSearch};
pub use core::*;
pub use decoders::*;
pub use desktop::*;
pub use network::*;
pub use network_tools::*;
pub use observability::*;
pub use plugin::*;
pub use profile_editor::*;
pub use rules::*;
use serde::{Deserialize, Serialize};
pub use toolbox::*;

pub const TELEMETRY_CAPACITY: usize = 300;
pub const CONNECTION_CAPACITY: usize = 2_000;
pub const LOG_CAPACITY: usize = 5_000;
pub const USER_AGENT: &str = concat!("Vela/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, thiserror::Error)]
pub enum VelaError {
    #[error("command queue is full or closed")]
    CommandUnavailable,
    #[error("invalid configuration: {0}")]
    Configuration(String),
    #[error("operation unavailable: {0}")]
    Unavailable(String),
    #[error("I/O operation failed: {0}")]
    Io(String),
    #[error("controller request failed ({status})")]
    Controller { status: u16 },
    #[error("subscription server returned HTTP {status}")]
    SubscriptionHttp { status: u16 },
    #[error("controller transport failed")]
    Transport,
    #[error("invalid controller response")]
    Response,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OutboundMode {
    Direct,
    #[default]
    Rule,
    Global,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TrafficSample {
    pub upload: u64,
    pub download: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TelemetrySnapshot {
    pub revision: u64,
    pub traffic: TrafficSample,
    pub upload_total: u64,
    pub download_total: u64,
    pub memory: u64,
    pub active_connections: usize,
    pub history: Vec<TrafficSample>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProxyNode {
    pub name: String,
    pub protocol: String,
    pub delay_ms: Option<u32>,
    /// Optional upstream transit/relay proxy (`dialer-proxy`) chained before this node.
    pub dialer_proxy: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProxyGroup {
    pub name: String,
    pub kind: String,
    pub selected: String,
    pub nodes: Vec<ProxyNode>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProxySnapshot {
    pub groups: Vec<ProxyGroup>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Connection {
    pub id: String,
    pub host: String,
    pub port: u16,
    pub network: String,
    pub inbound: String,
    pub process: String,
    pub process_path: String,
    pub source: Option<std::net::SocketAddr>,
    pub destination_ip: Option<std::net::IpAddr>,
    pub remote: String,
    pub started: Option<ConnectionStart>,
    pub ended_at_ms: Option<i64>,
    pub rule: String,
    pub rule_payload: String,
    /// Policy group first, final outbound last.
    pub chains: Vec<String>,
    pub upload: u64,
    pub download: u64,
    /// Prepared on Tokio workers, never rebuilt for each UI row.
    pub search_index: ConnectionSearch,
}

impl Connection {
    pub fn address(&self) -> String {
        let (host, port) = (&self.host, self.port);
        if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        }
    }

    pub fn device_label(&self) -> String {
        match self.source.map(|addr| addr.ip()) {
            Some(ip) if ip.is_loopback() => "This Mac".into(),
            Some(ip) => ip.to_string(),
            None => "This Mac".into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConnectionSnapshot {
    pub revision: u64,
    pub observed_at_ms: i64,
    pub active: Vec<Connection>,
    pub history: Vec<Connection>,
    /// Row references for the request viewer, newest connection first.
    pub recent: Vec<ConnectionRow>,
    pub processes: Vec<ConnectionFacet>,
    pub domains: Vec<ConnectionFacet>,
    pub devices: Vec<ConnectionFacet>,
    pub by_process: Vec<TrafficRank>,
    pub by_domain: Vec<TrafficRank>,
    pub by_policy: Vec<TrafficRank>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficRank {
    pub name: String,
    pub connections: usize,
    pub upload: u64,
    pub download: u64,
}

impl TrafficRank {
    pub fn total(&self) -> u64 {
        self.upload.saturating_add(self.download)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rule {
    pub kind: String,
    pub payload: String,
    pub policy: String,
    pub disabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RuleSnapshot {
    pub rules: Vec<Rule>,
    pub imported_count: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RulePreview {
    pub matched: Option<Rule>,
    pub unresolved: Option<Rule>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderKind {
    Rules,
    Proxies,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Provider {
    pub name: String,
    pub source_kind: String,
    pub behavior: String,
    pub format: String,
    pub count: u64,
    pub updated: Option<String>,
    pub usage: Option<SubscriptionUsage>,
    pub inline_rules: Option<Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub source: String,
    pub subscription: Option<SubscriptionUsage>,
    pub refreshable: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SubscriptionUsage {
    pub upload: u64,
    pub download: u64,
    pub total: Option<u64>,
    pub expires_at: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProfileSnapshot {
    pub profiles: Vec<Profile>,
    pub selected: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileMigration {
    pub imported: usize,
    pub existing: usize,
    pub skipped: usize,
    pub extra_overrides: usize,
    pub previous_active_name: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LogEntry {
    pub sequence: u64,
    pub level: LogLevel,
    pub message: String,
    /// Lowercase index prepared by the runtime after redaction.
    pub search_index: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LogSnapshot {
    pub entries: Vec<LogEntry>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SettingsSnapshot {
    pub mock: bool,
    pub connected: bool,
    pub mode: OutboundMode,
    pub system_proxy: bool,
    pub proxy_guard_paused: bool,
    pub tun: bool,
    pub core_version: String,
    pub core_preference: CorePreference,
    pub managed_core: bool,
    pub managed_tun_available: bool,
    pub mixed_port: u16,
    pub lan_proxy: Option<LanProxy>,
    pub busy: bool,
    pub dashboard: Option<DashboardPlacement>,
    pub desktop: DesktopPreferences,
    pub proxy_bypass: ProxyBypassSettings,
    pub enhanced_service: EnhancedServiceInfo,
    pub network_env: NetworkEnvironment,
    pub network_automation: NetworkAutomationSettings,
    pub active_automation_rule: Option<String>,
    pub login_item: LoginItemStatus,
    pub plugins: PluginRegistrySnapshot,
    /// Structured non-fatal warnings reported by `concord -t` (e.g. quarantined bad nodes).
    pub core_warnings: Vec<CoreWarning>,
    /// Installed Surge / Loon / QX / Stash modules injected into Concord's `mitm.modules`.
    pub route_modules: Vec<RouteModule>,
    /// An error code or diagnostic; presentation is localized by the UI.
    pub error: Option<String>,
}

impl SettingsSnapshot {
    pub fn can_toggle_tun(&self) -> bool {
        !self.busy
            && self.connected
            && (self.mock || !self.managed_core || self.managed_tun_available || self.tun)
    }
}

impl Default for SettingsSnapshot {
    fn default() -> Self {
        Self {
            mock: false,
            connected: false,
            mode: OutboundMode::Rule,
            system_proxy: false,
            proxy_guard_paused: false,
            tun: false,
            core_version: String::new(),
            core_preference: CorePreference::default(),
            managed_core: false,
            managed_tun_available: false,
            mixed_port: 7890,
            lan_proxy: None,
            busy: false,
            dashboard: None,
            desktop: DesktopPreferences::default(),
            proxy_bypass: ProxyBypassSettings::default(),
            enhanced_service: EnhancedServiceInfo::default(),
            network_env: NetworkEnvironment::default(),
            network_automation: NetworkAutomationSettings::default(),
            active_automation_rule: None,
            login_item: LoginItemStatus::Unavailable,
            plugins: PluginRegistrySnapshot::default(),
            core_warnings: Vec::new(),
            route_modules: Vec::new(),
            error: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DashboardColumn {
    Started,
    Process,
    Rule,
    RulePayload,
    Policy,
    Outbound,
    Upload,
    Download,
    Total,
    Elapsed,
    Protocol,
    Inbound,
    DestinationIp,
    Source,
    Host,
}

impl DashboardColumn {
    pub const ALL: [Self; 15] = [
        Self::Started,
        Self::Process,
        Self::Rule,
        Self::RulePayload,
        Self::Policy,
        Self::Outbound,
        Self::Upload,
        Self::Download,
        Self::Total,
        Self::Elapsed,
        Self::Protocol,
        Self::Inbound,
        Self::DestinationIp,
        Self::Source,
        Self::Host,
    ];

    pub const fn pinned(self) -> bool {
        matches!(self, Self::Host)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DashboardColumns {
    pub order: Vec<DashboardColumn>,
    pub hidden: Vec<DashboardColumn>,
}

impl Default for DashboardColumns {
    fn default() -> Self {
        Self {
            order: DashboardColumn::ALL.to_vec(),
            hidden: vec![
                DashboardColumn::RulePayload,
                DashboardColumn::Outbound,
                DashboardColumn::Total,
                DashboardColumn::Inbound,
                DashboardColumn::DestinationIp,
                DashboardColumn::Source,
            ],
        }
    }
}

impl DashboardColumns {
    pub fn normalized(self) -> Self {
        let mut order = Vec::with_capacity(DashboardColumn::ALL.len());
        for column in self.order {
            if !order.contains(&column) {
                order.push(column);
            }
        }
        for column in DashboardColumn::ALL {
            if !order.contains(&column) {
                order.push(column);
            }
        }
        let mut hidden = Vec::new();
        for column in self.hidden {
            if !column.pinned() && !hidden.contains(&column) {
                hidden.push(column);
            }
        }
        Self { order, hidden }
    }

    pub fn is_visible(&self, column: DashboardColumn) -> bool {
        column.pinned() || !self.hidden.contains(&column)
    }

    pub fn visible_columns(&self) -> Vec<DashboardColumn> {
        let mut columns = Vec::with_capacity(DashboardColumn::ALL.len());
        for &column in &self.order {
            if !columns.contains(&column) && self.is_visible(column) {
                columns.push(column);
            }
        }
        for column in DashboardColumn::ALL {
            if !columns.contains(&column) && self.is_visible(column) {
                columns.push(column);
            }
        }
        columns
    }

    pub fn toggle(&mut self, column: DashboardColumn) {
        if column.pinned() {
            return;
        }
        if let Some(index) = self.hidden.iter().position(|item| *item == column) {
            self.hidden.remove(index);
        } else {
            self.hidden.push(column);
        }
    }

    pub fn move_column(&mut self, from: DashboardColumn, to: DashboardColumn) {
        if from == to {
            return;
        }
        let normalized = std::mem::take(self).normalized();
        *self = normalized;
        let Some(from_index) = self.order.iter().position(|item| *item == from) else {
            return;
        };
        let Some(to_index) = self.order.iter().position(|item| *item == to) else {
            return;
        };
        let item = self.order.remove(from_index);
        self.order.insert(to_index, item);
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DashboardPlacement {
    pub origin: [f32; 2],
    pub size: [f32; 2],
    pub pinned: bool,
    #[serde(default)]
    pub columns: DashboardColumns,
}

impl DashboardPlacement {
    pub fn valid(&self) -> bool {
        self.origin
            .iter()
            .all(|value| value.is_finite() && value.abs() <= 32_768.0)
            && (760.0..=8192.0).contains(&self.size[0])
            && (620.0..=8192.0).contains(&self.size[1])
    }

    pub fn normalized(mut self) -> Self {
        self.columns = self.columns.normalized();
        self
    }
}

#[derive(Clone, Debug)]
pub enum AppCommand {
    SetMode(OutboundMode),
    SetSystemProxy(bool),
    SetTun(bool),
    SelectProxy { group: String, node: String },
    TestDelay { name: String },
    TestAllDelays,
    ImportProfile { source: String, name: String },
    ActivateProfile { id: String },
    RefreshProfile { id: String },
    RenameProfile { id: String, name: String },
    RemoveProfile { id: String },
    StartCore,
    StopCore,
    UseCustomCore(std::path::PathBuf),
    ResetBundledCore,
    ImportRouteModule { source: String, name: String },
    ToggleRouteModule { id: String, enabled: bool },
    RemoveRouteModule { id: String },
    DismissCoreWarnings,
    OpenDataDirectory,
    SetLanSharing(bool),
    Disconnect { id: String },
    DisconnectAll,
    ClearHistory,
    ClearLogs,
    RememberDashboard(DashboardPlacement),
    UpdateDesktop(DesktopSetting),
    UpdateProxyBypass(ProxyBypassSettings),
    UpdateNetworkAutomation(NetworkAutomationSettings),
    ReinstallService,
    UninstallService,
    SetLoginItem(bool),
    OpenLoginItemsSettings,
    DismissError,
    Refresh,
}
