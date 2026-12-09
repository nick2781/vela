<p align="center">
  <img src="assets/macos/vela-app.png" width="96" height="96" alt="Vela" />
</p>

<h1 align="center">Vela</h1>

<p align="center">
  <strong>Native Desktop Network Toolbox &amp; Real-Time Traffic Analyzer</strong>
</p>

<p align="center">
  Inspect every connection, visualize live throughput, debug DNS &amp; routing rules, and take complete control of your device's network traffic — powered by the <strong>Mihomo (Clash.Meta)</strong> routing kernel and built natively in Rust with GPU-accelerated rendering.
</p>

<p align="center">
  <a href="https://github.com/nick2781/vela/releases/latest"><strong>Download Latest Release</strong></a> ·
  <a href="https://github.com/nick2781/vela/releases">Release Notes</a> ·
  <a href="docs/SPEC.md">Architecture</a> ·
  <a href="README.zh-CN.md">简体中文</a>
</p>

> **Active Development**: Vela is currently under active development and evolving rapidly. Signed macOS releases (Apple Silicon & Intel) are ready for daily use, while parts of the traffic analysis suite (such as deeper inspection and advanced analytics) and full Windows desktop support are actively being built.

## Platform Status

| Platform | Status | Notes |
| --- | --- | --- |
| **macOS** (Apple Silicon & Intel) | **Available** | Signed `arm64` / `x64` DMG releases with bundled Mihomo core, menu bar rate monitor, System Proxy & Enhanced Mode (TUN) helper, and dedicated `Vela Dashboard.app` Dock icon. |
| **Windows** | **In Development** | Built on the same cross-platform Rust + GPUI core; native Windows system proxy integration, TUN service management, and packaged installers are actively in progress. |

---

## Why Vela

Modern desktop apps generate hundreds of background connections every minute. **Vela** pairs the battle-tested **Mihomo (Clash.Meta)** traffic-routing and rule-splitting kernel with an always-ready native **traffic analysis and network debugging workspace** — zero Electron overhead, built for native speed and clarity.

- **Complete Traffic Visibility**: See what every app and background daemon is connecting to in real time, broken down by process, host, protocol (`HTTPS`, `HTTP`, `QUIC`, `DNS`, `TCP`, `UDP`), and routing policy.
- **Dedicated Dashboard Experience**: Launch **Vela Dashboard** (`⌘⇧D`) as an independent macOS window with its own Dock icon, always-on-top pinning, and fully customizable columns.
- **Precision Traffic Engineering**: Steer, test, benchmark, and audit network traffic using flexible rule sets, policy groups, local overrides, and environment-aware automation.
- **Native Performance**: Written in Rust with a GPU-accelerated GPUI interface, crisp Light & Dark themes, and a lightweight Retina menu bar monitor.

---

## Core Capabilities

### Real-Time Traffic Analysis & Activity Overview
- **Live Activity Bento**: Monitor real-time upload/download throughput, cumulative traffic breakdown (Direct vs. Routed), active connections, core memory footprint, and 1-minute / 5-minute sparklines at a glance.
- **Traffic Rankings**: Identify top bandwidth consumers immediately across **Process**, **Domain**, and **Policy** dimensions, complete with native macOS application icons.
- **Menu Bar Live Monitor**: Keep an unobtrusive Retina vector status indicator in your menu bar with `R / G / D` mode badge and optional dual-line `KB/s` / `MB/s` throughput readouts. Click any active process in the menu bar to jump straight into its live traffic.

### Independent Vela Dashboard (`⌘⇧D`)
- **Dedicated App & Dock Presence**: Runs with its own Dock icon (`Vela Dashboard`) and independent window lifecycle — keep it on a secondary monitor or pinned above your IDE while debugging.
- **15 Customizable, Drag-Reorderable Columns**: Tailor your connection table on the fly via the toolbar column picker or by right-clicking the table header. Toggle **Outbound**, **Rule Payload**, **Total Traffic**, **Inbound**, **Dest IP**, **Source**, and more — and drag any column header to reorder with automatic persistence.
- **Protocol Classification & Structured Filtering**: Automatically classifies traffic into color-coded **HTTPS**, **HTTP**, **QUIC**, **DNS**, **TCP**, and **UDP** badges. Filter instantaneously using structured queries (`host:`, `process:`, `rule:`, `policy:`) or pause the stream to inspect fast-moving requests.
- **Deep Request Inspector**: Examine full socket details (timestamps, duration, source/destination endpoints, inbound type, routing chain, matched rule & payload), terminate active connections, copy addresses, or generate ready-to-paste rule drafts in one click.

