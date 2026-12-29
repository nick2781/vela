# Changelog

All notable changes to **Vela** are documented in this file.

## [2.1.0] - 2026-12-29
### Changed
- **Unified Bilingual Typography Token System**: Replaced all 137 stray hardcoded font sizes across `vela-ui` with canonical `tokens::text` & locale-calibrated `tokens::typography(locale)` scales (`SF Pro` vs `PingFang SC` `-0.5px` optical balance, keeping CJK badges `≥ 11.5px`), and fixed `gpui-kit::Button` internal `button_text_size` overrides so top-right toolbar buttons (`11.5px` ZH / `12px` EN) stay visibly refined and smaller than sidebar navigation (`13px` ZH / `13.5px` EN). Locked with an automated boundary check in `scripts/check-boundaries.py`.
- **Titlebar Vertical Dropdown Mode Switcher & Top-Right Map Color Key**: Converted the top titlebar outbound mode control (`Rule` / `Global` / `Direct`) into a compact dropdown button that opens a vertical selector menu, and moved the Overview map's role color legend (`Direct`, `Rule Exit`, `Relay`) to a vertical card in the top-right corner of the map.
- **Arc-Avoiding IP & Region Labels**: Upgraded map pill placement to test every Bezier route arc segment with exact slab intersection (`RectF::intersects_segment`) across 24 radial compass candidates, preventing IP/city labels from ever obscuring curved routing arcs (with clean hairline leaders when stepping clear of dense paths).
- **Overview Visual Polish**: Enhanced the `DIRECT` origin anchor ring, improved Light-mode continent dot contrast, centered role badge typography inside map pills, aligned legend columns & right-aligned connection counts, and localized throughput `下载` / `上传` labels in Chinese.

## [2.0.5] - 2026-12-29
### Changed
- **True `DIRECT` Origin Probing**: In `Rule` and `Direct` modes, Vela now probes the domestic `DIRECT` origin first (falling back to `ipwho.is` / `ipapi.co` overseas) so users behind corporate overseas gateways see their real physical `DIRECT` origin instead of collapsing onto an overseas gateway coordinate. `Global` mode honestly renders only the single `GLOBAL` exit without fabricating a `Direct → Rules` split comparison.
- **Role-Based Map Badges, Dedicated Color Palette & Color Key**: Reserved emerald green exclusively for `DIRECT` origins (`DIRECT`), paired with distinct blue/gold/orange accents for `RULE` exits (`RULE`), hollow rings + dashed legs for multi-hop transit hops (`RELAY`), and `GLOBAL` badges in Global mode — plus a compact top-left color key explaining each role at a glance.
- **Same-City Exit Aggregation (`同城聚合`)**: Distinct exit IPs landing in the same city (`< 18px`) now cluster cleanly into a single multi-ring beacon (`RULE · 🇸🇬 Singapore · 2 IPs`) while keeping each route and IP itemized in the bottom-left legend; when `DIRECT` and `RULE` share the exact same city, both roles gently offset apart with a visible transition arc.

## [2.0.4] - 2026-12-29
### Changed
- **Objective Exit-IP World Map Geolocation**: Removed node-name keyword guessing from the Overview world map. Active exits and multi-hop transit relays are now probed on demand via an isolated, short-lived Concord probe instance using per-node `listeners:` (`proxy: <node>`) to obtain real exit IPs, ISO country codes, cities, and `(latitude, longitude)` coordinates (cached by node config fingerprint for 6 hours).
- **Standby Darkened Map When Unprotected**: When both **System Proxy** and **TUN** are disabled (or the core is disconnected), the Overview world map now enters a calm standby state with only the dot-matrix map and muted local origin anchor — turning off exit blooms, routing arcs, flow comets, and idle animation frames. Keeping **TUN** enabled while **System Proxy** is off continues lighting active routes normally.
- **Collision-Free Route Legend & Status Pill**: Aligned the status pill to the bottom-right when the bottom-left active route legend (now displaying real exit IPs) is visible so they never collide at any window width.

