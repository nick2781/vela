<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/macos/vela-app-dark.png" />
    <source media="(prefers-color-scheme: light)" srcset="assets/macos/vela-app.png" />
    <img src="assets/macos/vela-app.png" width="96" height="96" alt="Vela" />
  </picture>
</p>

<h1 align="center">Vela</h1>

<p align="center">
  <a href="https://github.com/nick2781/vela/releases/latest"><img src="https://img.shields.io/github/v/release/nick2781/vela?style=flat-square&color=0a84ff" height="20" alt="Latest Release" /></a>
  <a href="https://github.com/nick2781/vela/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/nick2781/vela/ci.yml?style=flat-square&label=CI" height="20" alt="CI" /></a>
  <img src="https://img.shields.io/badge/macOS-arm64%20%7C%20x64-111827?style=flat-square&logo=apple&logoColor=white" height="20" alt="macOS arm64 | x64" />
  <img src="https://img.shields.io/badge/Rust-GPUI-dea584?style=flat-square&logo=rust&logoColor=white" height="20" alt="Rust + GPUI" />
  <img src="https://img.shields.io/badge/License-GPL--3.0-blue?style=flat-square" height="20" alt="GPL-3.0-or-later" />
</p>

<p align="center">
  <strong>原生网络流量分析器、HTTPS 抓包调试与可编程网络工作台</strong>
</p>

<p align="center">
  洞察每一条网络连接，抓包解密与配置化改写桌面及手机 HTTPS / RPC 流量，解析 Protobuf 载荷，诊断出口与 DNS，实时掌控分流策略 —— 采用纯 Rust、GPU 加速原生渲染与分层插件化架构打造。
</p>

<p align="center">
  <a href="https://github.com/nick2781/vela/releases/latest"><strong>下载最新版本</strong></a> ·
  <a href="https://nick2781.github.io/vela/docs/zh-CN/"><strong>文档站</strong></a> ·
  <a href="https://github.com/nick2781/vela/releases">更新日志</a> ·
  <a href="docs/PLUGINS.md">插件规范</a> ·
  <a href="README.md">English</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/activity-dark.png" />
    <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/activity-light.png" />
    <img src="docs/screenshots/activity-light.png" width="100%" alt="Vela Activity 实时流量概览" />
  </picture>
</p>

> **正在积极开发中**：Vela 目前仍处于快速迭代阶段。macOS（Apple Silicon 与 Intel）签名版已可用于日常使用，覆盖实时流量分析、桌面/手机 HTTPS 与 RPC 抓包、声明式 YAML Mock/Rewrite、连通性诊断及策略分流；更多协议解析插件与完整的 Windows 桌面端支持仍在持续完善中。

## 平台支持现状

| 平台 | 当前状态 | 说明 |
| --- | --- | --- |
| **macOS**（Apple Silicon & Intel） | **已可用** | 提供 `arm64` / `x64` 双架构签名 DMG，内置高性能路由引擎、菜单栏实时速率、系统代理与 TUN 模式提权服务，以及独立 Dock 图标的 `Vela Dashboard.app`。 |
| **Windows** | **开发中** | 与 macOS 共享同一套跨平台 Rust + GPUI 原生内核与界面架构，系统代理接管、TUN 服务集成及安装包构建正在积极完善中。 |

---

## 为什么选择 Vela

现代桌面与移动应用每分钟都在发起大量网络连接。**Vela** 将原生高速的**实时流量分析、HTTPS / RPC MITM 抓包调试、声明式 YAML 流量改写与智能策略路由**合为一体，围绕**流量分析（Analysis）**、**抓包与诊断（Inspect）**、**分流与策略（Routing）**三大核心构建，采用分层插件化架构 —— 零 Electron 开销，原生轻快。

