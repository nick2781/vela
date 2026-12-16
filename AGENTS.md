# Vela engineering guide

Read [SPEC](docs/SPEC.md) for architecture, product scope, and current progress.
Use the Rust version in [rust-toolchain.toml](rust-toolchain.toml). Use Vela in
user-facing text, `vela-*` for Cargo packages, `vela` for the executable,
`dev.vela.app` for the application ID, and `VELA_` for environment variables.

## Workspace and GPUI

- Keep `vela-domain`, `vela-mihomo`, `vela-service`, `vela-config`,
  `vela-platform`, and `vela-runtime` free of GPUI dependencies. Enable
  `gpui-kit 1.0.0` (with `default-features = false` and `gpui-fast`) through
  the workspace dependency with the Tree-sitter YAML and JavaScript features.
  Use the facade for GPUI APIs and components. Adding direct `gpui`,
  `gpui-component`, or `gpui-tray` dependencies can introduce incompatible
  versions and is prohibited.
- Check the installed `gpui-kit` source before relying on a new API. Use
  `TitleBar::new()` and `TitleBar::title_bar_options()`. Await or detach the
  `Task<Result<(AnyWindowHandle, Entity<V>)>>` returned by `open_window`.
  Apply light and dark themes with `component::theme::Theme::change`.
- Register `.with_assets(gpui_kit::assets::AllAssets)` at startup and use the
  built-in Lucide `IconName` for every in-app icon. Custom artwork is reserved
  for OS packaging and tray icons.
  Maintain English and Simplified Chinese strings in `vela-ui::i18n`.

## Runtime and views

- Route filesystem, network, child-process I/O, YAML parsing, and JavaScript
  execution through `RuntimeHandle` and the background runtime. Keep GPUI's
  foreground thread free of blocking work, including `block_on`.
- Keep seven independent entities in `AppStores` and observe only the slices
  a view renders. Share the runtime and stores between the main window and
  Dashboard. Diff connections, prepare searches, aggregate traffic, and batch
  logs at 100 ms on Tokio workers.
- Virtualize Requests, Rules, and Logs. Use the system interface font throughout,
  including the editor. Use tabular figures with a plain zero for rates, bytes,
  latency, ports, IP addresses, and durations.

## Storage and platform integrations

- Write Vela configuration through `write_atomic`. Import Clash Verge Rev
  data read-only, and keep credentials, subscription URLs with tokens, and
  bearer headers out of logs, screenshots, commits, and release assets.
- Keep legacy names confined to compatibility reads for existing data folders,
  environment variables, and subscription links. Open the existing repository
  in place so its saved profiles, paths, and instance lock stay valid.
- Propagate structured errors or `anyhow::Result` in production code. Avoid
  `unwrap`, `expect`, and `panic!` on production paths. Limit
  `unsafe` to OS FFI wrappers in `vela-platform` and explain each block with
  a `// SAFETY:` comment.
- Keep corresponding macOS and Windows platform signatures compatible. Keep
  Linux support behind stubs where the platform integration is deferred.
  Unit tests use temporary data or mock controllers for OS settings.

## Verification and releases

Before marking a phase complete, run:

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
python3 scripts/check-boundaries.py
cargo run --locked -p vela-app -- --mock
```

Use `--mock --smoke-test` for a bounded two-window desktop check. See the
[verification records](docs/IMPLEMENTATION.md) for real Mihomo and platform
checks. When recording progress in SPEC, state the tested platform and
distinguish mock coverage, hosted builds, and native application runs.

For releases, use a `v` tag that matches the workspace version in `Cargo.toml`.
The [macOS workflow](.github/workflows/macos.yml) verifies both architectures
and publishes their DMGs and checksums. To retry an existing tag from the
current workflow, dispatch it on `main` with `release_tag`.