## [2.0.3] - 2026-12-29
### Fixed
- **macOS `system` DNS Resolution in TUN Mode**: When Concord TUN Mode sets macOS `resolver #1` to `198.18.0.2`, macOS mirrors `198.18.0.2` into `/etc/resolv.conf`, causing profiles with `dns.nameserver: [system]` to fall back to public UDP DNS instead of the interface's real DHCP/corporate DNS. Vela now resolves real non-TUN macOS interface DNS servers from `scutil --dns`, automatically expands `system` DNS placeholders when staging TUN configs, and hot-reloads on network changes.
- **Vela Monitor (Dashboard) Empty in TUN Mode**: Fixed `dashboard-session.json` writing an empty controller secret while TUN Mode is active, which caused standalone **Vela Monitor** to receive `HTTP 401 Unauthorized` from Concord's authenticated loopback controller.

## [2.0.2] - 2026-12-28
### Fixed
- **No More Password Prompts on Routine App Updates for TUN Mode**: Decoupled `dev.vela.helper` from the app's release version into an independent `HELPER_PROTOCOL_VERSION` (`"1"`, backward-compatible with already-installed `2.0.0` / `2.0.1` helpers), so upgrading Vela no longer prompts for macOS administrator privileges unless the helper protocol or bundled `concord` binary actually changes.
- **Native macOS Notification Banners with Vela App Icon**: Replaced `/usr/bin/osascript` notifications in bundled `Vela.app` with native `UserNotifications.framework` (`UNUserNotificationCenter`) so update notifications show Vela's own app icon instead of the Script Editor scroll icon.

## [2.0.1] - 2026-12-28
### Changed
- **Quieter Profile Compatibility Warnings**: Benign legacy Clash/Mihomo key notices (`unsupported_key` / `unknown_key`, such as `tun.dns-mode`) are now logged cleanly instead of triggering the top amber warning banner on every startup, reserving the banner for actionable issues such as quarantined broken proxy nodes (`proxy_quarantined`).
- **Clearer Warning Context**: Warning banner entries now fall back to the config field `path` prefix when `subject_name` is absent so every surfaced warning identifies its exact source.

## [2.0.0] - 2026-12-28
### Breaking Changes
- **Switched Routing Core to Bundled Pure-Rust `concord` (`v0.1.1+3`)**:
  - Replaced Go-based `mihomo` with the pure-Rust **`concord`** core bundled directly inside `Vela.app/Contents/Resources/concord` (SHA-256 verified at packaging time with GPL-3.0 license & source notices).
  - Removed the built-in online core downloader (`MetaCubeX/mihomo` Release/Alpha channels). Developers testing local Concord builds can still select a custom executable in **Settings → Core** and reset to the bundled binary with one click.
  - Replaced third-party `clash-verge-service` binaries and `clash_verge_service_ipc` with Vela's own zero-`unsafe` pure-Rust macOS privileged TUN LaunchDaemon (`crates/vela-helper`), which verifies the Concord binary SHA-256 before launch and automatically cleans up any legacy Clash Verge LaunchDaemon on install.
  - Preserved `clash://` (alongside `vela://` and `gale://`) in `CFBundleURLSchemes` so external one-click subscription links continue launching Vela seamlessly.

### Added
- **Structured Bad-Node Isolation Warnings**: Parses `concord -t -c` JSON warnings (`CoreWarning`) so a single invalid or unsupported node is quarantined without rejecting the entire profile, surfaced via a dismissible amber banner across pages.
- **Native Route Module Manager (`Profiles → Modules`)**: Import (via URL or local file), toggle live, and delete **Surge `.sgmodule`**, **Loon `.plugin`**, **Quantumult X**, and **Stash `.stoverride`** modules injected directly through Concord's native `mitm.modules` loader with hot reload.

### Changed
- **Internal Engine Decoupling**: Renamed `crates/vela-mihomo` → `crates/vela-engine` (`EngineClient`, `MockEngineServer`), switched controller transport to ephemeral loopback TCP + per-session random secret, and automatically enabled `dns.use-hosts: true` when Local Hosts entries are present so local overrides work out of the box with Concord.

## [1.6.0] - 2026-12-28
### Added
- **Live Panoramic World Map & Multi-Hop Routing Topology (`Overview`)**:
  - Redesigned **Overview** into a full-viewport routing cockpit backed by a standard **Natural Earth 110m** `160 × 69` dot-matrix world map (`1,380`-byte static land mask, zero runtime network calls) that stretches edge-to-edge across the window height.
  - Supports multi-exit rule routing and multi-hop relay chains (`A → B → SG`, `A → HK`, `A → DE`) automatically resolved from active connection chains, `Relay` groups, and node-level `dialer-proxy` metadata.
  - Visually distinguishes local origin anchors, hollow transit relay rings with marching dashed legs, glowing exit sonar beacons with zero-collision floating labels, continuous directional flow comets gliding along active paths, and an aligned bottom-left active route legend (clickable to **Policies**).