- **全景流量可见性**：实时掌握桌面应用、后台进程与局域网手机设备的网络活动，按进程、设备、域名、应用层协议（`HTTPS`、`HTTP`、`QUIC`、`DNS`、`TCP`、`UDP`）和分流策略清晰呈现，并持久化保存 30 天历史流量。
- **桌面 & 手机 HTTPS 抓包调试**：内置纯 Rust HTTPS 解密代理与本地根证书；手机扫码或访问 `http://vela.ca` 即可安装证书，支持结构化 Query / Headers 键值表、JSON 自动美化、原始报文、**Map Local 本地 Mock**、**Header/URL 改写**、**弱网模拟**以及 **HAR 1.2 导出**。
- **独立 Dashboard 工作台**：`⌘⇧D` 一键呼出独立窗口 **Vela Dashboard**，拥有专属 Dock 图标、内嵌 `Capture` 抓包视图、窗口置顶及 15 列自由拖拽定制。
- **纯原生 Apple macOS 体验**：Rust + GPU 加速 GPUI 渲染，统一 Apple HIG 设计 Token，明暗双主题自然融入 macOS，常驻菜单栏轻巧流畅。

---

## 核心特性

### 1. 流量分析（Analysis）—— 实时监控、历史统计与稳定性
- **Activity 仪表盘**：一眼掌握实时上传/下载速率、直连与分流占比、活跃连接数、内核内存占用，以及带格式化悬浮提示的 1 分钟 / 5 分钟吞吐趋势图。
- **请求列表、设备维度与一键 `连接 → MITM`**：按**进程**、**域名**及**局域网设备（Device）**快速筛查连接；在请求详情中一键添加 **`DIRECT` / 当前策略 / `REJECT` 规则并重载**，或在连接行右键一键**加入 MITM 抓包**。
- **30 天历史流量与节点稳定性**：提供今日 / 近 7 天每日流量趋势、进程与域名排行，并在策略页与历史页记录各节点的平均延迟、抖动与成功率。
- **菜单栏实时监控**：Retina 矢量托盘图标叠加 `R / G / D` 模式角标，可选双行 `KB/s` / `MB/s` 实时速率；点击任意活跃进程即可直达其连接详情。

### 2. 抓包与诊断（Inspect）—— HTTPS MITM、改写模拟与连通性检测

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/capture-dark.png" />
    <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/capture-light.png" />
    <img src="docs/screenshots/capture-light.png" width="100%" alt="Vela Capture & MITM 抓包与解密工作台" />
  </picture>
</p>

