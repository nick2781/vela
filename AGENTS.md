# AGENTS.md — Engineering Rules for Codex & Contributors

Read `docs/SPEC.md` before making architectural or feature changes. Follow every rule below strictly.

## 1. Non-Negotiable Architecture Boundaries

- **Core crates must stay GPUI-free**: `gale-domain`, `gale-mihomo`, `gale-service`, `gale-config`, `gale-platform`, and `gale-runtime` must **never** depend on `gpui-kit`, `gpui`, or `gpui-component`.
- **UI crate must stay I/O-free**: `gale-ui` must **never** perform direct filesystem writes, raw HTTP/WebSocket calls, or subprocess spawning. Send `AppCommand` through `RuntimeHandle` and react to state updates.
- **Single `gpui-kit` dependency**: Only use `gpui-kit` from `[workspace.dependencies]`. Never manually add `gpui`, `gpui-component`, or third-party `gpui-tray` crates that can introduce duplicate `gpui` versions.
- **Zero custom in-app UI icons**: Every icon rendered inside the application UI **must** come from `gpui-kit`'s built-in Lucide icon set (`gpui_kit::assets::AllAssets` / `IconName`). Register `.with_assets(gpui_kit::assets::AllAssets)` at startup so the full Lucide catalog is available without adding any custom SVG icon packs or custom UI icon loaders. Only external OS packaging assets (App Icon / Tray Icon) may exist outside `gpui-kit`.
- **Verified `gpui-kit 0.13.0` baseline notes**:
  - Pin `gpui-kit = { version = "0.13.0", features = ["tree-sitter-yaml", "tree-sitter-javascript"] }` in `[workspace.dependencies]`.
  - `gpui_kit::open_window(...)` returns a `Task<Result<(AnyWindowHandle, Entity<V>)>>` (call `.detach()` or handle it asynchronously).
  - Use `gpui_kit::component::TitleBar` (`TitleBar::new()` + `TitleBar::title_bar_options()`) for unified macOS traffic lights and Windows native-style window controls.
  - Switch themes via `gpui_kit::component::theme::{Theme, ThemeMode}` (`Theme::change(...)`).

## 2. GPUI & Async Best Practices

- **Never block the GPUI foreground thread**: No synchronous file I/O, no network I/O, no `Handle::block_on`, no YAML parsing or JS script execution on the UI thread.
- **Fine-grained `Entity` stores**: Keep telemetry, proxies, connections, rules, profiles, logs, and settings in separate `Entity<T>` stores inside `AppStores`. Views must observe only the slices they actually render.
- **Throttle & aggregate in `gale-runtime`**: Do connection diffing, search pre-indexing, process/domain/policy aggregation, and 100ms log batching on Tokio worker threads before notifying GPUI.
- **Virtualize large lists**: `Requests`, `Rules`, and `Logs` must use virtualized tables/lists (`gpui-kit` Table or `uniform_list`). Never render hundreds of unvirtualized row `div()`s.
- **Tabular numbers**: All rates, latencies, byte counts, ports, IPs, and durations must use monospace/tabular formatting to prevent jitter during 1Hz updates.
- **Verify `gpui-kit` APIs before coding**: Always verify exact types, traits, and `IconName` variants against the pinned `gpui-kit` version in Cargo rather than guessing from memory.

## 3. Rust, Safety & Compatibility Standards

- Keep `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace` green after every milestone.
- Avoid `unwrap()` / `expect()` / `panic!()` in non-test production code; propagate structured `GaleError` / `anyhow::Result`.
- `unsafe` is only permitted inside `gale-platform` OS FFI wrappers (macOS / Windows) with an explicit `// SAFETY:` comment.
- Use atomic writes (`write_atomic`: temp file → `sync_all` → rename) for all user config mutations.
- Never write to the user's existing Clash Verge Rev data directory; default to Gale's isolated data directory (`GALE_HOME` override) and treat Clash Verge Rev imports as strictly read-only.
- Redact secrets, subscription tokens, and bearer headers in logs.
- Maintain bilingual `en` / `zh-CN` string coverage in `gale-ui::i18n` for every new UI label.

## 4. Cross-Platform Discipline (macOS + Windows)

- macOS and Windows are first-class targets; Linux is deferred behind platform trait stubs.
- Whenever you modify a platform trait or `#[cfg(target_os = "macos")]` implementation in `gale-platform`, keep the corresponding `#[cfg(target_os = "windows")]` module compiling with matching signatures.
- Never mutate real host system proxy settings inside unit tests; use mock controllers or temp directories.

## 5. Phased Execution Workflow

Follow the phased roadmap in `docs/SPEC.md` (Phase 0 → Phase 4). Before marking any Phase complete:
1. Run `cargo fmt --all -- --check`
2. Run `cargo clippy --workspace --all-targets -- -D warnings`
3. Run `cargo test --workspace`
4. Verify `cargo run -p gale-app -- --mock` runs cleanly with updated UI/behavior.
