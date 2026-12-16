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
  <strong>Native Network Traffic Analyzer, HTTPS Debugger &amp; Programmable Network Workbench</strong>
</p>

<p align="center">
  Inspect every connection, decrypt &amp; rewrite desktop and mobile HTTPS/RPC traffic, decode Protobuf payloads, diagnose egress &amp; DNS, and steer network policies in real time — built natively in Rust with GPU-accelerated rendering and a modular plugin architecture.
</p>

<p align="center">
  <a href="https://github.com/nick2781/vela/releases/latest"><strong>Download Latest Release</strong></a> ·
  <a href="https://nick2781.github.io/vela/docs/"><strong>Documentation</strong></a> ·
  <a href="https://github.com/nick2781/vela/releases">Release Notes</a> ·
  <a href="docs/PLUGINS.md">Plugin Spec</a> ·
  <a href="README.zh-CN.md">简体中文</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/activity-dark.png" />
    <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/activity-light.png" />
    <img src="docs/screenshots/activity-light.png" width="100%" alt="Vela Activity Overview" />
  </picture>
</p>

> **Active Development**: Vela is under active development and evolving rapidly. Signed macOS releases (Apple Silicon & Intel) are ready for daily use — covering real-time traffic analysis, local/mobile HTTPS & RPC capture, declarative YAML mocking/rewriting, connectivity diagnostics, and policy-based routing — while additional protocol plugins and full Windows desktop support remain in active development.

## Platform Status

| Platform | Status | Notes |
| --- | --- | --- |
| **macOS** (Apple Silicon & Intel) | **Available** | Signed `arm64` / `x64` DMG releases with bundled routing engine, menu bar rate monitor, System Proxy & TUN Mode helper, and dedicated `Vela Dashboard.app` Dock icon. |
| **Windows** | **In Development** | Built on the same cross-platform Rust + GPUI core; native Windows system proxy integration, TUN service management, and packaged installers are actively in progress. |

---

## Why Vela

Modern desktop and mobile apps generate hundreds of background connections every minute. **Vela** brings together a native **real-time traffic analyzer, HTTPS/RPC MITM debugger, declarative YAML rewrite engine, and policy-based routing core** — organized into three clear pillars (**Analysis**, **Inspect**, and **Routing**) on a modular plugin architecture with zero Electron overhead.

- **Complete Traffic Visibility**: Track every app, background daemon, and LAN mobile device in real time, broken down by process, device, host, protocol (`HTTPS`, `HTTP`, `QUIC`, `DNS`, `TCP`, `UDP`), and routing policy — plus persistent 30-day traffic history.
- **Desktop & Mobile HTTPS Debugging**: Decrypt allowlisted HTTPS domains with a local Rust CA, scan a QR code or open `http://vela.ca` on iOS/Android to install the certificate, inspect structured Query / Headers / formatted JSON / Raw HTTP, mock responses (Map Local), rewrite headers/URLs, simulate weak mobile networks, and export **HAR 1.2**.
- **Dedicated Dashboard Experience**: Launch **Vela Dashboard** (`⌘⇧D`) as an independent macOS window with its own Dock icon, live `Capture` tab, always-on-top pinning, and 15 drag-reorderable columns.
- **Native Apple macOS Craft**: Written in Rust with GPU-accelerated GPUI rendering, unified Apple HIG design tokens, crisp Light & Dark themes, and a lightweight Retina menu bar monitor.

---

## Core Capabilities

### 1. Analysis — Real-Time Traffic, History & Stability
- **Live Activity Overview**: Monitor live upload/download throughput, cumulative traffic split, active sessions, core memory footprint, and interactive 1-minute / 5-minute sparklines with formatted tooltips.
- **Requests, Device Facet & One-Click `Connections → MITM`**: Browse live and closed connections across **Process**, **Domain**, and **LAN Device** dimensions. Inspect full socket details, apply one-click **`DIRECT` / Policy / `REJECT` & Reload** rules, or right-click any row to **Add Host to MITM & Capture** immediately.
- **30-Day Traffic History & Node Stability**: Review Today and Last 7 Days daily traffic breakdowns, top processes and domains, and per-node stability metrics (average latency, jitter, and success rate).
- **Menu Bar Live Monitor**: Unobtrusive Retina vector tray icon with `R / G / D` mode badge and optional dual-line `KB/s` / `MB/s` rates. Click any active process to jump directly to its connections.