- **Mirror-Bar Live Throughput Strip & Minimal Quick Jumps**:
  - Replaced heavy stacked overview cards with a single compact dual-direction 64-bar mirror waveform (`↓ DOWNLOAD` / `↑ UPLOAD`) paired with a clickable **Today Traffic** summary (`History`) and 4 single-line glanceable jump tiles (**Policies**, **Connections**, **Probe**, **Profiles**).

### Changed
- **Merged Sidebar Collapse & Focus Mode**: Collapsing the left sidebar now enters Focus Mode on Overview (hiding the quick-jump strip and expanding the panoramic world map + throughput strip across the full viewport) without a separate competing top-right toggle.
- **Unified Compact Header Typography**: Aligned the top titlebar controls (profile switcher, outbound mode selector, **System Proxy**, **TUN**, and **Capture**) to a consistent `12.5px` typography scale and `28px` height.

## [1.5.2] - 2026-12-20
### Changed
- **Switched Back to Official GPUI Runtime**: Switched `gpui-kit 1.0.0` from `gpui-fast` back to official GPUI (`gpui-pre` / `gpui 0.3.0`) for maximum rendering stability, and updated `scripts/check-boundaries.py` to enforce a single official `gpui` runtime with zero `gpui-fast` crates.

## [1.5.1] - 2026-12-18
### Changed
- **Manual Check vs. Background Pre-Download Separation**:
  - Manually clicking **Check for Updates…** now checks release metadata and pauses in `AppUpdateState::Available` (showing release notes with **Download Update**, **Later**, and **Skip This Version**) instead of starting an automatic download immediately; if a verified archive was already cached in the background, it still jumps straight to **Restart & Update**.
  - Scheduled and startup background checks continue to pre-download and SHA-256 verify unskipped updates silently in the background (while respecting skipped versions and not interrupting an active manual check) so the next launch or **Restart & Update** applies instantly.

## [1.5.0] - 2026-12-18
### Changed
- **~40% Smaller macOS App & DMG Distribution**:
  - Added size-optimized `[profile.release]` (`opt-level = "z"`, `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`), cutting `libvela_desktop.dylib` from `73 MB` to `28 MB` and standalone `vela-cli` from `32 MB` to `15 MB`.
  - Replaced `gpui_kit::assets::AllAssets` (1,833 Lucide SVGs) with a curated `VelaAssets` bundle containing only the default component icons plus the 37 additional icons Vela uses (backed by a unit test covering all 66 icons).
  - Converted `Vela.app/Contents/MacOS/vela-cli` into a thin `33 KB` launcher linked against `@rpath/libvela_desktop.dylib` instead of duplicating the runtime inside the `.app` bundle, while keeping the standalone downloadable `vela-cli` binary self-contained.
  - Replaced `1024×1024` embedded in-app PNG icons (`2.5 MB`) with lossless `256×256` Retina assets (`132 KB`).
  - Switched macOS DMG packaging from `UDZO` (zlib) to native `ULFO` (LZFSE), reducing the `arm64` DMG from `74 MB` to `45 MB` (`Vela.app` unpacked from `174 MB` to `96 MB`).

## [1.4.1] - 2026-12-18
### Added
- **Startup Auto-Prompt Update Dialog**: When a new version has been pre-downloaded and verified in the background (`ReadyToInstall`), opening Vela automatically presents the Update Available dialog with release notes and three actions: **Restart & Update**, **Later** (dismisses for the current session without repeating when reopening from the menu bar), and **Skip This Version** (persisted in `desktop.json` so future launches stay quiet while still allowing manual installation from Settings).
- **macOS Notification Center & Menu Bar Update Reminders**:
  - Sends a one-time macOS system notification banner per unskipped version as soon as a verified update is ready.
  - Draws a crisp status dot on the macOS menu bar icon, appends readiness status to the tooltip, and inserts a clickable `↑ Update Ready: vX (Restart & Update)` entry (plus live download/verification progress) at the top of the tray menu.

### Changed
- **Faster Startup Update Detection**: Shortened the initial startup background update check delay from `15s` to `3s` so cached or newly published releases surface promptly on launch.