- **桌面、手机 & iOS 模拟器 HTTP/1.1、HTTP/2 与 gRPC 抓包（纯 Rust MITM）**：内置 `rcgen` + `rustls` + `hyper` 本地抓包代理，支持顶栏或菜单栏（`⇧⌘C`）一键启停；通过 ALPN `h2` / `http/1.1` 协商实现原生 **HTTP/2** 与 **gRPC** 解密，完整保留 `grpc-status` / `grpc-message` 响应 Trailers；手机扫码或访问 `http://vela.ca` 下载 `.crt` / `.cer` 根证书，支持本机 macOS 与运行中的 **Xcode iOS 模拟器**一键安装信任根证书、自动识别抓包来源的本机 App 进程，以及按域名白名单精准解密（或一键 `解密全部 (*)`）。
- **内置 HTTP 与 gRPC 客户端（`抓包 → 客户端`）**：直接在 Vela 内构造并发送 HTTP/HTTPS 与原生 HTTP/2 gRPC Unary 调用（支持 `https://` TLS+ALPN `h2` 与 `http://` h2c），自动读取已加载 `.proto` 方法列表并生成请求 JSON 骨架，支持自定义 Metadata/Header、解码 JSON 树结果，以及在抓包列表右键**在客户端中打开**。
- **结构化过滤 DSL、列排序、`.vela` 会话归档与插件驱动检视器**：支持组合式结构化过滤 DSL（`status:>=400`、`duration:>500ms`、`protocol:grpc`、`has:rewrite`、`!host:telemetry.*`）、正则（`.*`）与一键**全文（Body）**检索；点击 **Status / Size / Duration / URL** 列头自由排序；支持通用 **SSE (`text/event-stream`)** 事件时间线（命中 OpenAI / Anthropic / Gemini 时自动聚合 AI 对话）、专属 **`JWT`** 与 **`GraphQL`** 检视页签及 **WebSocket** 帧时间线；支持无损 **`.vela` 会话归档**（完整保存流帧、HTTP/2 Trailers、解码正文与规则追踪）、**HAR 1.2**、实时**断点**、**Diff** 与脱敏诊断 **Bundle**。
- **声明式 YAML 规则包（`map_local` 与 `delay_ms`）与 Protobuf / gRPC 解析**：可将当前过滤条件一键转为**声明式 YAML 规则包**（`~/.vela/rules.d/*.yaml` 与 Agent 临时 TTL 规则），支持请求/响应头、Query、URL 正则、Body 与 RFC 7396 `json_patch` 改写、原生 **`map_local` 本地文件映射**（自动安全识别 MIME）与 **`delay_ms` 延迟注入**（支持 `map_local` / `mock` / `response`）、在线**模拟测试台（Test Bench）**、**规则管线追踪（Pipeline Trace）**与**改写前后对比（Before / After）**；内置纯 Rust **Protobuf / RPC 解码插件**（无需外部 `protoc`），导入 `.proto` 目录即可自动解码 gRPC 与 HTTP+Protobuf 载荷，并直接用 `json_patch` 在线改写 Protobuf 二进制响应。
- **9 款常驻内置 Rust 插件、编解码工具箱与任意语言外部插件 SDK**：Vela 一切皆插件 —— 在统一 **插件（Plugins）** 目录（`全部` | `内置` | `自定义`）中以清晰的 **`内置`** 与 **`自定义`** 徽章区分来源，内置能力**零 Python / Node.js 依赖**。全部 **9 款内置 Rust 插件**（**流量抓包与 MITM** `vela.capture`、**策略分流引擎** `vela.routing`、**连通性诊断** `vela.diagnostics`、**声明式 YAML 规则包** `vela.rules.yaml`、**Protobuf / RPC 解码器** `vela.decoder.protobuf`、通用 **SSE 解码器** `vela.decoder.sse`、**JWT 检视器** `vela.decoder.jwt`、**GraphQL 检视器** `vela.decoder.graphql`，以及驱动 **`工具箱`** 侧边栏工作台的 **编解码工具箱** `vela.tools.codec`，涵盖 URL、Base64、JWT 编解码/验签/签发、JSON、时间戳与 Hash/HMAC）均作为常驻核心模块开箱即用；同时支持通过 `vela plugin new <name> --lang rust|go|node|python|shell` 与 [`plugins/`](plugins/) 多语言 SDK 示例用**任意语言**编写可自由启停、支持实时遥测与 `mtime` 自动热重载的自定义外部 JSON-RPC 插件。
- **连通性诊断（Connectivity）**：独立诊断页面，并排对比 **Proxy vs. Direct** 出口 IP、ASN 与归属地，支持指定任意策略组或节点测速、12 项分类服务连通性矩阵、自定义 URL 探测与一键复制诊断报告。

### 3. 独立 Vela Dashboard（`⌘⇧D`）

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/dashboard-dark.png" />
    <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/dashboard-light.png" />
    <img src="docs/screenshots/dashboard-light.png" width="100%" alt="Vela Dashboard 独立实时监控窗口" />
  </picture>
</p>

- **专属应用与 Dock 图标**：独立进程运行并拥有专属 Dock 图标（`Vela Dashboard`），集成 **Recent**、**Active**、**Capture**、**Traffic**、**DNS & cache** 与 **Logs** 视图。
- **15 列自由开关与拖拽排序**：自由勾选**出站节点**、**规则匹配内容**、**总流量**、**入站方式**、**目标 IP**、**来源地址**等列，直接拖拽表头调整顺序并自动记忆。
- **协议识别与结构化检索**：自动高亮 **HTTPS**、**HTTP**、**QUIC**、**DNS**、**TCP**、**UDP** 标签，支持 `host:`、`process:`、`rule:`、`policy:` 检索与一键暂停流式刷新。

