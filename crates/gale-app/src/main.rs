#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

extern crate gpui_kit as gpui;

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod tray;

use anyhow::{Context as _, Result};
use clap::Parser;
use gale_runtime::{RuntimeEngine, RuntimeOptions};
use gale_ui::{
    MainWindow, i18n::Locale, install_appearance, install_shortcuts, open_dashboard,
    stores::AppStores, window_options,
};
use gpui_kit::*;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Parser)]
#[command(name = "gale", version, about = "Native Mihomo desktop client")]
struct Cli {
    /// Simulated offline data. Never changes the host proxy or starts a core.
    #[arg(long, conflicts_with = "controller")]
    mock: bool,
    /// External Mihomo controller (Phase 1 transport).
    #[arg(long)]
    controller: Option<String>,
    /// Start and own this Mihomo executable, in Gale's isolated directory.
    #[arg(long, conflicts_with_all = ["controller", "mock"])]
    core: Option<std::path::PathBuf>,
    /// Use the Alpha core path for the managed backend.
    #[arg(long, conflicts_with_all = ["controller", "mock"])]
    alpha: bool,
    /// Open and exercise both windows, then exit. Real backends must connect.
    #[arg(long)]
    smoke_test: bool,
}

actions!(gale, [Quit, Dashboard]);

#[derive(Default)]
struct QuitState(bool);
impl Global for QuitState {}

struct RuntimeOwner {
    _engine: RuntimeEngine,
}
impl Global for RuntimeOwner {}

fn request_quit(cx: &mut App) {
    if cx.global::<QuitState>().0 {
        return;
    }
    cx.global_mut::<QuitState>().0 = true;
    gale_ui::save_dashboard_placement(cx);
    let runtime = cx.global::<AppStores>().runtime.clone();
    cx.spawn(async move |cx| {
        runtime.shutdown().await;
        cx.update(|cx| cx.quit());
    })
    .detach();
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "gale=info,warn".into()),
        )
        .init();
    let engine = RuntimeEngine::start_options(RuntimeOptions {
        mock: cli.mock,
        controller: cli.controller,
        secret: std::env::var("GALE_CONTROLLER_SECRET").ok(),
        core_path: cli.core,
        alpha: cli.alpha,
        ..Default::default()
    })
    .context("start Gale runtime")?;
    let locale = Locale::from_system(&sys_locale::get_locale().unwrap_or_default());
    let smoke_ok = Arc::new(AtomicBool::new(false));
    let result = smoke_ok.clone();
    gpui_kit::application().with_assets(gpui_kit::assets::AllAssets).run(move |cx| {
        gpui_kit::init(cx);
        install_appearance(cx);
        cx.set_global(QuitState::default());
        let stores = AppStores::install(engine.handle.clone(), locale, cx);
        let emergency_shutdown = engine.handle.clone();
        cx.set_global(RuntimeOwner { _engine: engine });
        cx.on_app_quit(move |cx| {
            if !cx.global::<QuitState>().0 { gale_ui::save_dashboard_placement(cx); }
            let runtime = emergency_shutdown.clone();
            async move { runtime.shutdown().await; }
        }).detach();
        cx.on_action(|_: &Quit, cx| request_quit(cx));
        cx.on_action(|_: &Dashboard, cx| open_dashboard(cx));
        cx.bind_keys([
            KeyBinding::new(if cfg!(target_os = "macos") { "cmd-q" } else { "ctrl-q" }, Quit, None),
            KeyBinding::new(if cfg!(target_os = "macos") { "cmd-shift-d" } else { "ctrl-shift-d" }, Dashboard, None),
        ]);
        cx.on_window_closed(|cx, _| { if cx.windows().is_empty() { request_quit(cx); } }).detach();
        let task = gpui_kit::open_window(window_options(false, cx), cx, move |window, cx| {
            window.set_window_title("Gale");
            gale_ui::stores::track_window_visibility(window, cx);
            cx.new(|cx| MainWindow::new(stores, cx))
        });
        cx.spawn(async move |cx| {
            let main = match task.await {
                Ok((handle, entity)) => {
                    cx.update(|cx| install_shortcuts(handle, &entity, cx));
                    #[cfg(any(target_os = "macos", target_os = "windows"))]
                    cx.update(|cx| tray::install(handle, cx));
                    entity
                },
                Err(error) => { tracing::error!(%error, "main window failed"); cx.update(|cx| cx.quit()); return; }
            };
            tracing::info!("main window opened");
            if !cli.smoke_test { result.store(true, Ordering::Relaxed); }
            if cli.smoke_test {
                cx.update(open_dashboard);
                for step in 0..7 {
                    cx.background_executor().timer(Duration::from_millis(450)).await;
                    main.update(cx, |view, cx| view.smoke_step(step, cx));
                    cx.update(|cx| {
                        let mode = if step % 2 == 0 { gpui_kit::component::theme::ThemeMode::Dark }
                            else { gpui_kit::component::theme::ThemeMode::Light };
                        gpui_kit::component::theme::Theme::change(mode, None, cx);
                        let settings = cx.global::<AppStores>().settings.clone();
                        settings.update(cx, |store, cx| { store.locale = store.locale.toggle(); cx.notify(); });
                    });
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
                cx.update(|cx| {
                    let stores = cx.global::<AppStores>();
                    let revision = stores.telemetry.read(cx).0.revision;
                    let windows = cx.windows().len();
                    let connected = stores.settings.read(cx).snapshot.connected;
                    if revision >= 3 && windows == 2 && connected {
                        result.store(true, Ordering::Relaxed);
                        tracing::info!(revision, windows, connected, "native smoke passed: seven pages, themes, locales, shared telemetry");
                    } else { tracing::error!(revision, windows, connected, "native smoke failed"); }
                    request_quit(cx);
                });
            }
        }).detach();
        cx.activate(true);
    });
    anyhow::ensure!(
        smoke_ok.load(Ordering::Relaxed),
        "application startup or native smoke failed"
    );
    Ok(())
}