## [1.4.0] - 2026-12-16
### Changed
- **Upgraded to `gpui-kit 1.0.0` & `longbridge/gpui-fast 0.1.23`**: Switched Vela's desktop UI runtime from standard `gpui` to **`gpui-fast 0.1.23`** via `gpui-kit 1.0.0` for retained view subtrees, cached Taffy layout / text measurement, and scroll-layer compositing during live traffic telemetry and capture scrolling.
- **Migrated Font Features & Dependency Hygiene**: Updated tabular figure styling (`tnum`/`zero`) to `gpui-kit 1.0.0`'s encapsulated `FontFeatures::new` API, aligned `boa_engine` to resolve `icu_properties` cleanly with zero duplicate `gpui` crates, and tightened `scripts/check-boundaries.py` to enforce single `gpui-kit 1.0.0` (`gpui-fast`).

## [1.3.1] - 2026-12-16
### Changed
- **Sidebar Navigation Grouping**: Grouped **Tools**, **Plugins**, and **Monitor ↗** into a dedicated **UTILITIES** (`工具与扩展`) section below **ROUTING**, keeping **Settings** cleanly isolated in its own bottom menu section above the connection status bar.
- **Background Pre-Download & Instant Restart-to-Update**: Scheduled background checks automatically pre-download and SHA-256 verify new releases (continuing to detect newer versions even when a previous release is already cached), and **Restart & Update** immediately reuses the verified cached archive with zero re-download.
- **Expressive Update Indicators & Settings Cleanup**:
  - Replaced the sidebar Settings blue dot with a painted `16px` circular download progress ring while downloading/checking/verifying and an unmistakable emerald `RotateCw` Restart & Update icon badge when ready (both with detailed hover tooltips and collapsed-sidebar badges).
  - Moved **Keyboard Shortcuts (⌘/)** out of the Version/Update card into its own dedicated row inside **Appearance**, and upgraded the Version & Updates card with a `28px` painted circular progress ring (with hover progress tooltip) and a prominent **Restart & Update** action when ready.

## [1.3.0] - 2026-12-16
### Added
- **Zero-Dependency Built-in Rust Protocol Decoders & Codec Toolbox**:
  - **SSE Decoder (`vela.decoder.sse`)**: General-purpose `text/event-stream` parser for all Server-Sent Events (`event`, `id`, `retry`, multi-line `data`, JSON auto-formatting) plus automatic AI streaming transcript aggregation when OpenAI/Anthropic/Gemini chunks are present.
  - **JWT Inspector (`vela.decoder.jwt`)**: Automatically detects JWTs in headers, cookies, query parameters, and JSON bodies, unlocking a dedicated **JWT** tab in Capture with Header, Claims, Expiry status, and one-click **Open in Toolbox**.
  - **GraphQL Inspector (`vela.decoder.graphql`)**: Extracts operation type, operation name, top-level fields, formatted query, and variables into a dedicated **GraphQL** tab in Capture.
  - **Developer Codec Toolbox (`Tools` / `vela.tools.codec`)**: Offline workbench under `INSPECT → Tools` featuring **URL** (Decode / Encode Component / Encode URI + live Query Parameters table), **Base64** (Standard & URL-Safe), **JWT** (Decode & Verify + Encode & Sign with `HS256`/`HS384`/`HS512`/`none`), **JSON** (Pretty / Minify / Escape / Unescape), and **Hash & Time** (Unix s/ms ↔ ISO-8601 + SHA-256 / SHA-512 / HMAC-SHA256 / HMAC-SHA512).
- **Multi-Language External JSON-RPC Plugin SDK**: Expanded `vela plugin new --lang <rust|go|node|python|shell>`, added zero-dependency Node.js (`plugins/header-tagger-node/`) and Shell (`plugins/echo-rewriter-shell/`) reference examples, and documented explicit Hook → Capture UI mappings (`decode_payload`, `rewrite_request`, `rewrite_response`).

### Changed
- **Unified Plugins Catalog & Navigation**:
  - Moved **Plugins** out of `INSPECT` into the bottom global sidebar footer directly above **Settings**.
  - Unified all plugins into one aligned 3-column grid (`All` | `Built-in` | `Custom`) with bright icon-backed **`Built-in`** badges (all 9 built-in modules always active; custom external plugins toggleable), explicit UI surface labels, one-click feature jumps, and a built-in **Build Custom Plugins in Any Language** guide.
