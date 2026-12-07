# Gale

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

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo run -p gale-app -- --mock
```

Use `--mock --smoke-test` for a bounded native smoke run. `Cmd/Ctrl+Shift+D`
opens the Dashboard; `Cmd/Ctrl+Q` quits. Mock proxy and TUN switches are simulated.
Without `--mock`, the shell starts disconnected.

```sh
# Start and own a Mihomo sidecar (download the executable separately).
cargo run -p gale-app -- --core /absolute/path/to/mihomo

# Connect to an existing controller; its secret is read from GALE_CONTROLLER_SECRET.
cargo run -p gale-app -- --controller http://127.0.0.1:9090
cargo run -p gale-app -- --controller unix:///absolute/path/to/mihomo.sock
# Windows: --controller pipe://gale-mihomo
```

Set `GALE_HOME` to override Gale's isolated data directory. Profiles accepts
HTTP(S) subscription URLs and absolute local YAML paths; activate an imported
profile to validate and reload it. Managed cores use `bin/mihomo` (or
`bin/mihomo-alpha` with `--alpha`) under Gale's data directory unless `--core`
supplies a custom executable. Managed TUN awaits privileged Service integration.

macOS native mock and real-core smoke runs pass. Six core crates also pass a
Windows MSVC target check; native Windows UI and real OS proxy-change acceptance
are still pending. Phase 1 is not marked complete.

See [implementation and verification](docs/IMPLEMENTATION.md) for API receipts,
acceptance commands, and the remaining platform and feature work.

## Key Documents

- [Architecture & Phased Implementation Blueprint](docs/SPEC.md)
- [Engineering & Codex Guardrails](AGENTS.md)
- [Rust Toolchain Pin](rust-toolchain.toml)