### 2. Inspect — HTTPS MITM Capture, Debugging & Diagnostics

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/capture-dark.png" />
    <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/capture-light.png" />
    <img src="docs/screenshots/capture-light.png" width="100%" alt="Vela Capture & MITM Inspector" />
  </picture>
</p>

- **Local, Mobile & iOS Simulator HTTP/1.1, HTTP/2 & gRPC Capture (Pure Rust MITM)**: Built-in `rcgen` + `rustls` + `hyper` capture proxy toggled right from the top bar or menu bar (`⇧⌘C`). Negotiates ALPN `h2` and `http/1.1` for native **HTTP/2** and **gRPC** MITM with preserved response trailers (`grpc-status`, `grpc-message`), scans a QR code or visits `http://vela.ca` on iOS/Android to download the Root CA (`.crt` / `.cer`), installs & trusts the Root CA on macOS or running **Xcode iOS Simulators** in one click, attributes captures to their source Mac app/process, and controls decryption via a safe domain allowlist (or one-click `Decrypt All (*)`).
- **Built-in HTTP & gRPC Client (`Capture → Client`)**: Craft and send HTTP/HTTPS or native HTTP/2 gRPC unary calls directly inside Vela (`https://` TLS+ALPN `h2` or `http://` h2c) with a `.proto` method picker that auto-fills request JSON skeletons, custom metadata/headers, decoded JSON Tree responses, and right-click **Open in Client** from any captured row.
- **Structured Filter DSL, Column Sorting, `.vela` Sessions & Plugin-Driven Inspectors**: Search captures with composable DSL tokens (`status:>=400`, `duration:>500ms`, `protocol:grpc`, `has:rewrite`, `!host:telemetry.*`), regex (`.*`), and one-click **Body** full-text search; click **Status / Size / Duration / URL** headers to sort; inspect general-purpose **SSE (`text/event-stream`)** timelines (plus automatic AI transcript aggregation for OpenAI / Anthropic / Gemini), dedicated **`JWT`** and **`GraphQL`** inspector tabs, and **WebSocket** frame timelines; save/open lossless **`.vela` session archives** (preserving frames, HTTP/2 trailers, decoded bodies, and rule traces) alongside **HAR 1.2**, live **Breakpoints**, **Diff**, and redacted diagnostic **Bundles**.
- **Declarative YAML Rules (`map_local` & `delay_ms`) & Protobuf/gRPC Decoding**: Promote any filter to a declarative **YAML Rule Pack** (`~/.vela/rules.d/*.yaml` or ephemeral Agent TTL packs) with request/response header/query/URL-regex/body rewrites, RFC 7396 `json_patch`, **`map_local` local file serving** (with safe MIME auto-detection), **`delay_ms` latency injection** on `map_local`/`mock`/`response`, an interactive dry-run **Test Bench**, **Pipeline Trace**, and **Before / After** body diffs. Point the built-in **Protobuf / RPC Decoder** plugin at your `.proto` directories (pure Rust `protox` + `prost-reflect`, zero external `protoc`) to auto-decode gRPC & HTTP+Protobuf payloads and apply live `json_patch` rewrites directly on binary Protobuf traffic.
- **9 Always-On Built-in Rust Plugins, Codec Toolbox & Any-Language External SDK**: Everything in Vela is modeled as a plugin — unified in one **Plugins** catalog (`All` | `Built-in` | `Custom`) with clean **`Built-in`** and **`Custom`** badges and zero Python/Node runtime required. All **9 Built-in Rust Plugins** (**Traffic Capture & MITM** `vela.capture`, **Policy Routing Engine** `vela.routing`, **Network Diagnostics** `vela.diagnostics`, **Declarative YAML Rule Packs** `vela.rules.yaml`, **Protobuf / RPC Decoder** `vela.decoder.protobuf`, general-purpose **SSE Decoder** `vela.decoder.sse`, **JWT Inspector** `vela.decoder.jwt`, **GraphQL Inspector** `vela.decoder.graphql`, and **Codec Toolbox** `vela.tools.codec` powering the **`Tools`** sidebar workbench for URL, Base64, JWT Encode/Decode/Sign, JSON, Timestamp & Hash/HMAC) run as always-on core modules. Extend Capture & Rewrite with toggleable **Custom External Plugins** in **any language** (`Rust`, `Go`, `Node.js`, `Python`, `Shell`) via `vela plugin new <name> --lang rust|go|node|python|shell` and the runnable SDK examples in [`plugins/`](plugins/) with live telemetry and automatic `mtime` hot reload.
- **Connectivity Diagnostics**: Dedicated diagnostic workspace comparing **Proxy vs. Direct** exit IP, ASN, and geolocation, testing any specific policy group or node, checking 12 categorized services, probing custom URLs, and copying structured diagnostic reports.