- **UI Micro-Alignment & macOS Menu Bar Polish**:
  - Tightened macOS menu bar tray icon-to-rate spacing (`rate_x = badge_end + 3.0`, sized to 3-digit `"999 MB/s"` / `"99.9 MB/s"`).
  - Aligned Overview Throughput leading markers (`status_dot`, `DOWNLOAD`/`UPLOAD` dots, `↓`/`↑` arrows) in uniform `16px` slots, KPI header/metric baselines, `RECENT` `48px` protocol badges, and Main Sidebar left (`● Connected`) + right (`24px` centered `16`/`●`/`1`/`↗`) axes.
  - Made Monitor sidebar `Process | Domain | Device` (`进程 | 域名 | 设备`) strictly equal 3-column (`grid_cols(3)`) with non-wrapping widened `Upload` / `Download` columns (`92px`), and swept Tools, Capture, Probe, Rewrite, Policies, Rules, History, Settings, Logs, and Profiles for consistent slot alignment and `whitespace_nowrap`.

## [1.2.1] - 2026-12-15
### Maintenance
- Updated `tray-icon` from 0.21.3 to 0.24.2 and switched to its menu API. Disabling unused Linux backends removes `glib` 0.18.5 from the lockfile and resolves Dependabot alert GHSA-wrw7-89jp-8q8g. Existing profiles and settings need no migration.
- Moved the language and theme controls to the header on the Vela website and in the docs.
- Updated CI to run macOS checks and packaging in parallel. Dependabot now groups compatible security updates by ecosystem.

## [1.2.0] - 2026-12-15
### Added
- **Native HTTP/2 & gRPC MITM**: Negotiates ALPN `h2` / `http/1.1` on MITM TLS connections, captures & decodes HTTP/2 + gRPC unary traffic with `grpc-status`, `grpc-message`, and full response trailers, and runs declarative YAML Rewrite/Mock rules and Protobuf JSON-Patch pipelines on gRPC payloads.
- **Built-in HTTP & gRPC Client (GUI + CLI + MCP)**:
  - Dedicated `Capture → Client` tab with **HTTP | gRPC** switcher, `.proto` service/method discovery, auto-generated Request JSON skeletons, and right-click **"Open in Client"** from any captured request.
  - Native HTTP/2 unary gRPC client supporting both TLS (`h2`) and plaintext (`h2c`), exposed via `vela call http`, `vela call grpc`, `vela call grpc-methods`, and MCP tools `vela_client_http` / `vela_client_grpc`.
- **Native MCP Server (`vela mcp`)**: Zero-dependency stdio JSON-RPC 2.0 MCP server exposing 11 tools for AI coding agents (`vela_status`, `vela_capture_list`, `vela_capture_get`, `vela_capture_wait`, `vela_capture_replay`, `vela_client_http`, `vela_client_grpc`, `vela_rules_list`, `vela_rules_upsert`, `vela_rules_delete`, `vela_traffic_recent`).
- **Declarative YAML `map_local` & `delay_ms`**: Serve local fixture files directly from disk with automatic MIME detection and inject configurable artificial latency (`delay_ms`) in YAML Rule Packs (including a ready-to-use `Map Local & Delay` template in **Rewrite**).
- **Capture Power Features**:
  - **Structured Filter DSL** (`status:5xx`, `status:>=400`, `method:POST`, `host:*.openai.com`, `protocol:grpc`, `duration:>500ms`, `has:rewrite`, `has:mock`, negation `!host:...`), Body full-text search (`--body-query`), clickable column sorting (`Status`, `URL`, `Size`, `Duration`), keyboard `↑`/`↓` navigation, and row context menu.
  - **WS / SSE Frames Timeline & LLM Transcript View**: Live frame timeline plus unified OpenAI / Anthropic / Gemini streaming transcript and token usage summary.
  - **Lossless `.vela` Session Archives**: Export and re-import complete capture sessions (frames, trailers, decoded bodies, rewrite annotations) from GUI and CLI (`vela capture export-session` / `import-session`).
  - **`Connections → Add Host to MITM & Capture`**: One-click context menu action to add any host to the MITM allowlist and start capturing.