### Network Takeover & Automated Steering
- **System Proxy & Bypass Control**: Take over standard HTTP/HTTPS/SOCKS5 traffic cleanly with automatic restoration on exit, optional **System Proxy Guard** to prevent external apps from overwriting settings, and customizable domain/wildcard/CIDR bypass lists.
- **Enhanced Mode (TUN)**: Capture traffic from CLI tools, system daemons, and apps that ignore system proxy settings via a managed privileged helper — without running the desktop UI as root.
- **Context-Aware Network Automation**: Automatically adapt outbound modes and takeover settings based on your current Wi-Fi SSID, default gateway IP, or active macOS network interface.

### Rule Engine, Testing & Policy Benchmarking (Powered by Mihomo)
- **Mihomo (Clash.Meta) Routing Kernel**: Traffic classification, rule evaluation, and multi-policy traffic splitting run on the bundled **Mihomo (Clash.Meta)** engine, giving you full compatibility with standard Mihomo rules, Rule Providers, and YAML configurations.
- **Interactive Rule Tester**: Enter any domain or IP address to preview rule evaluation order and verify which rule and policy will handle the request before traffic hits the wire.
- **Clean Rule Workspace**: Search and filter active rules by type or keyword, manage Rule Providers, and import, export, or clear custom rule sets from a streamlined actions menu.
- **Policy Groups & Latency Benchmarks**: Inspect policy chains, search across groups and endpoints, sort by latency, toggle compact card layouts, and run single-endpoint or concurrent batch delay tests.

### Network Diagnostics & Developer Utilities
- **DNS Query & Cache Control**: Run ad-hoc DNS lookups, inspect resolved records, and flush FakeIP / DNS resolver caches directly from the Dashboard or Logs & Tools.
- **Local Hosts Editor**: Override hostname resolution locally without editing system-wide `/etc/hosts` by hand.
- **Egress & Reachability Diagnostics**: Check active exit IP, ASN, geolocation, and endpoint reachability on demand.
- **LAN Device Debugging**: Expose an authenticated local HTTP/SOCKS5 endpoint on your LAN with a scannable QR code to inspect traffic from phones, tablets, or test devices.
- **Live Logbook**: Stream, search, filter by severity, and export real-time engine logs.

### Profiles, Overrides & Configuration Editor
- **Side-by-Side Configuration Workspace**: Edit base YAML configurations, global or per-profile YAML merge overrides, and JavaScript transform scripts alongside a live read-only effective configuration preview.
- **Safe Atomic Reloads**: Every edit is validated against the Mihomo core before applying; if validation fails, your last known working configuration remains active with inline line/column diagnostics.
- **Flexible Import & Export**: Import local YAML files, remote configuration URLs, or existing Clash Verge Rev workspaces (read-only migration without touching source files), and export the complete effective YAML at any time.

---

## Native Desktop Experience

| Shortcut (macOS) | Action |
| --- | --- |
| `⌘K` | Open Command Palette (switch pages, modes, profiles, and actions) |
| `⌘⇧D` | Open / Focus independent **Vela Dashboard** |
| `⌘,` | Open Settings |
| `⌘W` | Close active window (Vela stays running quietly in the menu bar / tray) |

- **Cross-Platform Rust + GPUI Foundation**: Single native codebase targeting macOS today and expanding to Windows.
- **Bilingual & Theme-Aware**: Automatic Light / Dark mode matching and instant English / Simplified Chinese switching.
- **Seamless In-App Updates**: Background update checks with SHA-256 verification, live download progress, and full state restoration after restart.

---

## Getting Started

1. Download the latest macOS DMG from [GitHub Releases](https://github.com/nick2781/vela/releases/latest):
   - **Apple Silicon (M1 / M2 / M3 / M4)**: `Vela-<version>-macos-arm64.dmg`
   - **Intel Mac**: `Vela-<version>-macos-x64.dmg`
2. Open the DMG and drag **Vela** into **Applications**. The routing engine is bundled and starts automatically.
3. Add a configuration in **Profiles** (local YAML or remote URL), then enable **System Proxy** or **Enhanced Mode** from the top bar or menu bar to start capturing and analyzing traffic.
4. Press `⌘⇧D` to launch **Vela Dashboard** for deep live request inspection.

---

## Development

- [Architecture & Specification](docs/SPEC.md)
- [Engineering Guidelines](AGENTS.md) · [Implementation Notes](docs/IMPLEMENTATION.md)
- Launch offline mock preview: `cargo run --locked -p vela-app -- --mock`
- Run workspace checks: `cargo clippy --locked --workspace --all-targets -- -D warnings && cargo test --locked --workspace`
- Build macOS DMG locally: `bash scripts/package-macos.sh arm64` (or `x86_64`)
