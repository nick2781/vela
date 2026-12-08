# Vela

**Vela** is a native desktop proxy and network observability client powered by **Mihomo (Clash.Meta)**, featuring a clean Surge-inspired interface, real-time traffic visualization, and effortless everyday proxy control.

> Built primarily for **macOS (Apple Silicon & Intel)** with signed, ready-to-use DMG releases; Windows support is in active development.

---

## Key Features

### 1. Flexible Proxy & Traffic Routing
- **Instant Outbound Mode Switching**: Switch between **Rule**, **Global**, and **Direct** modes from the window toolbar, menu bar, or command palette (`⌘K`).
- **System Proxy & Bypass Lists**: Toggle macOS System Proxy with automatic restoration on exit, optional **System Proxy Guard** to prevent external tampering, and customizable bypass lists for domains, wildcards, and private CIDRs.
- **Enhanced Mode (TUN)**: Enable Mihomo TUN full-device traffic capture on demand, with built-in privileged helper installation, updates, and uninstallation—no need to run the UI as root.
- **Network Automation**: Automatically switch outbound mode and System Proxy based on your current Wi-Fi SSID, default gateway IP, or active network service, with one-click capture of your current network environment.

### 2. Policy Groups & Latency Testing
- **Clear Policy View**: Inspect all policy groups and resolved proxy chains, search by name or protocol, expand/collapse all groups, sort by latency, switch compact layouts, and run single-node or concurrent batch delay tests.
- **Proxy Providers**: Monitor provider node counts, traffic usage, and timestamps with on-demand refreshes.
- **Quick Override Controls**: Jump directly into policy override editing or reset overrides with confirmation.

### 3. Live Traffic Observability & Standalone Dashboard
- **Activity Overview**: Real-time upload/download speeds, cumulative totals, active connections, core memory usage, and 1-minute / 5-minute throughput charts.
- **Requests & Inspector**: Search active and closed connections (`host:`, `process:`, `rule:`, `policy:`), pause live updates, close individual or all connections, and inspect matched rules, proxy chains, endpoints, and traffic—plus one-click address copy and rule draft generation.
- **Standalone Dashboard Window (`⌘⇧D`)**: Open as an independent or always-on-top window focused on live requests, **Process / Domain / Policy** traffic rankings, DNS tools, and logs. Click any active process from the menu bar to jump straight to its connections.

### 4. Rule Management, Testing & Import / Export
- **Browse & Filter**: Quickly filter active rules by type or keyword, clearly distinguishing direct, reject, and proxy policies, alongside Rule Provider management.
- **Rule Tester**: Enter any domain or IP to immediately preview the matched rule and target policy.
- **Import, Export & Clear**: Import rules directly into your active configuration, clear imported rules cleanly, or export all or filtered rules to standard Mihomo YAML.

### 5. Profile Management, Overrides & Migration
- **Multi-Profile Workspace**: Import HTTP(S) subscriptions (with quota and expiry display), local YAML files, or `clash://` / `vela://` subscription links. Rename, refresh, activate, reset overrides, or **export the full effective profile YAML** (including merged rules and policies).
- **Built-in Profile & Override Editor**: Edit base YAML, global/per-profile YAML merge overrides, and JavaScript override scripts side-by-side with a live read-only effective config preview. Automatically validates via Mihomo before applying and preserves the last working config if validation fails.
- **Import from Clash Verge Rev**: Read-only scan and one-click import of existing Clash Verge Rev profiles and overrides without modifying Clash Verge Rev's files.

### 6. Network Diagnostics & LAN Sharing
- **Egress IP & Service Probe**: Verify your active exit IP, geolocation, ASN, and reachability to common endpoints through the local proxy.
- **LAN Sharing**: Share an authenticated local HTTP proxy on your LAN with a QR code for quick mobile setup.
- **DNS, Local Hosts & Logs**: Built-in DNS lookup, FakeIP/DNS cache flushing, local Hosts override editing, and searchable, filterable, exportable live logs.

### 7. Native macOS Experience & Seamless Updates
- **Menu Bar Status Item**: Displays the Vela icon with an overlaid `D / R / G` mode badge and optional live dual-line upload/download rates. Automatically hides from the Dock when the main window closes while keeping the full top-left macOS application menu whenever the main window is open.
- **Light / Dark Themes & Bilingual UI**: High-contrast Light and Dark themes (with automatic System matching) and instant English / Simplified Chinese switching.
- **Keyboard Shortcuts & Automatic Updates**: `⌘K` Command Palette, `⌘,` Settings, `⌘⇧D` Dashboard, `⌘W` Close Window. Periodically checks for updates in the background, pre-downloads and verifies releases with a live progress bar and release notes, and restores your active proxy, Enhanced Mode, outbound mode, and Dashboard state automatically after restart.

---

## Getting Started (macOS)

1. Download the latest DMG for your Mac from [GitHub Releases](https://github.com/nick2781/vela/releases):
   - Apple Silicon (M1/M2/M3/M4): `Vela-<version>-macos-arm64.dmg`
   - Intel: `Vela-<version>-macos-x64.dmg`
2. Open the DMG and drag **Vela** into **Applications**. The Mihomo core is bundled and starts automatically on launch.
3. Open **Profiles** to import your subscription URL or local YAML file (or go to **Settings** to import from Clash Verge Rev), then choose your nodes in **Policy**.
4. Enable **System Proxy** or **Enhanced Mode (TUN)** from the toolbar or menu bar.

---

## Development & Documentation

- [Architecture & Specification](docs/SPEC.md)
- [Engineering Guidelines](AGENTS.md) · [Implementation Notes](docs/IMPLEMENTATION.md)
- Run offline mock demo: `cargo run --locked -p vela-app -- --mock`
- Package macOS DMG locally: `bash scripts/package-macos.sh arm64` (or `x86_64`)
