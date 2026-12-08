# Vela

A native, Surge-inspired desktop proxy and network observability client for **Mihomo (Clash.Meta)** & **Clash Verge Rev** ecosystems, built with **Rust**, **GPUI**, and **`gpui-kit`**.

- **Target Platforms**: macOS & Windows (Linux deferred behind platform trait boundaries)
- **UI & UX**: Surge 5/6-inspired Main Window, System Tray / Menubar, Independent Dashboard Window, and Built-in Profile/Override Editor
- **Bilingual**: English & Simplified Chinese (`en` / `zh-CN`)
- **Zero Custom UI Icons**: All in-app UI icons exclusively use `gpui-kit`'s built-in Lucide icon catalog (`gpui_kit::assets::AllAssets`)

## Repository Status

Phase 0 is complete (`19a8adb`): eight-crate workspace, bilingual Surge-style
shell, seven state stores, independent Dashboard, and an offline live-data demo.
Phase 1 now has a working managed-core/controller foundation: HTTP/WS + local
IPC, profile import/merge/validation/reload, proxy selection, latency tests,
native tray, and platform system-proxy controllers.

### macOS quick start

Download `macos-arm64.dmg` for Apple Silicon or `macos-x64.dmg` for Intel from
[GitHub Releases](https://github.com/nick2781/vela/releases). Each installer
has a companion `.sha256` file. Sign in with access to the repository to
download files from the private release page.

Open the matching Vela DMG and drag Vela into Applications. The bundle includes
Mihomo and starts it automatically. Wait for the connected status. To verify the
local setup, use the built-in Direct profile and turn on System Proxy.

For a subscription, open Profiles, paste its URL, then choose Import and
Activate. Profiles can also select a local YAML file. To migrate cached
profiles from Clash Verge Rev, use Settings and review the imported entries
in Profiles before activating one. Open Policy to select a node and test its
latency.
The System Proxy switch routes apps that follow macOS proxy settings. Use
Cmd+Q to quit and restore the prior system proxy configuration.
Enable System Proxy Guard in Settings if you want Vela to reapply its
settings when the active network changes or the proxy is turned off elsewhere.

Dashboard opens directly on recent requests. Logs & Tools includes DNS,
cache controls and Hosts overrides. Overview has exit IP and service checks
and can share a separately authenticated HTTP proxy on your local network.
Settings remembers appearance, language and menu bar preferences. It can
download and verify Stable or Alpha Mihomo or use a custom executable.
On macOS, the menu bar shows upload and download rates beside the Vela icon.
Settings can hide the rates.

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

The desktop application is Vela. Cargo commands use the `gale-app` crate,
and its executable is named `gale`.

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo run -p gale-app -- --mock
```

Use `--mock --smoke-test` for a bounded native smoke run. `Cmd/Ctrl+Shift+D`
opens the Dashboard; `Cmd/Ctrl+Q` quits. Mock proxy and TUN switches are simulated.
Builds without a bundled or locally installed core start disconnected.

```sh
# Start and own a Mihomo sidecar (download the executable separately).
cargo run -p gale-app -- --core /absolute/path/to/mihomo

# Connect to an existing controller; its secret is read from GALE_CONTROLLER_SECRET.
cargo run -p gale-app -- --controller http://127.0.0.1:9090
cargo run -p gale-app -- --controller unix:///absolute/path/to/mihomo.sock
# Windows: --controller pipe://gale-mihomo
```

Set `GALE_HOME` to override Vela's isolated data directory. Profiles accepts
HTTP(S) subscription URLs and absolute local YAML paths; activate an imported
profile to validate and reload it. Managed cores use `bin/mihomo` (or
`bin/mihomo-alpha` with `--alpha`) under Vela's data directory unless `--core`
supplies a custom executable. Managed TUN awaits privileged Service integration.

Apple Silicon macOS packaging, native startup, and real system proxy forwarding
and restoration passed. Windows native acceptance remains pending.

See [implementation and verification](docs/IMPLEMENTATION.md) for API receipts,
acceptance commands, and the remaining platform and feature work.

## Key Documents

- [Architecture & Phased Implementation Blueprint](docs/SPEC.md)
- [Engineering & Codex Guardrails](AGENTS.md)
- [Rust Toolchain Pin](rust-toolchain.toml)
