# Vela implementation and verification

See the [implementation status in SPEC](SPEC.md#实施进度) for the
current roadmap. The dated sections below record individual checkpoints.

## macOS menu bar and Enhanced Mode (2026-12-08)

- The Activity toolbar reports the outbound mode separately from the System Proxy
  and Enhanced Mode switches. The menu bar uses the system font. Its rate column
  measures both lines and right-aligns them. The item uses 50% opacity when both
  network takeover switches are off.
- Apple Silicon passed workspace format, Clippy, 33 tests, the dependency boundary
  check, and five opt-in tests against a real Mihomo sidecar. The native mock
  verified menu bar rendering and Dock visibility while closing and reopening the
  main window. The locally built DMG passed signature verification.
- The app bundle includes the checksum-pinned Clash Verge Service installer. On
  first use macOS requests administrator approval. Vela starts and stops its own
  privileged session without asking the service to manage the system proxy.
  After administrator authorization on Apple Silicon, a direct TLS connection
  returned HTTP 200 and Mihomo recorded it on the TUN inbound through the
  configured policy. The system proxy was independently enabled at the same time.

## Phase 0 baseline (`19a8adb`)

The eight-crate workspace uses Rust 1.100.1 and inherited workspace lints.
The Tokio owner lives in `vela-app`; shutdown uses `shutdown_background`, so
dropping the engine never joins workers on GPUI's foreground thread.

`RuntimeHandle` has a bounded 64-command queue and seven independent `watch`
receivers containing immutable `Arc` snapshots. UI bridges await `changed()`
without a polling timer or `block_on`. Page subscriptions follow their rendered
slice. The header and charts are separate entities, so telemetry does not
invalidate unrelated pages. A Dashboard reuses the same stores and runtime;
reopening the Dashboard activates its existing window.

Mock mode is deterministic, entirely offline, and does not spawn Mihomo, touch
data directories, or change host proxy settings. Its telemetry retains 300
samples, connection history 2,000 records, and logs 5,000 records. Connections
are diffed and aggregated on Tokio; logs are flushed at most every 100ms.
Requests, rules, and logs use `uniform_list`.

The seven pages provide the Phase 0 shell. Unimplemented tools and the editor
are marked as planned. Theme and locale switches affect both windows. The
default locale is read before the UI starts, with Chinese locales mapped to
`zh-CN` and other locales to English. Preferences are not yet persisted.

### APIs checked in downloaded Cargo sources (0.13.0)

- `gpui_kit::application().with_assets(gpui_kit::assets::AllAssets)` registers
  the complete Lucide catalog; use `assets::IconName` with `component::Icon`
  and `Button::icon`. The component-level `IconName` is the smaller legacy set.
- Call `gpui_kit::init(cx)` before building windows.
- `gpui_kit::open_window(options, cx, builder)` returns
  `Task<Result<(AnyWindowHandle, Entity<V>)>>`. Await the task, or detach it;
  dropping it cancels the request. It installs the Base Root itself, so return
  application content from the builder.
- `component::TitleBar::new()` and `TitleBar::title_bar_options()` provide the
  compatible title bar. `TitleBar::window_options()` additionally sets
  `app_owns_titlebar_drag`, preventing AppKit from delaying toolbar clicks.
- `component::theme::Theme::change(mode, window, cx)` accepts `ThemeMode::Light`
  or `Dark`. `ThemeMode` has no `System` variant; system following needs an
  appearance observer rather than an invented enum variant.
- `uniform_list(id, count, render_range)` renders only visible rows.
- `component::chart::LineChart` supports typed `x`/`y` accessors, explicit IDs,
  and `appear(false)` for continuously updated charts.
- Static `KeyBinding::new` accepts explicit `cmd-` / `ctrl-` modifiers.
  The `secondary-` alias requires fallible `KeyBinding::load` with an App.
- The facade's default backend is the matching `gpui-pre 0.3.16` family.
  Application manifests declare only `gpui-kit`, never a separate GPUI crate.

### Reproduce on macOS

Ensure rustup's bin directory precedes a Homebrew Rust installation:

```sh
export PATH="$HOME/.cargo/bin:$PATH"
rustc --version
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 scripts/check-boundaries.py
cargo run -p vela-app -- --mock
cargo run -p vela-app -- --mock --smoke-test
```

The optional smoke run opens both native windows, cycles all seven pages,
alternates sidebar widths, themes, and languages, verifies live telemetry and
two windows, then exits. It does not substitute for a Windows native run or a
manual check of every pointer and keyboard interaction.

### Deferred acceptance at the Phase 0 checkpoint

Windows native build and UI execution remain unverified until run on Windows.
The Phase 0 platform controller returns an explicit unavailable error; the
mock's proxy/TUN controls simulate state only. Real transports, subscriptions,
sidecar management, OS proxy changes, and a tray belong to Phase 1; privileged
service/TUN integration belongs to Phase 3.

### Local receipt (2026-12-07, Apple Silicon macOS)

Rust `1.100.1 (20ddd0171 2026-11-25)`: format, Clippy with warnings denied,
workspace tests (3 tests), and resolved dependency audit passed. Both the exact
mock launch command and the bounded native smoke run opened native windows.
The latter exited successfully after checking two windows and
live telemetry while cycling pages, languages and themes.

Native startup emits a warning from GPUI Kit's intentional nonexistent-font
probe (`gpui-kit-font-that-is-not-installed`, in `theme/mono_font.rs`); it falls
back to the installed font and is not an application startup error. GUI runs
need the desktop session outside the execution sandbox. Window screenshot
capture was unavailable on this host, so no visual screenshot is claimed.

## Phase 1 foundation

### Implemented path

- `vela-mihomo`: authenticated HTTP(S)/WS client plus Unix Socket and Windows
  Named Pipe transports. Typed version/config/proxy/rule/latency/disconnection
  operations share a bounded generic REST method. WebSocket feeds reconnect with
  250ms–30s backoff. Responses and WS messages are capped at 16 MiB.
- `vela-config`: isolated profile index, local/HTTP(S) import, subscription usage
  header parsing, budgeted YAML parsing including anchors, recursive merge, and
  runtime injection. Arrays replace previous arrays. Every config write and
  backup uses temporary-file sync + atomic replacement. Files are private on
  Unix. Destination checks reject literal or symlink-resolved Verge directories.
- `vela-service`: separate Release/Alpha executable paths, custom executable,
  native `mihomo -t` validation, owned sidecar start/stop and bounded crash restart.
  Validation precedes replacing runtime configuration. A failed reload restores
  the previous file and leaves the selected profile unchanged.
- `vela-runtime`: four background streams feed a bounded event queue and a
  separate aggregation task. Slow imports and latency tests do not stop telemetry
  or 100ms log batching. A pool runs at most eight latency requests concurrently.
  Only acknowledged controller changes update UI control state. Sensitive logs
  redact bearer/token/password entries, known secrets and URL query strings.
- `vela-platform`: macOS network-service proxy controller and Windows HKCU/WinINet
  controller keep saved state for normal restoration. Basic `tray-icon` + `muda`
  menus open the Vela main window and Dashboard, toggle the proxy, and quit. The
  generated bitmap is an OS tray asset, never an in-app UI icon.
- `vela-ui`: live overview/graphs, policy cards with selection/latency actions,
  virtual requests plus Inspector/disconnect, profile import/activation/usage,
  and basic core controls. All I/O remains behind `RuntimeHandle`. Views create
  telemetry observers only when they render charts. When GPUI reports all
  windows hidden/occluded, bridges keep latest values without notifying views;
  1Hz telemetry remains available to the tray. Visibility restoration notifies
  the seven slices once so views catch up.
- `vela-app`: `--controller`, `--core`, `--alpha`, `VELA_CONTROLLER_SECRET` and
  `VELA_HOME`. Normal app/menu/last-window quit waits asynchronously for runtime
  cleanup before asking GPUI to exit. External cores are never stopped by Vela.

Managed TUN enablement returns an explicit unavailable error until the Phase 3
privileged backend. No UI or startup path silently promotes privileges. Mock
mode remains fully offline and simulates controls without mutating host state.

### Validation receipt (2026-12-07, Apple Silicon macOS)

| Check | Result |
| --- | --- |
| `cargo fmt --all -- --check` | Passed |
| `cargo clippy --workspace --all-targets -- -D warnings` | Passed |
| `cargo test --workspace` | 13 passed; real-core test intentionally opt-in |
| `python3 scripts/check-boundaries.py` | Passed, six transitive GPUI-free core graphs |
| Native `--mock --smoke-test` | Passed, tray initialized, revision 5, two windows |
| Native `--core … --smoke-test` | Passed, tray initialized, revision 5, two windows, connected |
| Six-core-crate Windows MSVC target check | Passed |
| Full Windows UI cross-check | Blocked by missing Windows SDK C headers for Tree-sitter |
| Native Windows execution | Not run |

`vela-mihomo` protocol fixtures exercise REST mutations, Bearer rejection and all
four WS feeds over both loopback TCP and Unix Socket. Runtime integration checks
command-to-store updates, live traffic, invalid-profile retention and shutdown.
The repository test also checks backups, permissions and symlink protection.
System-proxy unit tests use fixture text and never mutate real host settings.

An opt-in E2E ran against official **Mihomo v1.19.34** (darwin arm64), with its
compressed asset verified against the release asset SHA-256
`1a7a20eca63fbbaec90137717465bfde488d0db2a3a79b8fadebf9b2545b6e4c`.
The test uses a temporary Vela home, random loopback ports, and an explicit
per-request proxy. It proves owned sidecar startup/UDS, actual DIRECT forwarding,
REJECT blocking and recovery, mode changes, HTTP subscription download and usage
header parsing, valid hot reload, rejected `mihomo -t` validation preserving the
active configuration, and closing the owned core on shutdown. It does not
exercise host system-proxy changes or a real commercial subscription.

```sh
VELA_TEST_MIHOMO=/absolute/path/to/mihomo \
  cargo test -p vela-runtime --test real_mihomo -- --ignored --nocapture

cargo check --target x86_64-pc-windows-msvc \
  -p vela-domain -p vela-mihomo -p vela-config \
  -p vela-service -p vela-platform -p vela-runtime
```

The native real-core smoke used an isolated temporary home and mixed port
`55926`. Its GUI run exited after the checks passed. Raw validation logs and
profile contents stayed local.

Protocol decisions were checked against the [Mihomo API documentation](https://wiki.metacubex.one/api/).

### Open work at the Phase 1 checkpoint

- Native Windows build/run, Named Pipe server integration, Windows tray
  interactions and system proxy enable/restore acceptance. The Windows core
  type check is not a native runtime receipt.
- Complete the protocol mock's mutable lifecycle/provider/error/reconnect cases;
  the current protocol server is an acceptance fixture, while `--mock` uses the
  deterministic source directly. Run broader reconnect and crash-restart tests.
- Richer latency and error presentation. Network tools are tracked in Phase 2.
- Validate real subscription authentication/proxy protocols and WAN traffic on
  both platforms. Current forwarding receipt is controlled loopback HTTP.
- Harden forced/native OS termination and crash recovery of proxy ownership.
  GPUI's emergency quit callback has a 200ms budget; normal Vela quit runs cleanup
  before that callback, but hard kills cannot await restoration. Native
  minimize/resume and idle CPU measurements still need performance acceptance.

### Apple Silicon macOS usability checkpoint

The DMG includes the verified Mihomo v1.19.34 binary and an Applications
shortcut. A managed Release executable auto-starts when discovered in Vela's
data directory or in the app bundle. A managed session keeps a loopback mixed
port across profile reloads, falls back to an available port when the preferred
one is occupied, and disables LAN and legacy profile listeners by default.
Profiles supports subscription refresh, rename and removal of inactive profiles.

The real Mihomo acceptance on macOS 27.0.1 exercised HTTP subscription import,
config validation and reload, control of the primary Wi-Fi service, and
DIRECT/REJECT behavior from a client that reads OS proxy settings. HTTP, HTTPS,
and SOCKS proxy values compared equal before and after the run. Other
destinations remained DIRECT during the routing assertion. The installed
application was also opened with a fresh temporary home and no core path
argument. Both windows opened, the bundled core connected, and Vela closed its
proxy port on exit.

The ordinary Finder launch was verified separately with the default Vela data
folder. GPUI owns the runtime for the app's lifetime. The Mihomo control socket
has a private enclosing directory because the upstream Unix listener does not
require a bearer token. The Finder run retained both the live controller and
the local proxy listener while the system proxy switch remained off.

`scripts/package-macos.sh` currently generates an ad hoc signed DMG. A
Developer ID identity, notarization and native testing on an Intel Mac are
separate distribution acceptance steps.

### macOS monitoring workspace

Overview shows the selected profile, controller status and active requests.
The main title bar can switch profiles. Dashboard opens on Recent Requests
with process and host filters and a live status bar. Its Traffic tab charts
upload and download on one-minute and five-minute scales and ranks active
traffic by process, domain and policy. DNS and cache controls have their own
tab. Both windows share controller streams and support light and dark themes.

Dashboard and the main Requests page use the same virtualized request list
and resizable Inspector. In a narrow Dashboard the Inspector moves below the
list. Searches can mix text with `host:`, `process:`, `rule:` and `policy:`
terms, with quotes for values containing spaces. Tokio prepares the request
index, filter counts and traffic rankings. Pause freezes that view's snapshot
while the other views and the runtime continue to update. History can be
cleared independently.

The Inspector shows the matched rule, addresses and connection start time
when available. Duration ends when Vela observes the connection close. Copy
actions include the destination and a YAML rule draft using the current policy
or DIRECT. Pinning opens a native floating window. Vela saves the position,
size and pin state on close or normal quit and uses the default position if
the saved one is off screen.

The main window's search button and Cmd/Ctrl+K open the built-in command
palette. The hotkey also works from Dashboard. Search handles both interface
languages and abbreviations. The palette can navigate, switch mode, profile
or policy node, refresh subscriptions, and run the proxy and TUN controls.
Cmd/Ctrl+1 through 7 switch the main window page.

### macOS configuration editor

Profiles now has a split editor with separate YAML, Merge override, JS script,
and read-only effective YAML tabs. Merge and script tabs can edit the current
profile or the global overrides. Save and Cmd/Ctrl+S validate the current
document. The preview omits the controller credential.

The compiler applies the two YAML overlays, runs the two Boa scripts with
the profile name, then injects runtime settings. Boa has loop, recursion,
stack and cooperative execution budgets. Console entries and errors go to
editor diagnostics. YAML parse locations can be opened from the diagnostic
panel. The managed core checks candidate files with `mihomo -t` before Vela
reloads the active configuration or saves the inactive document. A rejected
candidate leaves the previous configuration in use. The save path compares
the source revision with the one the editor opened to protect concurrent
subscription updates.

### macOS logs and DNS tools

The Logs tab displays the controller's reported severity and supports keyword
and level filtering, pause, clear, and export of the filtered snapshot.
Entries are redacted and indexed before reaching the view. The DNS tab sends
queries through Mihomo, supports reverse lookup from an IP address, displays
answer records with TTLs, and clears DNS and FakeIP caches independently.
Queries need an enabled Mihomo DNS resolver. A loopback DNS fixture verified
lookup and both cache operations with the bundled Mihomo version.

### Clash Verge Rev migration

Settings offers import from the default Clash Verge Rev folder or a folder
selected in the native picker. Vela reads `profiles.yaml` and copies cached
local and subscription profiles, usage, Merge YAML, and plain JavaScript
overrides. A second import from the same directory skips previously copied
profile IDs. The imported profiles appear for review in Profiles and do not
change the active Vela profile. The import reports missing or unreadable
profiles and warns about separate rule, proxy and group list overrides.
Profiles also accepts local YAML through the native file picker.

The import fixture checks repeat imports, the unchanged source and active
profile, subscription metadata, and composition of both script and merge
layers. Folder layout follows the upstream [Clash Verge Rev data paths](https://github.com/clash-verge-rev/clash-verge-rev/blob/dev/src-tauri/src/utils/dirs.rs).

### Rules and providers

Rules supports text and rule-type filtering on the virtualized controller
list. The Rule Tester evaluates the ordered active rules for a domain or IP
address. It supports domain, suffix, keyword, CIDR, MATCH and compatible inline
provider entries. An earlier rule that needs DNS, an external ruleset or
connection context is identified separately from a possible later match.
The preview sends no traffic to the test address.

Rules and Policy expose the controller's rule and proxy providers with counts,
update times and any reported subscription usage. Each entry can ask Mihomo
to refresh its source. Real-core tests cover an inline rule provider and a
file-backed node provider whose entry count changes after refresh.
The policy group list supports search, expand and collapse, compact density,
latency sorting, and a resolved selected-group chain. Nodes retain the
original configuration order when latency sorting is off.

Logs & Tools also includes a Hosts editor. Vela applies these YAML entries
after profile Merge and JavaScript overrides and displays the effective
mappings next to the editable source. Save and Cmd/Ctrl+S share profile
validation and rollback. The file lives in Vela's data directory. A real
Mihomo test confirms an invalid edit is rejected and an accepted mapping
routes a domain to a loopback HTTP service. The data folder can be opened
from Logs & Tools or Settings.

Overview can test the exit IP, geolocation, ASN and public service endpoints.
Requests run on demand through the managed mixed proxy. The service checks
report status codes and latency for YouTube, Netflix, ChatGPT, OpenAI API and
Claude API. Account and playback eligibility are outside this endpoint check.
A loopback proxy fixture verifies explicit proxy routing, address parsing
and redirect handling. Geolocation uses the [IPWhois public endpoint](https://ipwhois.io/documentation).

Overview can also start a separate authenticated HTTP proxy on the Mac's
private IPv4 address. Vela creates a random password for the session and
shows the credentials and a QR code for the proxy URL. The managed mixed port
remains available for local use. Sharing is off after a normal application
restart. Native acceptance with the pinned Mihomo rejects unauthenticated
requests, forwards an authenticated request to a loopback fixture, and
verifies that stopping sharing closes the LAN listener.

### macOS desktop settings

Settings persists theme and interface language, including system defaults.
The menu bar can show live rates and optionally substitute for the Dock icon.
When keep-running is enabled and the tray is available, closing the main
window hides Vela. The tray opens both windows, switches routing modes,
selects a node from the live policy groups, toggles the system proxy,
refreshes the active subscription and quits.
Native smoke tests include reopening a closed main window while Dashboard
and the core remain active. Real-core tests verify that settings queued just
before quit are still present after restart.

The packaged macOS app can register and unregister itself with Login Items
through Apple's Service Management API. Settings shows when approval is
needed and can open the system controls. A separate temporary bundle verified
registration and cleanup on this Mac. Automatic opening after a full sign-out
was not exercised.

macOS writes a proxy ownership journal before changing HTTP, HTTPS and SOCKS
settings. On startup and quit, Vela restores entries still pointing at its
own endpoint and leaves settings that were changed elsewhere alone. A native
test stops the runtime without its regular shutdown and verifies that the
next start recovers the original system proxy settings.

Startup restores the system proxy before reading the profile index. If the
index is missing or malformed, Vela restores it from a valid local backup
that still references existing profiles. Vela retains a damaged primary
file for recovery and keeps the usable backup intact.

System Proxy Guard is opt-in and runs while the local proxy is connected and
enabled. It checks the active macOS network services every five seconds and
reapplies missing settings. Vela saves new values from other apps before
reapplying its own and restores them when it relinquishes ownership. The
guard pauses if the active service uses an authenticated proxy. Native
acceptance switches off HTTP proxy while Vela is running and verifies that
the guard reapplies it and that disabling System Proxy restores the settings.

The opt-in `--mock --mock-stress --smoke-test` run sends 10,000 closed
connections through the production history cap, seeds 5,000 logs and a
200-node policy group, and repeatedly cycles the native pages, themes and
languages. It verifies the retained buffers and main-window reopen.
On the Apple Silicon development host, 13 five-second samples of an optimized
build observed 114.6–120.2 MiB RSS and 1.1% mean sampled CPU. This is a short
native run rather than long-term leak or idle-performance certification.

Privileged Service and TUN and Wi-Fi automation remain open, along with
notarized distribution and native testing on Intel.

### Managed core updates

On macOS, Settings downloads Stable and Alpha builds from the official Mihomo
GitHub repository. Vela checks the size and SHA-256 digest before extracting
an executable into its private data folder. Applying a build runs Mihomo's
validation against the current profile before stopping the old core. Vela
tries to restore the old core if the replacement cannot start. The selected
channel or a custom executable chosen in the native picker is remembered.

### Subscription links on macOS

The macOS bundle handles `vela://install-config`, legacy `gale://install-config`,
and the compatible `clash://install-config` scheme. They open the Profiles page with a review
card showing the subscription name and origin. The card omits the path and
query, which can contain tokens. Downloads begin after confirmation. Imports
leave the active profile selected until the user activates the new one.

### Vela naming and upgrade compatibility

The eight Cargo packages use the `vela-*` prefix. Builds ship the `vela`
binary, `dev.vela.app` bundle ID, and `VELA_` environment variables. With no
explicit home override, existing installations reopen their previous data
directory when the Vela default does not exist. This preserves saved profiles,
settings, absolute paths, and the instance lock. `GALE_HOME` and
`GALE_CONTROLLER_SECRET` are fallback aliases. macOS login item registration
belongs to the bundle ID, so register it again after replacing an older build.

The Apple Silicon upgrade check launched the initial `v0.1.0` DMG in an
isolated home, then launched the rebuilt app in the same home. The profile
index checksum stayed equal, and the rebuilt app reopened both windows and
connected to its bundled Mihomo. A separate fresh home used the new default
directory. The first [release run](https://github.com/nick2781/vela/actions/runs/47977479816)
built both macOS architectures. Both DMGs were downloaded and verified.
The reissued Intel DMG selects Mihomo's `darwin-amd64-compatible` build, the
same variant selected by Settings. Packaging runs the bundled core's version
probe on the matching architecture before compiling the app.

### v0.1.0 reissue verification

The tag builds at `f7e83ae` passed on Apple Silicon and Intel GitHub Actions
runners. A GitHub billing restriction prevented the publication job from
starting. The release was published locally with the workflow's script and
the same two build artifacts. The script verified the tag target and GitHub
asset digests.
[Tag workflow run](https://github.com/nick2781/vela/actions/runs/47981685397)

Both published DMGs passed download checksum, image integrity, ad hoc
signature, bundle ID, and app and Mihomo architecture checks. Each opened the
main window and Dashboard, initialized the menu bar, and connected to its
bundled Mihomo. The Apple Silicon build ran natively and the Intel build ran
under Rosetta. Physical Intel Mac runtime testing remains open.
[Vela v0.1.0 release](https://github.com/nick2781/vela/releases/tag/v0.1.0)
