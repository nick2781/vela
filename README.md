# Gale

A native, Surge-inspired desktop proxy and network observability client for **Mihomo (Clash.Meta)** & **Clash Verge Rev** ecosystems, built with **Rust**, **GPUI**, and **`gpui-kit`**.

- **Target Platforms**: macOS & Windows (Linux deferred behind platform trait boundaries)
- **UI & UX**: Surge 5/6-inspired Main Window, System Tray / Menubar, Independent Dashboard Window, and Built-in Profile/Override Editor
- **Bilingual**: English & Simplified Chinese (`en` / `zh-CN`)
- **Zero Custom UI Icons**: All in-app UI icons exclusively use `gpui-kit`'s built-in Lucide icon catalog (`gpui_kit::assets::AllAssets`)

## Repository Status

Phase 0 implements the eight-crate workspace, bilingual Surge-style shell,
seven state stores, independent Dashboard, and an offline live-data demo.

```sh
export PATH="$HOME/.cargo/bin:$PATH"
cargo run -p gale-app -- --mock
```

Use `--mock --smoke-test` for a bounded native smoke run. `Cmd/Ctrl+Shift+D`
opens the Dashboard; `Cmd/Ctrl+Q` quits. Mock proxy and TUN switches are simulated.
Without `--mock`, the shell starts disconnected.

See [implementation and verification](docs/IMPLEMENTATION.md) for API receipts,
acceptance commands, and the remaining platform and feature work.

## Key Documents

- [Architecture & Phased Implementation Blueprint](docs/SPEC.md)
- [Engineering & Codex Guardrails](AGENTS.md)
- [Rust Toolchain Pin](rust-toolchain.toml)