### 3. Independent Vela Dashboard (`⌘⇧D`)

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/dashboard-dark.png" />
    <source media="(prefers-color-scheme: light)" srcset="docs/screenshots/dashboard-light.png" />
    <img src="docs/screenshots/dashboard-light.png" width="100%" alt="Independent Vela Dashboard" />
  </picture>
</p>

- **Dedicated App & Dock Presence**: Runs with its own Dock icon (`Vela Dashboard`) and independent window lifecycle — featuring **Recent**, **Active**, **Capture**, **Traffic**, **DNS & cache**, and **Logs** tabs.
- **15 Customizable, Drag-Reorderable Columns**: Toggle **Outbound**, **Rule Payload**, **Total Traffic**, **Inbound**, **Dest IP**, **Source**, and more, and drag any column header to reorder with automatic persistence.
- **Protocol Classification & Structured Filtering**: Automatically tags **HTTPS**, **HTTP**, **QUIC**, **DNS**, **TCP**, and **UDP** traffic with structured queries (`host:`, `process:`, `rule:`, `policy:`) and instant stream pause.

### 4. Routing — Policy Engine, Rules, DNS & Profiles
- **System Proxy, TUN Mode & Context Automation**: Clean HTTP/HTTPS/SOCKS5 takeover with optional **System Proxy Guard**, managed privileged **TUN Mode** for CLI tools and daemons, and automatic mode switching by Wi-Fi SSID, gateway IP, or interface.
- **Rule Engine & Policy Benchmarking**: Interactive **Rule Tester**, searchable rule & Rule Provider management, concurrent policy delay benchmarking with live stability recording, and full standard YAML profile compatibility.
- **Live DNS Stream, Cache & Hosts**: Observe real-time DNS queries, run ad-hoc lookups, flush FakeIP / DNS caches, edit local Hosts overrides, and stream or export filtered engine logs.
- **Side-by-Side Profile Editor**: Edit base YAML, global/per-profile merge overrides, and JavaScript transform scripts with live effective-YAML preview, pre-apply validation with rollback safety, and read-only local profile migration.

### 5. AI-Friendly CLI (`vela`), Headless Daemon (`vela daemon`) & Native MCP Server (`vela mcp`)
Install the `vela` command into your `PATH` with one click from **Settings → Command-Line Tool** (links directly to the lightweight zero-UI `vela-cli` bundled inside `Vela.app`), or install the standalone CLI binary directly with one command:

```bash
curl -fsSL https://raw.githubusercontent.com/nick2781/vela/main/scripts/install-cli.sh | sh
```

#### Native stdio MCP Server (Claude Code / Cursor / Antigravity)

Vela ships with a zero-overhead native stdio MCP server (`vela mcp`, `protocolVersion: "2024-11-05"`) exposing 11 live debugging and API client tools (`vela_status`, `vela_capture_list`, `vela_capture_inspect`, `vela_capture_replay`, `vela_client_http`, `vela_client_grpc`, `vela_rule_apply_ttl`, `vela_rule_list`, `vela_rule_clear_ephemeral`, `vela_proto_decode`, `vela_route_check`) backed directly by `vela-ctl.sock`:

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

Or register in one command with Claude Code: `claude mcp add vela -- vela mcp`.

#### Built-in Plugins, Multi-Language SDK & CLI Commands

Talk to your running Vela instance from terminal scripts or AI coding agents with clean `--json` output, zero duplicate processes, and built-in SHA-256 verified self-updates (`vela update`):