### 4. 分流与策略（Routing）—— 策略引擎、规则、DNS 与配置管理
- **系统代理、TUN 模式与环境自动化**：一键接管系统代理并支持**系统代理守护**；托管提权 **TUN 模式**覆盖终端与系统服务；支持按 Wi-Fi SSID、网关或网络接口自动切换模式。
- **规则引擎与策略测速**：内置交互式 **Rule Tester**、规则与 Rule Providers 管理、策略组并发测速及稳定性记录，全面兼容主流 YAML 路由配置。
- **实时 DNS 查询流、缓存与 Hosts**：实时观测 DNS 解析流、发起按记录类型的 DNS 查询、刷新 FakeIP / DNS 缓存、图形化编辑本地 Hosts，并支持实时日志筛选导出。
- **内置多标签配置编辑器**：同屏编辑基础 YAML、Merge 覆写与 JavaScript 覆写脚本，实时预览生效配置，保存前自动校验并在失败时保持原配置，支持只读迁移外部本地配置。

### 5. AI-Friendly 命令行（`vela`）、无头守护进程（`vela daemon`）与原生 MCP Server（`vela mcp`）
在 **设置 → 命令行工具** 中一键将 `vela` 链接至 `PATH`（直接指向 `Vela.app` 内置的零 UI 轻量 `vela-cli` 二进制），或直接一行命令安装独立 CLI 二进制：

```bash
curl -fsSL https://raw.githubusercontent.com/nick2781/vela/main/scripts/install-cli.sh | sh
```

#### 原生 stdio MCP Server（Claude Code / Cursor / Antigravity）

Vela 内置零开销原生 stdio MCP Server（`vela mcp`，`protocolVersion: "2024-11-05"`），直连本地 `vela-ctl.sock` 暴露 11 个实时网络调试与接口调用工具（`vela_status`、`vela_capture_list`、`vela_capture_inspect`、`vela_capture_replay`、`vela_client_http`、`vela_client_grpc`、`vela_rule_apply_ttl`、`vela_rule_list`、`vela_rule_clear_ephemeral`、`vela_proto_decode`、`vela_route_check`）：

```json
{
  "mcpServers": {
    "vela": {
      "command": "vela",
      "args": ["mcp"]
    }
  }
}
```

也可以在 Claude Code 中一行注册：`claude mcp add vela -- vela mcp`。

#### 内置插件、多语言 SDK 与常用 CLI 命令

在终端、自动化脚本或 AI 编程助手中直接与运行中的 Vela 通信，全面支持 `--json` 结构化输出、不重复启动内核，并内置带 SHA-256 校验的 `vela update` 自更新能力：

```bash
# 无头守护进程、运行状态与环境体检
vela daemon --capture-port 9098 --mitm --json
vela status --json
vela doctor --json

# 内置 HTTP 与原生 HTTP/2 gRPC 客户端
vela call http POST https://api.example.com/v1/orders -H "Content-Type: application/json" -d '{"ok":true}' --json
vela call grpc-methods --json
vela call grpc https://rpc.example.test:443 user.v1.UserService/GetProfile -d '{"userId":"u_42"}' --json

# 分流与代理（模式、系统代理、TUN、策略、规则、DNS、连通性）
vela route mode rule
vela route proxy on
vela route policy list --json
vela route rule test example.com --json
vela route dns query github.com --json
vela route check --url https://api.github.com --json

# 抓包与调试（HTTPS/H2/gRPC/SSE/WS、重放断言、.vela 会话归档、断点、脱敏诊断包、HAR）
vela capture on --takeover
vela capture watch --host api.example.com --status 5xx --json
vela capture wait --host api.example.com --path /v1/checkout --timeout 30 --json
vela capture list --stream --process Cursor --json
vela capture show 7 --json
vela capture replay 7 --assert "status=200" --assert "max_ms=500" --assert "json.ok=true" --json
vela capture export-session ./incident.vela --json
vela capture import-session ./incident.vela --json
vela capture bundle 7
vela capture breakpoint add "*/v1/pay*" -X POST
vela capture diff 4 3 --json
vela capture import session.har --json
vela capture simulator install-ca --json
vela capture mock add "*/v1/flags*" --group Staging --body '{"beta":true}'

# 声明式 YAML 规则包（校验、模拟测试、持久化或 Agent 临时 TTL 注入）
vela rules list --json
vela rules validate ./checkout-debug.yaml --json
vela rules test ./checkout-debug.yaml -X POST --url https://api.example.com/v1/checkout --json
vela rules apply ./checkout-debug.yaml --ephemeral --ttl 15m --json
vela rules clear-ephemeral --json

# 插件化管理（9 款常驻内置 Rust 插件 + 可启停任意语言外部 SDK 与 Protobuf 注册表）
vela plugin list --json
vela plugin inspect vela.tools.codec --json
vela plugin new my-plugin --lang rust --install --link --json   # rust | go | node | python | shell
vela plugin install ./plugins/header-tagger-node --link --json
vela plugin disable ext.header-tagger-node --json
vela plugin enable ext.header-tagger-node --json
vela plugin protobuf apply ./protobuf.yaml --json

# 流量分析（实时流式监听、连接列表与历史统计）
vela traffic watch --process curl --json
vela traffic requests --process curl --json
vela traffic history --days 7 --json

# 原生 MCP Server、AI Agent Skill 一键安装与独立 CLI 自更新
vela mcp
vela skill --install
vela update --check --json
vela update
```