- **Official Python 3 JSON-RPC Plugins & Diagnostics**: Bundled zero-dependency `llm-sse-decoder`, `jwt-inspector`, and `graphql-inspector` plugins with one-click installation on the **Plugins** page, live invocation diagnostics (`invocations`, `last_duration_ms`, `last_stderr`, `last_error`), and automatic `mtime` hot reload.
- **Headless Daemon & Replay Assertions**: `vela daemon` runs IPC + Capture + YAML Rules + Plugins headlessly for CI/remote environments with graceful `SIGTERM`/Ctrl-C shutdown; `vela capture replay <id> --assert ...` supports repeatable `status=`, `max_ms=`, `body.contains=`, `header.*=`, and `json.*=` assertions.

### Fixed
- **HTTP/1.1 Keep-Alive/Close Race**: Explicitly emits `Connection: close` whenever the proxy closes plaintext HTTP/1.1 or final MITM keep-alive streams, preventing intermittent `IncompleteMessage` errors on pooled clients.
- **Dynamic IPv6 Alignment**: Automatically re-aligns IPv6 configuration when network interfaces change across Wi-Fi/hotspot/sleep transitions.

## [1.0.5] - 2026-12-11
### Changed
- **Midnight & Clean Primer Visual Refresh**: Adopted balanced developer telemetry palettes for both Dark Mode (**Midnight**: `#121820` canvas, `#1A2230` cards, `#2A3444` borders, `#D1D9E0` / `#7D8895` ink, `#58A6FF` / `#3FB950` / `#D29922` / `#F0883E` / `#BC8CFF` semantic accents) and Light Mode (**Clean**: `#FFFFFF` canvas, `#F6F8FA` cards, `#D8DEE4` borders, `#24292F` / `#656D76` ink, `#0969DA` / `#1A7F37` / `#9A6700` / `#8250DF` semantic accents).
- **Refined Typography & Card Hierarchy**: Tightened card radius (`10px`) with subtle `shadow_xs()`, subtle throughput chart gridlines, and calibrated desktop typography (`26px` bold KPI metrics, `22px` page titles, `13.5px` UI controls, `13px` dense tables, `11.5px` uppercase card eyebrows).
- **Updated README Screenshots**: Refreshed all Light & Dark Retina screenshots in `docs/screenshots/` to showcase the new visual design.

## [1.0.4] - 2026-12-11
### Added
- **Adaptive Apple Light & Dark Icon Suite**: Clean modern 3D luminous optical icon pairs for both **Vela** (`vela-app.png` / `vela-app-dark.png`) and **Vela Dashboard** (`vela-dashboard.png` / `vela-dashboard-dark.png`), free of heavy metallic borders or noisy background rings.
- **Live Dock, Dialog & README Appearance Switching**: Both `Vela.app` and `Vela Dashboard.app` bundle Light & Dark `.icns` resources and automatically switch their live Dock icon, About / Update dialog icons, and GitHub README header logo to match macOS Light / Dark appearance or Vela's theme setting.

## [1.0.3] - 2026-12-11
### Fixed
- **Mobile CA QR Code & LAN IP Detection**: Pre-detect the Mac's real LAN IPv4 (including macOS `en0..en8` physical interface fallback when TUN Mode / VPN owns the default route) and generate the CA QR code on startup and port updates even before Capture Proxy is enabled.
- **Mobile CA Setup UX**: Always render the QR code with a clear 2-step guide displaying **Proxy Host (LAN IP)**, **Port**, copyable **Proxy Address** (`http://<LAN_IP>:<Port>`), copyable **CA Portal URL** (`http://<LAN_IP>:<Port>/ca`), `http://vela.ca` shortcut hint, and an inline **Start Capture Proxy** button when Capture Proxy is off.

## [1.0.2] - 2026-12-11
### Changed
- **New Signal Foil Icon Suite**: Refreshed the full macOS artwork family — **Vela** main app icon (`assets/macos/vela-app.png`), independent **Vela Dashboard** Dock icon (`assets/macos/vela-dashboard.png`), and matching Retina vector **Menu Bar** tray icon (`assets/vela-tray.png` + CoreGraphics `NSBezierPath` renderer) — automatically reflected in the Dock, About / Update dialogs, Menu Bar, and README.

### Fixed
- **Collapsed Sidebar Spacing**: Widened the collapsed sidebar from `76px` to `88px` so the macOS window traffic lights have clean, balanced breathing room from the sidebar divider.