```bash
# Overview, Headless Daemon & Health Diagnostics
vela daemon --capture-port 9098 --mitm --json
vela status --json
vela doctor --json

# Built-in HTTP & Native HTTP/2 gRPC Client
vela call http POST https://api.example.com/v1/orders -H "Content-Type: application/json" -d '{"ok":true}' --json
vela call grpc-methods --json
vela call grpc https://rpc.example.test:443 user.v1.UserService/GetProfile -d '{"userId":"u_42"}' --json

# Routing (mode, proxy, TUN, policies, rules, DNS, connectivity)
vela route mode rule
vela route proxy on
vela route policy list --json
vela route rule test example.com --json
vela route dns query github.com --json
vela route check --url https://api.github.com --json

# Capture (HTTPS/H2/gRPC/SSE/WS MITM, replay assertions, .vela sessions, breakpoints, bundle, HAR)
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

# Declarative YAML Rules (validate, dry-run test, apply file or ephemeral Agent TTL packs)
vela rules list --json
vela rules validate ./checkout-debug.yaml --json
vela rules test ./checkout-debug.yaml -X POST --url https://api.example.com/v1/checkout --json
vela rules apply ./checkout-debug.yaml --ephemeral --ttl 15m --json
vela rules clear-ephemeral --json

# Modular Plugins (9 Always-On Built-in Rust Plugins + Toggleable Any-Language External SDK)
vela plugin list --json
vela plugin inspect vela.tools.codec --json
vela plugin new my-plugin --lang rust --install --link --json   # rust | go | node | python | shell
vela plugin install ./plugins/header-tagger-node --link --json
vela plugin disable ext.header-tagger-node --json
vela plugin enable ext.header-tagger-node --json
vela plugin protobuf apply ./protobuf.yaml --json

# Traffic (live watch, connections & history)
vela traffic watch --process curl --json
vela traffic requests --process curl --json
vela traffic history --days 7 --json

# Native MCP Server, AI Agent Skill & Self-Update
vela mcp
vela skill --install
vela update --check --json
vela update
```

---

## Native Desktop Experience

| Shortcut (macOS) | Action |
| --- | --- |
| `⌘K` | Open Command Palette (switch pages, modes, profiles, and actions) |
| `⌘1`–`⌘9` | Jump directly between Analysis, Inspect, and Routing pages |
| `⌘O` | Open / Focus Main Window (also shown in menu bar) |
| `⇧⌘D` | Open / Focus independent **Vela Dashboard** |
| `⇧⌘P` / `⇧⌘T` / `⇧⌘C` | Toggle **System Proxy** / **TUN Mode** / **Capture Proxy** |
| `⌘,` | Open Settings |
| `⌘/` | Open Keyboard Shortcuts reference |
| `⌘W` | Close active window (Vela stays running quietly in the menu bar / tray) |

- **Cross-Platform Rust + GPUI Foundation**: Single native codebase targeting macOS today and expanding to Windows.
- **Bilingual & Theme-Aware**: Automatic Light / Dark mode matching and instant English / Simplified Chinese switching.
- **Seamless In-App Updates**: Background update checks with SHA-256 verification, live download progress, and full state restoration after restart.

---

## Getting Started

1. Download the latest macOS DMG (or standalone CLI binary) from [GitHub Releases](https://github.com/nick2781/vela/releases/latest):
   - **Apple Silicon (M1 / M2 / M3 / M4)**: `Vela-<version>-macos-arm64.dmg` · CLI only: `vela-cli-<version>-macos-arm64`
   - **Intel Mac**: `Vela-<version>-macos-x64.dmg` · CLI only: `vela-cli-<version>-macos-x64`
2. Open the DMG and drag **Vela** into **Applications**. The routing engine is bundled and starts automatically.
3. Start local or mobile HTTPS debugging immediately from **Capture & MITM** (no routing profile required), or import a local YAML / remote URL in **Profiles** and enable **System Proxy** or **TUN Mode** from the top bar or menu bar.
4. Press `⌘⇧D` to launch **Vela Dashboard** for deep live request inspection.

---

## Development

- [Changelog](CHANGELOG.md) · [Architecture & Specification](docs/SPEC.md)
- [Engineering Guidelines](AGENTS.md) · [Implementation Notes](docs/IMPLEMENTATION.md)
- Launch offline mock preview: `cargo run --locked -p vela-app -- --mock`
- Run workspace checks: `cargo clippy --locked --workspace --all-targets -- -D warnings && cargo test --locked --workspace`
- Build macOS DMG locally: `bash scripts/package-macos.sh arm64` (or `x86_64`)