---

## 原生桌面体验

| 快捷键（macOS） | 功能 |
| --- | --- |
| `⌘K` | 打开命令面板（快速切页、切换模式与配置） |
| `⌘1`–`⌘9` | 快速在分析、抓包与分流页面之间切换 |
| `⌘O` | 打开 / 聚焦主窗口（同步显示于菜单栏） |
| `⇧⌘D` | 打开 / 聚焦独立 **Vela Dashboard** |
| `⇧⌘P` / `⇧⌘T` / `⇧⌘C` | 快速切换 **系统代理** / **TUN 模式** / **抓包代理** |
| `⌘,` | 打开设置 |
| `⌘/` | 打开快捷键速查弹窗 |
| `⌘W` | 关闭当前窗口（Vela 继续常驻菜单栏 / 托盘运行） |

- **跨平台 Rust + GPUI 原生底座**：单一原生代码库，当前优先交付 macOS 体验并持续推进 Windows 平台完善。
- **双语与系统外观跟随**：支持浅色 / 深色主题自动跟随系统，以及英文 / 简体中文即时切换。
- **无感应用内更新**：后台静默检查更新并校核 SHA-256，重启后自动恢复此前的接管与窗口状态。

---

## 快速开始

1. 前往 [GitHub Releases](https://github.com/nick2781/vela/releases/latest) 下载对应架构的 macOS 安装包（或独立 CLI 二进制）：
   - **Apple Silicon（M1 / M2 / M3 / M4）**：`Vela-<version>-macos-arm64.dmg` · 独立 CLI：`vela-cli-<version>-macos-arm64`
   - **Intel Mac**：`Vela-<version>-macos-x64.dmg` · 独立 CLI：`vela-cli-<version>-macos-x64`
2. 打开 DMG 并将 **Vela** 拖入 **Applications（应用程序）**，启动后内置分流内核会自动就绪。
3. 无需导入任何订阅即可直接在 **Capture & MITM** 开启本机或手机 HTTPS 抓包调试；若需要规则分流，可在 **Profiles（配置）** 中导入本地 YAML 或远程配置，并在顶部栏或菜单栏开启 **System Proxy** 或 **TUN Mode**。
4. 按下 `⌘⇧D` 打开 **Vela Dashboard** 进行深度实时请求分析。

---

## 开发与构建

- [更新日志 (CHANGELOG)](CHANGELOG.md) · [架构与规格说明](docs/SPEC.md)
- [工程规范](AGENTS.md) · [实现说明](docs/IMPLEMENTATION.md)
- 运行离线 Mock 预览：`cargo run --locked -p vela-app -- --mock`
- 运行工作区检查：`cargo clippy --locked --workspace --all-targets -- -D warnings && cargo test --locked --workspace`
- 本地打包 macOS DMG：`bash scripts/package-macos.sh arm64`（或 `x86_64`）
