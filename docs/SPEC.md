# Vela — 原生网络流量分析、HTTPS/RPC 调试与可编程网络工作台架构蓝图

> **定位**：面向 **macOS + Windows** 的原生高性能网络流量分析与调试工作台（参考 Surge 产品定位）。采用分层插件化架构（`vela-plugin`），将实时流量分析、桌面/手机 HTTPS & RPC (Protobuf/gRPC) 抓包、声明式 YAML Mock/Rewrite 引擎与策略路由内核统一在同一套纯 Rust + GPUI 原生工作台中，同时完整兼容主流 YAML 路由配置、覆写脚本与特权 TUN 服务。

---

## 实施进度

截至 2026-12-08，统一代码命名后的 `v0.1.0` 已重新发布。两份 DMG 均从 GitHub Release 下载并验证签名、SHA-256 和内置 Mihomo。Apple Silicon 版通过原生运行验证，Intel 版通过 Rosetta 运行验证。Windows 仍在基础接入阶段。

| 阶段 | 已实现及已验证 | 待完成 |
| :--- | :--- | :--- |
| Phase 0 · 基础 | 8 个 crate、统一 lints、`gpui-kit` 0.13.0、7 个 Store、七页主窗口、中英双语、主题切换、独立 Dashboard 和离线 Mock。Apple Silicon 已完成原生启动检查。 | Windows 原生界面验收。 |
| Phase 1 · 代理闭环 | HTTP/WS、Unix Socket 和 Windows Named Pipe 客户端，Sidecar 启停、订阅和本地配置管理、策略组切换与测速。Apple Silicon 已用真实 Mihomo 验证订阅测试源、配置热重载、直连与拒绝转发、系统代理恢复。已有六个核心 crate 的 Windows MSVC 目标检查记录。 | Windows 全量构建与 Named Pipe、托盘和系统代理的原生联调。真实外网订阅和节点仍需可用测试源。 |
| Phase 2 · 监控和工具 | 主窗口总览、独立 Dashboard 的请求、详情、流量、DNS 与日志，双语命令面板。YAML/JS 编辑、诊断、规则预览、规则和节点提供器、配置与规则 YAML 导出、DNS/Hosts/FakeIP、Clash Verge Rev 只读导入、出口 IP 和服务端点检测、带认证的 LAN 二维码分享已接入。Apple Silicon 已验证配置校验与回滚、提供器刷新、Hosts 映射和 LAN 转发。 | Clash Verge Rev 的独立规则、节点和策略组列表覆写仍需人工合并。服务检测目前验证端点响应，账号和播放能力待单独验证。 |
| Phase 3 · macOS 系统集成 | 菜单栏双行速率与策略切换、关窗保活、Dock 控制、登录项、单实例数据锁、订阅链接确认、系统代理守护与崩溃后恢复、系统代理 Bypass 忽略列表、特权服务状态检测与安装/更新/卸载、Wi-Fi SSID / 网关自动联动、Stable/Alpha 内核校验与切换。主窗口独立显示系统代理和增强模式。Apple Silicon 已验证 Clash Verge Service 授权、托管 TUN 转发，以及系统代理和 TUN 同时开启。登录项在测试应用包中验证了注册和撤销。 | Windows 对应集成及 macOS 登录后的实际自动启动、特权服务卸载与实机 Wi-Fi 切换验收。 |
| Phase 4 · 稳定性和交付 | 已验证损坏的配置索引与代理状态恢复，以及 10,000 条历史输入、5,000 条日志和 200 个节点的 macOS 高压 Mock。GitHub Actions 已验证通过 tag 构建两种架构的 DMG，`v0.1.0` 重发使用双架构 CI 产物。 | 长时间内存和后台空闲性能验收、完整的用户备份恢复界面、Apple 公证、Intel 真机运行和 Windows 安装包。 |

