# Vela

A native, Surge-inspired desktop proxy and network observability client for **Mihomo (Clash.Meta)** & **Clash Verge Rev** ecosystems, built with **Rust**, **GPUI**, and **`gpui-kit`**.

- **Target Platforms**: macOS & Windows (Linux deferred behind platform trait boundaries)
- **UI & UX**: Surge 5/6-inspired Main Window, System Tray / Menubar, Independent Dashboard Window, and Built-in Profile/Override Editor
- **Bilingual**: English & Simplified Chinese (`en` / `zh-CN`)
- **Zero Custom UI Icons**: All in-app UI icons exclusively use `gpui-kit`'s built-in Lucide icon catalog (`gpui_kit::assets::AllAssets`)

## Repository Status

The macOS client supports a managed Mihomo core, subscriptions and local
profiles, system proxy, a native menu bar, and an independent Dashboard.
The macOS bundle includes the privileged helper for Enhanced Mode. Windows
native acceptance is pending. See the
[phase-by-phase implementation status](docs/SPEC.md#实施进度).

### macOS quick start

Download `macos-arm64.dmg` for Apple Silicon or `macos-x64.dmg` for Intel from
[GitHub Releases](https://github.com/nick2781/vela/releases). Each installer
has a companion `.sha256` file. Sign in with access to the repository to
download files from the private release page.

Open the matching Vela DMG and drag Vela into Applications. The bundle includes
Mihomo and starts it automatically. Wait for the connected status. To verify the
local setup, use the built-in Direct profile and turn on System Proxy.

When upgrading from a build with the earlier bundle ID, quit it before replacing
the app. Vela reuses the existing data directory if the new one does not exist.
If you used Launch at Login, register it again from Vela's Settings after updating.

For a subscription, open Profiles, paste its URL, then choose Import and
Activate. Profiles can also select a local YAML file. To migrate cached
profiles from Clash Verge Rev, use Settings and review the imported entries
in Profiles before activating one. Open Policy to select a node and test its
latency.
The System Proxy switch routes apps that follow macOS proxy settings. Use
Cmd+Q to quit and restore the prior system proxy configuration.
Enable System Proxy Guard in Settings if you want Vela to reapply its
settings when the active network changes or the proxy is turned off elsewhere.
Enhanced Mode uses a separate TUN switch. The first enable on macOS may ask
for administrator approval to install Clash Verge Service. In this mode Vela
uses the service's approved stable Mihomo core. Turn off Enhanced Mode to
return to the regular sidecar and its configured core.

Dashboard opens directly on recent requests. Logs & Tools includes DNS,
cache controls and Hosts overrides. Overview has exit IP and service checks
and can share a separately authenticated HTTP proxy on your local network.
Settings remembers appearance, language and menu bar preferences. It can
download and verify Stable or Alpha Mihomo or use a custom executable.
On macOS, open Settings with **⌘,**. **Check for Updates** in the Vela menu
and Settings compares the installed Vela version with the latest stable
GitHub release using your existing GitHub CLI sign-in when available.
**Update and Restart** downloads the matching DMG and checksum from that
release, verifies the bundle, replaces Vela.app and reopens it. The previous
bundle is retained in the update staging directory beside Vela.app.
On macOS, the menu bar badge shows the outbound mode. Upload and download are
stacked on its right and share a right edge. The rate column fits the longer
line. Settings can hide the rates. Closing the main window
with background operation enabled leaves Vela in the menu bar. Activity has
separate switches for System Proxy and Enhanced Mode.

Build a local development DMG with `bash scripts/package-macos.sh arm64` or
`bash scripts/package-macos.sh x86_64`. The default package is ad hoc signed.
Developer ID signing and notarization are separate release steps.

### Publish a release

Commit the intended workspace version in `Cargo.toml` and its updated
`Cargo.lock`. Push the commit and a matching `v`-prefixed tag. For example,
workspace version `0.1.0` uses tag `v0.1.0`.

```sh
git push origin main
git tag -a v0.1.0 -m 'Vela 0.1.0'
git push origin v0.1.0
```

The macOS workflow tests both architectures, verifies each DMG, and publishes
the installers and checksums to GitHub Releases after both builds pass. Tags
such as `v0.2.0-rc.1` publish as prereleases. An interrupted publication can be
retried from the original Actions run. To rebuild a tag using the current
workflow, run **macOS** from `main` and enter the existing tag in `release_tag`.

### Development

The desktop application is Vela. Cargo commands use the `vela-app` crate,
and its executable is named `vela`.

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo run -p vela-app -- --mock
```

Use `--mock --smoke-test` for a bounded native smoke run. `Cmd/Ctrl+Shift+D`
opens the Dashboard; `Cmd/Ctrl+Q` quits. Mock proxy and TUN switches are simulated.
Builds without a bundled or locally installed core start disconnected.

```sh
# Start and own a Mihomo sidecar (download the executable separately).
cargo run -p vela-app -- --core /absolute/path/to/mihomo

# Connect to an existing controller; its secret is read from VELA_CONTROLLER_SECRET.
cargo run -p vela-app -- --controller http://127.0.0.1:9090
cargo run -p vela-app -- --controller unix:///absolute/path/to/mihomo.sock
# Windows: --controller pipe://vela-mihomo
```

Set `VELA_HOME` to override Vela's isolated data directory. Profiles accepts
HTTP(S) subscription URLs and absolute local YAML paths; activate an imported
profile to validate and reload it. Managed cores use `bin/mihomo` (or
`bin/mihomo-alpha` with `--alpha`) under Vela's data directory unless `--core`
supplies a custom executable. Use the macOS app bundle to install the Enhanced
Mode helper on first use.

Apple Silicon macOS packaging, native startup, and real system proxy forwarding
and restoration passed. Windows native acceptance remains pending.

See [implementation and verification](docs/IMPLEMENTATION.md) for API receipts,
acceptance commands, and the remaining platform and feature work.

## Key Documents

- [Architecture & Phased Implementation Blueprint](docs/SPEC.md)
- [Engineering & Codex Guardrails](AGENTS.md)
- [Rust Toolchain Pin](rust-toolchain.toml)
