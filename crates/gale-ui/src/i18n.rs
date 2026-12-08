//! Exhaustive bilingual keys: adding a label requires both translations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Locale {
    #[default]
    En,
    ZhCn,
}

impl Locale {
    pub fn from_system(locale: &str) -> Self {
        if locale.to_ascii_lowercase().starts_with("zh") {
            Self::ZhCn
        } else {
            Self::En
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::En => Self::ZhCn,
            Self::ZhCn => Self::En,
        }
    }
}

macro_rules! labels {
    ($($key:ident => ($en:literal, $zh:literal)),+ $(,)?) => {
        #[derive(Clone, Copy)]
        pub enum Text { $($key),+ }
        pub fn t(locale: Locale, text: Text) -> &'static str {
            match (locale, text) {
                $((Locale::En, Text::$key) => $en, (Locale::ZhCn, Text::$key) => $zh),+
            }
        }
    };
}

labels! {
    Overview => ("Overview", "总览"),
    Policy => ("Policy", "策略"),
    Requests => ("Requests", "请求"),
    Rules => ("Rules", "规则"),
    Profiles => ("Profiles", "配置"),
    LogsTools => ("Logs & Tools", "日志与工具"),
    Settings => ("Settings", "设置"),
    Dashboard => ("Dashboard", "监控面板"),
    Direct => ("Direct", "直连"),
    RuleMode => ("Rule", "规则"),
    Global => ("Global", "全局"),
    SystemProxy => ("System Proxy", "系统代理"),
    Tun => ("Enhanced", "增强模式"),
    Upload => ("Upload", "上传"),
    Download => ("Download", "下载"),
    Memory => ("Core memory", "内核内存"),
    Connections => ("Active requests", "活跃请求"),
    Throughput => ("Throughput", "实时吞吐"),
    Network => ("Network activity", "网络活动"),
    DemoNotice => ("Offline demo · simulated traffic and controls", "离线演示 · 流量与控制均为模拟"),
    Connected => ("Connected", "已连接"),
    Disconnected => ("Not connected", "未连接"),
    Collapse => ("Toggle sidebar", "折叠或展开侧边栏"),
    Theme => ("Switch light / dark", "切换浅色 / 深色"),
    Language => ("Switch language", "切换语言"),
    Profile => ("Profile", "配置"),
    NoProfile => ("No profile", "无配置"),
    Egress => ("Public IP & unlock checks", "出口 IP 与解锁检测"),
    EgressHint => ("IP, ASN, streaming and AI availability", "IP、ASN、流媒体与 AI 服务可用性"),
    Lan => ("LAN sharing", "局域网共享"),
    LanHint => ("Proxy address and QR code", "代理地址与二维码"),
    Wifi => ("Wi-Fi automation", "Wi-Fi 自动联动"),
    WifiHint => ("SSID rules and network transitions", "SSID 规则与网络切换"),
    Planned => ("Planned", "待实现"),
    PolicyHint => ("Choose an outbound node for each policy group.", "为每个策略组选择出站节点。"),
    TestDelay => ("Test latency", "测试延迟"),
    Host => ("Host", "目标主机"),
    Process => ("Process", "进程"),
    Chain => ("Policy chain", "代理链"),
    Inspector => ("Request Inspector", "请求详情"),
    SelectRequest => ("Select a request to inspect its details.", "选择请求以查看详情。"),
    Disconnect => ("Disconnect", "断开连接"),
    DisconnectAll => ("Disconnect all", "断开全部"),
    Active => ("Active", "活跃"),
    History => ("History", "历史"),
    Clear => ("Clear", "清空"),
    RuleType => ("Type", "类型"),
    Payload => ("Payload", "匹配内容"),
    RulesHint => ("Rules from the effective runtime configuration.", "当前运行配置中的规则。"),
    ProfilesHint => ("Local and subscription profiles, isolated from Clash Verge Rev.", "本地与订阅配置，独立于 Clash Verge Rev 数据。"),
    EditorHint => ("YAML / Merge / JavaScript editor", "YAML / Merge / JavaScript 编辑器"),
    LogsHint => ("Runtime logs · batched every 100 ms", "运行日志 · 每 100 毫秒批量更新"),
    Empty => ("No data yet", "暂无数据"),
    Appearance => ("Appearance", "外观"),
    Core => ("Core & Service", "内核与服务"),
    Data => ("Data & Migration", "数据与迁移"),
    DataHint => ("Independent Gale storage · GALE_HOME supported", "独立 Gale 数据目录 · 支持 GALE_HOME"),
    SidecarHint => ("Sidecar / Service · Release / Alpha", "Sidecar / Service · Release / Alpha"),
    LiveHint => ("Shared live stream · no additional controller connection", "共享实时数据流 · 不新增控制器连接"),
    ByDomain => ("By domain", "按域名汇总"),
    ByProcess => ("By process", "按进程汇总"),
    ByPolicy => ("By policy", "按策略汇总"),
    LiveRequests => ("Live requests", "实时请求"),
    TotalTraffic => ("Total traffic", "累计流量"),
    Unknown => ("Unknown", "未知"),
    PinDashboard => ("Keep Dashboard on top", "监控面板置顶"),
    UnpinDashboard => ("Turn off always on top", "取消监控面板置顶"),
    CopyAddress => ("Copy address", "复制地址"),
    Error => ("Operation failed", "操作失败"),
    Waiting => ("Connect a controller to begin", "连接控制器后开始使用"),
    On => ("On", "开"),
    Off => ("Off", "关"),
    Import => ("Import", "导入"),
    BrowseFile => ("Choose YAML File…", "选择 YAML 文件…"),
    ProfileSourcePlaceholder => ("Subscription URL or local YAML path", "订阅地址或本地 YAML 路径"),
    ProfileNamePlaceholder => ("Name (optional)", "名称（选填）"),
    ImportVerge => ("Import from Clash Verge Rev", "从 Clash Verge Rev 导入"),
    ImportVergeHint => ("Copies cached profiles and supported overrides into Gale. Review a profile before activating it.", "将已缓存的配置和支持的覆写复制到 Gale。请在启用前检查配置。"),
    ImportDefaultFolder => ("Import Default Folder", "导入默认目录"),
    ChooseVergeFolder => ("Choose Data Folder…", "选择数据目录…"),
    ImportedProfiles => ("Imported", "已导入"),
    ExistingProfiles => ("Already imported", "已存在"),
    SkippedProfiles => ("Skipped", "已跳过"),
    VergeActiveProfile => ("Active in Clash Verge Rev", "Clash Verge Rev 当前配置"),
    VergeExtraOverrides => ("Rule, proxy and group list overrides require review.", "规则、节点及策略组列表覆写需要手动检查。"),
    ReviewProfiles => ("Review Profiles", "查看配置"),
    Rename => ("Rename", "重命名"),
    Remove => ("Remove", "移除"),
    Save => ("Save", "保存"),
    Cancel => ("Cancel", "取消"),
    Activate => ("Activate", "启用"),
    Selected => ("Active profile", "当前配置"),
    StartCore => ("Start core", "启动内核"),
    StopCore => ("Stop core", "停止内核"),
    Refresh => ("Refresh", "刷新"),
    TestAll => ("Test all", "全部测速"),
    Working => ("Working…", "处理中…"),
    Usage => ("Subscription usage", "订阅用量"),
    Expires => ("Expiry (Unix time)", "到期时间（Unix）"),
    Quit => ("Quit Gale", "退出 Gale"),
    OpenMain => ("Open Gale", "打开 Gale"),
    CommandPalette => ("Command palette", "命令面板"),
    SearchCommands => ("Search pages, actions, and nodes", "搜索页面、操作和节点"),
    NoMatchingCommands => ("No matching commands", "没有匹配的命令"),
    OutboundMode => ("Outbound mode", "出站模式"),
    Now => ("Now", "现在"),
    OneMinute => ("1 min", "1 分钟"),
    FiveMinutes => ("5 min", "5 分钟"),
    FilterRequests => ("Search · host: process: rule: policy:", "筛选 · host: process: rule: policy:"),
    ClearHistory => ("Clear history", "清空历史"),
    NoRequests => ("No requests", "暂无请求"),
    NoRequestMatches => ("No requests match the filter", "没有匹配的请求"),
    Pause => ("Pause updates", "暂停刷新"),
    Resume => ("Resume updates", "恢复刷新"),
    ClosedRequest => ("Closed", "已关闭"),
    CoreStatus => ("Controller", "控制器"),
    MixedPort => ("Mixed port", "混合代理端口"),
    EditProfile => ("Edit profile", "编辑配置"),
    ProfileYaml => ("Profile YAML", "配置 YAML"),
    MergeOverride => ("Merge override", "合并覆写"),
    ScriptOverride => ("JS script", "JS 脚本"),
    EffectiveYaml => ("Effective YAML", "生效配置"),
    ProfileScope => ("This profile", "当前配置"),
    GlobalScope => ("All profiles", "全局"),
    SelectProfileToEdit => ("Select a profile to edit", "选择要编辑的配置"),
    PreviewUnavailable => ("Resolve the diagnostics to generate the effective YAML", "修正诊断中的问题后可生成生效配置"),
    Diagnostics => ("Diagnostics", "诊断"),
    ReloadSource => ("Reload the saved source", "重新读取已保存的源文件"),
    RevertDocument => ("Revert edits in this document", "还原当前文档的修改"),
    UnsavedProfile => ("Save or revert edits before opening another profile", "切换配置前请保存或还原修改"),
    SavedAndReloaded => ("Saved and reloaded", "已保存并热重载"),
    CoreValidated => ("Saved · Mihomo validation passed", "已保存 · Mihomo 校验通过"),
    SavedWithoutCoreValidation => ("Saved · syntax checked", "已保存 · 通过语法校验"),
    Logs => ("Logs", "日志"),
    DnsTools => ("DNS & cache", "DNS 与缓存"),
    FilterLogs => ("Search logs", "搜索日志"),
    AllLogLevels => ("All levels", "全部级别"),
    ExportLogs => ("Export filtered logs", "导出当前筛选日志"),
    LogsExported => ("Logs exported", "日志已导出"),
    LogSequence => ("Sequence", "序号"),
    LogLevel => ("Level", "级别"),
    LogMessage => ("Message", "消息"),
    DnsLookup => ("DNS lookup", "DNS 查询"),
    DnsName => ("Domain or IP address for PTR", "域名，或用于 PTR 的 IP 地址"),
    Query => ("Query", "查询"),
    DnsAnswer => ("Answer", "记录值"),
    NoDnsAnswers => ("No answer records", "没有应答记录"),
    DnsResolverUnavailable => ("Resolver unavailable. Check dns.enable and upstream DNS in Profiles.", "解析器不可用，请在配置中检查 dns.enable 和上游 DNS。"),
    ResolverCache => ("Resolver cache", "解析缓存"),
    FlushDns => ("Flush DNS cache", "刷新 DNS 缓存"),
    FlushFakeIp => ("Flush FakeIP cache", "刷新 FakeIP 缓存"),
    DnsFlushed => ("DNS cache flushed", "DNS 缓存已刷新"),
    FakeIpFlushed => ("FakeIP cache flushed", "FakeIP 缓存已刷新"),
    FakeIpUnavailable => ("The core could not flush this cache. Check whether FakeIP is enabled.", "内核无法刷新缓存，请检查是否已启用 FakeIP。"),
    RecentRequests => ("Recent", "最近"),
    AllRequests => ("All requests", "全部请求"),
    TrafficStatistics => ("Traffic", "流量统计"),
    SocketDetails => ("Connection", "连接"),
    ToggleRequestFilters => ("Show or hide the source list", "显示或隐藏来源列表"),
    ToggleInspector => ("Show or hide request details", "显示或隐藏请求详情"),
    Started => ("Started", "开始"),
    Protocol => ("Protocol", "协议"),
    Elapsed => ("Elapsed", "时长"),
    SourceAddress => ("Source address", "来源地址"),
    ResolvedAddress => ("Destination IP", "目标 IP"),
    RemoteAddress => ("Remote endpoint", "远端地址"),
    Inbound => ("Inbound", "入站"),
    ProcessPath => ("Executable path", "进程路径"),
    RuleDraft => ("Rule draft", "规则草稿"),
    CopyDirectRule => ("Copy DIRECT rule draft", "复制直连规则草稿"),
    CopyPolicyRule => ("Copy policy rule draft", "复制当前策略规则草稿"),
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalizes_system_locales() {
        assert_eq!(Locale::from_system("zh-Hans-CN"), Locale::ZhCn);
        assert_eq!(Locale::from_system("en-US"), Locale::En);
        assert_eq!(Locale::En.toggle().toggle(), Locale::En);
    }
}