验收命令与检查记录见[实施与验证记录](IMPLEMENTATION.md)。当前构建和安装包分别在 [GitHub Actions](https://github.com/nick2781/vela/actions/workflows/macos.yml) 与 [GitHub Releases](https://github.com/nick2781/vela/releases) 查看。

---

## 1. 核心决策与产品边界

| 维度 | 最终约定 |
| :--- | :--- |
| **项目命名** | **Vela**（Workspace crate 前缀 `vela-*`，主二进制 `vela`，应用标识 `dev.vela.app`） |
| **仓库策略** | 独立新仓库，干净 Cargo Workspace；不引入 Tauri，兼容 Mihomo IPC、`clash-verge-service` 协议与 Clash Verge Rev 配置结构 |
| **目标平台** | **macOS + Windows 优先**（双端一等公民：IPC、系统代理、托盘、标题栏、开机自启）；Linux 暂缓，保留 trait 边界 |
| **内核托管** | 与 Clash Verge Rev 保持一致：Sidecar + 特权 Service 模式、支持 Mihomo Release/Alpha 内核管理与自定义路径、开发期支持 `--mock` 与 `--controller` |
| **覆写能力** | 保留完整覆写链：Global/Profile **YAML Merge** + **`boa_engine` JS Script**（`main(config, profileName)`） |
| **数据目录** | 默认独立目录，支持 `VELA_HOME` 覆写。新目录尚未建立时沿用旧版本的数据目录以保留订阅、设置和实例锁。只读导入 Clash Verge Rev 配置。 |
| **UI 图标约束** | **应用内所有 UI 图标仅使用 `gpui-kit` 内置 Lucide `IconName`**，启动时注册 `gpui_kit::assets::AllAssets`。自定义图标仅用于系统应用图标与托盘图标。 |
| **国际化** | 原生内置 **中/英双语（`zh-CN` / `en`）**，默认跟随系统语言，Settings 支持即时切换，保证中英文排版均紧凑不溢出 |
| **功能范围** | **核心流量代理 + 实时观测 + A 类全部 Surge 周边工具**；不做超出 Mihomo 边界的 HTTPS MITM 解密抓包、HTTP Rewrite/Mock、Surge Ponte 与 DHCP 旁路由（transport 层天然预留远程 Mihomo Controller 连接能力） |

---

## 2. 总体架构与 Cargo Workspace 划分

### 2.1 分层架构图

```mermaid
flowchart TD
    subgraph UI["UI Layer (GPUI Foreground Thread)"]
        APP["vela-app<br/>入口 / CLI / 单实例 / 多窗口 / 托盘编排"]
        GUI["vela-ui<br/>MainWindow / DashboardWindow / Editor / i18n / Theme"]
        STORE["Fine-Grained GPUI Entities<br/>Telemetry | Proxy | Connection | Rule | Profile | Log | Settings"]
        APP --> GUI
        GUI --> STORE
    end

    subgraph RT["Async Runtime Bridge (Tokio Multi-Thread)"]
        RUNTIME["vela-runtime<br/>Command Bus / WS 节流聚合 / 环形缓冲 / 并发测速池"]
    end

    subgraph CORE["Pure Rust Core Crates (Zero GPUI Dependency)"]
        MIHOMO["vela-mihomo<br/>REST + WS Client (Unix Socket / Named Pipe / TCP) + Mock"]
        SVC["vela-service<br/>Sidecar 生命周期 + clash-verge-service IPC + 内核管理"]
        CFG["vela-config<br/>VELA_HOME / YAML+Merge+boa_engine JS 覆写 / 原子写 / 导入器"]
        PLAT["vela-platform<br/>macOS & Windows: Sysproxy / Tray / AutoLaunch / SingleInstance / SSID"]
        DOM["vela-domain<br/>纯领域模型 / DTO / AppCommand / AppEvent / VelaError"]
    end

    subgraph EXT["External Processes & OS"]
        KERNEL["Mihomo Core (Sidecar or Service)"]
        DAEMON["clash-verge-service (Privileged Helper)"]
        OS["macOS / Windows OS"]
    end

    STORE <-->|"mpsc AppCommand / watch & coalesced AppEvent"| RUNTIME
    APP --> PLAT
    RUNTIME --> MIHOMO
    RUNTIME --> SVC
    RUNTIME --> CFG
    RUNTIME --> PLAT
    MIHOMO --> DOM
    SVC --> DOM
    CFG --> DOM
    PLAT --> DOM
    GUI --> DOM

    MIHOMO <-->|"UDS / Named Pipe / HTTP+WS"| KERNEL
    SVC <-->|"Service IPC"| DAEMON
    DAEMON --> KERNEL
    SVC -->|"spawn (Sidecar)"| KERNEL
    PLAT <--> OS
```

### 2.2 Crate 职责与依赖边界

| Crate | 职责 | 允许的内部依赖 | 禁止依赖 |
| :--- | :--- | :--- | :--- |
| `vela-domain` | 纯领域类型、状态机、命令/事件契约、错误定义 | 无 | `gpui-kit`, `tokio`, OS/IO crate |
| `vela-mihomo` | Mihomo REST + WS 传输层（UDS / Named Pipe / TCP）、自动重连、Mock Server | `vela-domain` | `gpui-kit` |
| `vela-service` | Sidecar 启停守护、`clash-verge-service-ipc` 协议适配、Mihomo Release/Alpha 管理 | `vela-domain`, `vela-mihomo` | `gpui-kit` |
| `vela-config` | 配置目录管理、原子写盘、订阅下载、`YAML Merge` + `boa_engine` JS 覆写链、Clash Verge Rev 只读导入 | `vela-domain` | `gpui-kit` |
| `vela-platform` | macOS & Windows 平台抽象：Sysproxy + Guard、Tray/Menubar、AutoLaunch、SingleInstance/DeepLink、Wi-Fi SSID 监测 | `vela-domain` | `gpui-kit` |
| `vela-runtime` | Tokio 引擎、WS 消费与节流聚合、环形日志/历史连接缓冲、测速并发池、出口 IP/解锁检测任务 | 全部非 UI crate | `gpui-kit` |
| `vela-ui` | GPUI + `gpui-kit` 界面、7 个独立 `Entity` Store、双语 i18n、Surge 主题 Token、主窗口/Dashboard/编辑器 | `vela-domain`, `vela-runtime` | 直接文件/网络/子进程 I/O |
| `vela-app` | 桌面入口、CLI（`--mock` / `--controller`）、tracing 初始化、单实例、Tokio ↔ GPUI 组装 | 全部内部 crate | 业务渲染细节 |

---

## 3. Rust + GPUI + `gpui-kit` 最佳实践规范

1. **单一 `gpui-kit` 入口**：
   - Workspace 依赖统一使用 `gpui-kit = { version = "1.0.0", default-features = false, features = ["gpui-fast", "component", "assets", "tree-sitter-yaml", "tree-sitter-javascript"] }`，通过 `gpui_kit` 提供的导出使用框架与组件。
   - **严禁**额外手动引入版本不一致的 `gpui` / `gpui-component` / `gpui-tray`。
2. **零自定义 UI 图标**：
   - 应用启动直接 `.with_assets(gpui_kit::assets::AllAssets)`（内嵌完整 Lucide 图标集），全部界面图标只使用 `gpui-kit` 提供的 `IconName`，严禁添加任何自定义业务 SVG/图标资源。
   - 标题栏复用 `gpui_kit::component::TitleBar`（`TitleBar::new()` + `TitleBar::title_bar_options()`），自动适配 macOS 红绿灯留白与 Windows 窗口控制按钮；`gpui_kit::open_window(...)` 返回 `Task`，需 `.detach()` 或异步处理错误。
3. **Tokio ↔ GPUI 严格隔离与背压节流**：
   - UI 主线程零阻塞：所有网络、磁盘、YAML 解析、JS 脚本求值在 `vela-runtime` Tokio 线程池运行。
   - `/traffic` & `/memory`：1Hz 写入 300 格环形缓冲（5 分钟窗口），通过 `watch` 通道投递最新快照。
   - `/connections`：Tokio 侧完成活跃/历史（上限 2,000）diff、搜索小写索引预计算、按 Process/Domain/Policy 聚合排行，仅版本号递增时唤醒 UI。
   - `/logs`：Tokio 侧有界环形缓冲（上限 5,000），每 100ms 批量 flush，禁止逐条 `cx.notify()`。
4. **细粒度 GPUI `Entity` 状态切片**：
   - 拆分为 `TelemetryStore`、`ProxyStore`、`ConnectionStore`、`RuleStore`、`ProfileStore`、`LogStore`、`SettingsStore`，挂载于 `Global` 的 `AppStores`。
   - 每个视图仅 `cx.observe` 自身关心的 Store；当所有窗口隐藏时暂停非必要 UI 推送（仅保留 1Hz 速率供 macOS 状态栏更新）。
5. **大列表虚拟化与等宽数字**：
   - `Requests`、`Rules`、`Logs` 强制使用虚拟滚动列表/表格；网速、延迟、字节、IP、端口、时长等数值列使用系统字体的等宽数字并右对齐。
6. **Rust 质量与安全红线**：
   - `unsafe_op_in_unsafe_fn = "deny"`，`clippy::dbg_macro = "deny"`，`unwrap_used`/`expect_used`/`panic` 设为 warning（生产路径禁止随意 unwrap）。
   - 配置写盘统一原子替换（`.tmp` → `sync_all` → `rename`）+ 写前备份。
   - 日志自动脱敏订阅 token、Mihomo secret 和 Authorization 头。

---

## 4. Surge 风格 UI/UX 与 A 类功能完整设计

### 4.1 视觉语言
- 通过 `gpui-kit` 的 `ThemeRegistry` 注册内置明暗主题，可跟随系统或手动切换。工作区、侧栏、标题栏和卡片使用不同明度的蓝灰，弹窗、列表、图表和编辑器从同一主题读取颜色。
- 界面和代码编辑器使用系统界面字体。数值读数启用等宽数字并关闭斜杠零。
- 语义色：延迟 `<150ms` 绿 / `150-400ms` 琥珀 / `>400ms` 珊瑚红 / 超时灰红；模式 `Rule` 蓝 / `Global` 紫 / `Direct` 绿。

### 4.2 主窗口布局（Main Window，默认 `1180×760`，最小 `920×620`）
- **顶部融合标题栏（`40px`）**：
  - macOS 融合红绿灯（左侧留白）；Windows 隐藏原生边框并自绘右侧窗口控制按钮与可拖拽区。
  - 标题栏提供 Profile 切换和命令面板。右侧以带描边的圆角胶囊显示出站模式，以及独立的 `System Proxy` 和 `Enhanced Mode` 开关。代理开启用绿底和圆形勾号表示，关闭用空心圆表示。主题和语言位于设置，实时速率位于活动页和菜单栏。
- **左侧导航栏（`210px`，可折叠）**：
  - `Overview`（总览）、`Policy`（策略组）、`Requests`（实时请求 + 活跃数角标）、`Rules`（规则与测试）、`Profiles`（配置与编辑器）、`Logs & Tools`（日志与网络工具）
  - 底部固定：`Dashboard`（打开独立监控窗）、`Settings`、内核状态小灯（模式 + Mihomo 版本）。

### 4.3 七大页面与 A 类能力映射
1. **Overview（总览）**：
   - 核心状态控制卡（Outbound Mode、System Proxy、Enhanced Mode/TUN、Core & Service 健康状态）；
   - 5 分钟实时上下行吞吐折线/面积图 + 累计流量与内核内存；
   - Surge Panel 风格信息卡片：订阅剩余流量与到期日、当前公网出口 IP / 地理 / ASN 检测、**流媒体 & AI 服务解锁检测**（Netflix / YouTube / ChatGPT / Claude 等）、局域网共享信息卡（LAN IP、端口、一键生成局域网代理二维码）、当前 Wi-Fi SSID 与联动规则命中状态。
2. **Policy（策略）**：
   - 搜索、全部测速、展开/折叠全部、按默认/延迟排序、视图密度切换；
   - 策略组卡片区块：显示策略类型与解析后的最终链（如 `Proxy → HK-Auto → HK-01`），组内 3-4 列自适应节点卡片（协议标签、右对齐等宽延迟、选中高亮、悬停单节点测速）；
   - `Proxy Providers` 标签页（节点数、订阅余量、一键更新）。
3. **Requests（请求/连接）**：
   - `Active` / `History` 分段、结构化过滤（`host:` `process:` `rule:` `policy:`）、暂停刷新、清空历史、断开全部连接；
   - `h_resizable` 左右分栏：左侧虚拟滚动表（时间、类型、Host:Port、进程、规则、代理链、上传/下载、时长），右侧 **Request Inspector**（完整连接详情、Rule Payload、Chain 路径、实时流量、快捷复制 / 断连 / 一键生成直连或代理规则草稿）。
4. **Rules（规则）**：
   - 规则搜索、类型筛选、**Rule Tester（输入域名/IP 预览命中规则与出站策略）**；
   - 虚拟滚动规则表 + `Rule Providers` 标签页（行为、格式、规则数、更新时间、一键更新）。
5. **Profiles（配置与内置编辑器）**：
   - 左侧订阅/本地 Profile 列表（流量进度条、过期日、更新时间、右键操作、URL/本地导入、Clash Verge Rev 只读导入）；
   - 右侧 **`gpui-kit` CodeEditor**（启用 YAML & JavaScript Tree-sitter 高亮）：四标签 `Profile YAML` / `Merge Override` / `JS Script` / `Effective Runtime YAML (只读)`；
   - 底部可折叠 Diagnostics 面板（YAML 语法错误、JS `console.log` 与异常栈、Mihomo `-t` 校验结果），`Cmd/Ctrl+S` 保存校验并热重载。
6. **Logs & Tools（日志与诊断工具）**：
   - Tab 1：虚拟滚动实时日志流（级别过滤、关键词检索、暂停、清空、导出）；
   - Tab 2：DNS 查询（`/dns/query`）、本地 Hosts 映射查看与编辑、刷新 FakeIP 缓存、节点连通性诊断、打开数据目录。
7. **Settings（设置）**：
   - `Core & Service`（对齐 Clash Verge Rev：Release/Alpha 内核切换与更新、自定义路径、Sidecar/Service 切换、服务安装/卸载/重启）；
   - `Network & Ports`（Mixed Port、Allow LAN、IPv6、External Controller）；
   - `TUN & DNS`（Stack、Auto Route、Strict Route、DNS Hijack）；
   - `System Proxy & Automation`（Bypass 列表、Sysproxy Guard 守护、**Wi-Fi SSID 网络联动规则**、开机自启）；
   - `Appearance & Tray`（Light/Dark/System、中英双语、窗口关闭行为、macOS 状态栏网速 & Accessory 隐藏 Dock、Windows 托盘行为）；
   - `Data & Migration`（`VELA_HOME`、备份恢复、Clash Verge Rev 一键只读导入）；
   - `Shortcuts`（快捷键速查）。

### 4.4 独立 Dashboard 窗口
- 独立 `gpui_kit::open_window` 多窗口实例，支持置顶与几何记忆，零重复拉流（共享 `TelemetryStore` 与 `ConnectionStore`）。
- 默认打开请求查看器，提供近期／活跃／关闭分段、进程和域名筛选以及共享 Request Inspector。使用宽窗时详情位于右侧，窄窗时可在底部展开。
- 底栏保留实时速率和连接数。流量统计页显示内存、上下行吞吐图以及按进程、域名、策略的排行。DNS 页复用解析和缓存工具。

### 4.5 系统托盘 / 菜单栏（macOS + Windows）
- 在 `vela-platform::tray` 使用 `tray-icon` + `muda` 封装，在 `gpui_kit::application().run` 主线程内初始化。
- **macOS**：后台常驻时关闭主窗口会隐藏 Dock 图标，重新打开时按外观设置恢复。菜单栏图标用 D、R、G 角标显示出站模式。右侧用系统字体显示上行和下行，两行共享右边缘，宽度随较长的一行伸缩。系统代理和增强模式均关闭时，菜单栏项以半透明显示。支持隐藏速率并按约 1Hz 更新。原生菜单提供模式、策略、独立的系统代理和增强模式、主窗口、Dashboard、订阅更新与退出。
- **Windows**：托盘图标状态切换 + Tooltip 网速显示 + 左键唤起主窗口（或可选任务栏无边框 Quick Popover）+ 右键原生菜单。
- 托盘「流量排行」使用正常的系统菜单文字。点击进程可打开 Dashboard 并筛选该进程的活跃请求。

### 4.6 全局快捷键 & Command Palette
- `Cmd/Ctrl + K`：`gpui-kit` Command Palette（模糊搜索切节点、切模式、切 Profile、开关代理/TUN、跳转页面、刷新订阅）。
- `Cmd/Ctrl + 1..7` 切页面；`Cmd/Ctrl + Shift + D` 开 Dashboard；`Cmd/Ctrl + S` 保存重载；`Cmd/Ctrl + W` 隐藏窗口保活。
- macOS 提供原生 Vela、编辑和窗口菜单。`Cmd+,` 或菜单栏图标中的「设置」可打开设置。应用菜单和设置均可检查 Vela 版本。可用更新通过本机 GitHub CLI 的登录从私有 GitHub Release 下载对应架构的 DMG，完成 SHA‑256、签名与版本验证后安装并重启。

---

## 5. 后端核心与 Clash Verge Rev 兼容性设计

1. **Mihomo 通信层 (`vela-mihomo`)**：
   - 首选本地 IPC（macOS Unix Domain Socket / Windows Named Pipe `\\.\pipe\vela-mihomo`），支持 TCP HTTP/WS 回退与外部 `--controller` 直连。
   - 完整 REST + WS 封装，自动指数退避重连，内置高仿真 `MockMihomoServer`。
2. **内核与特权服务 (`vela-service`)**：
   - 对齐 Clash Verge Rev：支持 Sidecar 模式与 `clash-verge-service-ipc` 特权 Service 模式（用于无缝 TUN）；支持 Release/Alpha 内核路径探测、版本检测与在线更新。
3. **配置与覆写流水线 (`vela-config`)**：
   - 默认路径：macOS `~/Library/Application Support/dev.vela.app/`，Windows `%APPDATA%\Vela\`，支持 `VELA_HOME` 覆写。
   - 合成流水线：`Base Profile YAML` → `Global Merge YAML` → `Profile Merge YAML` → `Global JS (boa_engine)` → `Profile JS (boa_engine)` → `Runtime Injections (IPC/Port/TUN/DNS/Hosts/Secret)` → `Mihomo -t 校验` → 原子写 `runtime-config.yaml` → `PUT /configs?force=true` 热重载。
   - `boa_engine` 强制限步/超时，捕获 `console.*` 输出并结构化返回 Diagnostics。

---

## 6. 分阶段实施路线图（Codex 执行清单）

### Phase 0：Workspace 脚手架与 `gpui-kit` Surge 壳（Codex 起始里程碑）
- 初始化 8 Crate Workspace（`vela-domain`, `vela-mihomo`, `vela-service`, `vela-config`, `vela-platform`, `vela-runtime`, `vela-ui`, `vela-app`）、Workspace lints（`unsafe_op_in_unsafe_fn = "deny"`、`clippy::dbg_macro = "deny"`、`unwrap_used`/`expect_used`/`panic` 设为 warning）。
- 接入 `gpui-kit = "0.13.0"`（启用 `tree-sitter-yaml`、`tree-sitter-javascript`）与 `AllAssets`、实现中英双语 `i18n`、7 个细粒度 `Entity` Store 骨架、`vela-ui` Surge 风格主窗口壳（`TitleBar` + 折叠侧边栏 + 7 个占位页 + Light/Dark 切换）+ 独立 Dashboard 窗口原型、`--mock` 启动验证。
- **验收**：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` 全绿；`cargo run -p vela-app -- --mock` 正常打开窗口。

### Phase 1：MVP 核心代理闭环
- `vela-mihomo` 真实 IPC（UDS / Named Pipe）+ HTTP/WS 客户端与完整 `MockMihomoServer`。
- `vela-config` 订阅下载（含 `subscription-userinfo` 解析）、YAML Merge 覆写合成与配置校验。
- `vela-service` Mihomo Sidecar 启停/重载/守护与内核路径管理。
- `vela-platform` macOS & Windows 系统代理开关与基础托盘菜单。
- `vela-runtime` Tokio 流节流汇聚与并发测速池。
- `vela-ui` 接入真实状态切片：Overview 实时曲线、Policy 节点卡片与测速切换、Requests 虚拟滚动表 + Inspector、Profiles 订阅管理、Settings 基础页。
- **验收**：`cargo test --workspace` 全绿；`--mock` 流畅演示；连接真实 Mihomo 可完成订阅导入、测速选节点与系统代理转发。

### Phase 2：完整 Surge 体验、Dashboard、编辑器与 A 类工具
- 独立 **Dashboard 窗口**（实时双曲线 + 按 Process/Domain/Policy 聚合排行 + 共享 Inspector）。
- Profiles 内置 **`gpui-kit` CodeEditor**（YAML/JS 高亮、四标签切换、Diagnostics 面板）+ **`boa_engine` JS 覆写引擎**。
- **Rules 页**（虚拟滚动 + Rule Tester + Rule Providers）与 **Logs & Tools 页**（100ms 批刷日志 + DNS 查询 + 本地 Hosts + FakeIP 刷新）。
- **Overview 增强面板**：出口 IP/ASN 检测、流媒体/AI 解锁检测、LAN 代理二维码卡片。
- **Command Palette（`Cmd/Ctrl+K`）** 与 **Clash Verge Rev 一键只读导入器**。
- **验收**：双窗口共享数据零重复 WS；编辑器报错精准高亮且不破坏运行配置；`boa_engine` 正常改写与超时保护单测全绿。

### Phase 3：特权 Service 模式、TUN 增强与系统深度集成
- 接入 `clash-verge-service-ipc` 实现 macOS / Windows 特权 Service 安装/卸载/状态管理与无感 **TUN 增强模式**。
- 托盘完整化：动态策略组子菜单、macOS Accessory 后台保活与状态栏 1Hz 实时网速、Windows 托盘 Quick Popover。
- **Wi-Fi SSID 网络环境自动联动**、System Proxy Guard 守护、单实例进程锁、`clash://install-config` Deep Link、开机自启、Mihomo Release/Alpha 在线更新。
- **验收**：非管理员启动 GUI 可通过 Service 模式正常开启 TUN；关窗保活与托盘秒级恢复正常。

### Phase 4：性能压测、容错加固与双端打包
- 高压 Mock（10,000 历史连接 + 5,000 日志 + 200 节点）帧率、内存与隐藏窗口待机 CPU 压测。
- 崩溃/配置损坏自动回滚恢复、macOS `.app`/`.dmg` 与 Windows `.msi`/`.exe` 打包脚本及 GitHub Actions CI。
- **验收**：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` 全绿，高压无内存泄漏。
