# Gale

A native, Surge-inspired desktop proxy and network observability client for **Mihomo (Clash.Meta)** & **Clash Verge Rev** ecosystems, built with **Rust**, **GPUI**, and **`gpui-kit`**.

- **Target Platforms**: macOS & Windows (Linux deferred behind platform trait boundaries)
- **UI & UX**: Surge 5/6-inspired Main Window, System Tray / Menubar, Independent Dashboard Window, and Built-in Profile/Override Editor
- **Bilingual**: English & Simplified Chinese (`en` / `zh-CN`)
- **Zero Custom UI Icons**: All in-app UI icons exclusively use `gpui-kit`'s built-in Lucide icon catalog (`gpui_kit::assets::AllAssets`)

## Repository Status

This repository is initialized with the architecture specification, engineering guardrails, and Rust toolchain baseline so autonomous coding agents (e.g. Codex) can implement the workspace cleanly from **Phase 0 → Phase 4**.

## Key Documents

- [Architecture & Phased Implementation Blueprint](docs/SPEC.md)
- [Engineering & Codex Guardrails](AGENTS.md)
- [Rust Toolchain Pin](rust-toolchain.toml)