## [1.0.1] - 2026-12-10
### Added
- **First-Run Onboarding Card**: Dismissible quick-start card on **Activity** when no profiles are configured yet, letting users jump directly into **Start HTTPS Capture** (no subscription required) or **Import Profile**.
- **Keyboard Shortcuts Reference (`⌘/`)**: Grouped keyboard shortcut cheat-sheet dialog accessible via `⌘/`, the `⌘K` Command Palette, and **Settings**.
- **Light & Dark README Showcase**: Real Retina Light/Dark screenshots of **Activity**, **Capture & MITM**, and **Vela Dashboard** with automatic theme-aware `<picture>` switching and status badges in `README.md` and `README.zh-CN.md`.

### Changed
- **Settings → Appearance**: Replaced flat Theme and Language buttons with clean macOS-style dropdown menus and shortened `"Interface language"` to **`"Language"`** (`"语言"`).

## [1.0.0] - 2026-12-10
### Added
- **Interactive Breakpoints**: Pause matching HTTP/HTTPS requests or responses live in the proxy, edit Status/URL/Headers/Body in place, and resume or abort (`Capture & MITM → Breakpoints` & `vela capture breakpoint`).
- **GraphQL, Cookies, Form Data & Image Previews**: Automatic GraphQL `operationName` badges (`GQL <Name>`), structured `Cookie` / `Set-Cookie` and `Form Data` KV tables, inline PNG/JPEG/GIF/WebP image previews, and **HAR 1.2 Import**.
- **Privacy Redaction & Incident Bundles**: Global **Privacy** toggle to mask sensitive headers/tokens/IPs on screen, one-click redacted diagnostic **Bundle** export (Markdown + DNS + matched rule), and `vela capture bundle` / `vela capture wait`.
- **Rule Groups & JSON Rule Bundles**: Organize Mock and Rewrite rules into toggleable groups (e.g. `Staging`) with one-click group switching and JSON import/export.
- **Unified `vela` CLI Architecture**: Lightweight zero-GPUI `vela-cli` bundled directly inside `Vela.app/Contents/MacOS/vela-cli`, distinct `vela --version` source labels (`cli · Vela.app` vs `cli · standalone`), one-line installer `scripts/install-cli.sh`, optional Apple notarization support, and GitHub Actions CI/Release workflows.

## [0.9.0] - 2026-12-10
### Added
- Real-time **SSE (`text/event-stream`)** and bidirectional **WebSocket** (`ws://` / `wss://`) frame capture with `Frames` inspector tab.
- Interactive collapsible **JSON Tree / Pretty** viewer for request & response bodies.
- **Compose (Edit & Replay)** multi-line request editor and structured **Diff** comparison (headers + recursive JSON path diff).
- Streaming CLI commands (`vela capture watch`, `vela traffic watch`), `vela doctor`, and one-click **AI Agent Skill** installer (`vela skill --install` + Settings UI).
- macOS local App/process attribution for captured requests and one-click **Xcode iOS Simulator Root CA** installation.

## [0.8.0] - 2026-12-10
### Added
- Dedicated zero-GPUI `vela-cli` crate and direct standalone macOS CLI binaries (`vela-cli-<version>-macos-arm64` / `x64`).
- Rate-limit-free SHA-256 verified CLI self-update (`vela update [--check]`).

## [0.7.0] - 2026-12-10
### Added
- Private local Unix socket IPC (`vela-ctl.sock`) and AI-friendly `vela` CLI (`status`, `route`, `capture`, `traffic`) with `--json`.
- Menu bar native macOS keyboard shortcut display (`⌘O`, `⇧⌘D`, `⇧⌘P`, `⇧⌘T`, `⇧⌘C`, `⌘,`, `⌘Q`) and Capture Proxy toggle.
- Capture Replay, one-click Create Mock, macOS one-click Root CA trust, Capture Mac Apps System Proxy takeover, and inline body search.

## [0.6.0] - 2026-12-10
### Added
- Built-in pure-Rust HTTPS MITM capture proxy (`rcgen` + `rustls`), Charles-style `Mobile CA` QR/portal (`http://vela.ca`), Map Local Mock, Rewrite Rules, and Weak Network Throttling.
- 30-day Traffic History, Node Stability tracking, Live DNS Stream, LAN Device facet, dedicated Connectivity diagnostics page, and Apple HIG design tokens.
