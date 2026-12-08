#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

extern crate gpui_kit as gpui;

mod subscription_link;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod tray;

use anyhow::{Context as _, Result};
use clap::Parser;
use gpui_kit::*;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use subscription_link::SubscriptionLink;
use vela_runtime::{RuntimeEngine, RuntimeOptions};
use vela_ui::{
    MainWindow, i18n::Locale, install_appearance, install_shortcuts, open_dashboard,
    stores::AppStores, window_options,
};

#[derive(Parser)]
#[command(
    name = "Vela",
    bin_name = "vela",
    version,
    about = "Native Mihomo desktop client"
)]
struct Cli {
    /// Simulated offline data. Never changes the host proxy or starts a core.
    #[arg(long, conflicts_with = "controller")]
    mock: bool,
    /// Seed 10,000 closed connections, a full log buffer and 200 demo nodes.
    #[arg(long, requires = "mock")]
    mock_stress: bool,
    /// External Mihomo controller (Phase 1 transport).
    #[arg(long)]
    controller: Option<String>,
    /// Start and own this Mihomo executable, in Vela's isolated directory.
    #[arg(long, conflicts_with_all = ["controller", "mock"])]
    core: Option<std::path::PathBuf>,
    /// Use the Alpha core path for the managed backend.
    #[arg(long, conflicts_with_all = ["controller", "mock"])]
    alpha: bool,
    /// Open and exercise both windows, then exit. Real backends must connect.
    #[arg(long)]
    smoke_test: bool,
}

actions!(vela, [Quit, Dashboard, CloseWindow]);

#[derive(Default)]
struct QuitState(bool);
impl Global for QuitState {}

struct RuntimeOwner {
    _engine: RuntimeEngine,
}
impl Global for RuntimeOwner {}

#[derive(Default)]
struct TrayReady {
    installed: bool,
    rates_verified: bool,
    #[cfg(target_os = "macos")]
    dock_hidden: bool,
}
impl Global for TrayReady {}

#[derive(Default)]
struct MainHandle {
    handle: Option<AnyWindowHandle>,
    view: Option<WeakEntity<MainWindow>>,
    opening: bool,
    subscription: Option<SubscriptionLink>,
}
impl Global for MainHandle {}

fn may_keep_running(cx: &App) -> bool {
    cfg!(target_os = "macos")
        && cx.global::<TrayReady>().installed
        && !cx.global::<QuitState>().0
        && cx
            .global::<AppStores>()
            .settings
            .read(cx)
            .snapshot
            .desktop
            .keep_running
}

#[cfg(target_os = "macos")]
fn update_dock_visibility(cx: &mut App) {
    let main = cx.global::<MainHandle>();
    let main_visible = main.opening
        || main
            .handle
            .is_some_and(|handle| cx.windows().contains(&handle));
    let state = cx.global::<AppStores>().settings.read(cx);
    let hidden = state.snapshot.desktop.hide_dock || (!main_visible && may_keep_running(cx));
    if cx.global::<TrayReady>().dock_hidden != hidden {
        cx.global_mut::<TrayReady>().dock_hidden = hidden;
        cx.set_activation_policy(if hidden {
            ActivationPolicy::Accessory
        } else {
            ActivationPolicy::Regular
        });
        if !hidden {
            vela_platform::refresh_dock_artwork();
        }
    }
}

fn request_quit(cx: &mut App) {
    if cx.global::<QuitState>().0 {
        return;
    }
    cx.global_mut::<QuitState>().0 = true;
    vela_ui::save_dashboard_placement(cx);
    let runtime = cx.global::<AppStores>().runtime.clone();
    cx.spawn(async move |cx| {
        runtime.shutdown().await;
        cx.update(|cx| cx.quit());
    })
    .detach();
}

#[cfg(target_os = "macos")]
fn install_application_menu(cx: &mut App) {
    fn set_quit_menu(locale: Locale, cx: &App) {
        use vela_ui::i18n::{Text, t};
        cx.set_menus([Menu::new("Vela").items([MenuItem::action(t(locale, Text::Quit), Quit)])]);
    }

    let settings = cx.global::<AppStores>().settings.clone();
    let mut locale = settings.read(cx).locale;
    set_quit_menu(locale, cx);
    cx.observe(&settings, move |settings, cx| {
        let current = settings.read(cx).locale;
        if current != locale {
            locale = current;
            set_quit_menu(locale, cx);
        }
    })
    .detach();
}

fn open_main(cx: &mut App) -> Task<Result<(AnyWindowHandle, Entity<MainWindow>)>> {
    cx.global_mut::<MainHandle>().opening = true;
    #[cfg(target_os = "macos")]
    update_dock_visibility(cx);
    let stores = cx.global::<AppStores>().clone();
    gpui_kit::open_window(window_options(false, cx), cx, move |window, cx| {
        window.set_window_title("Vela");
        vela_ui::stores::track_window_visibility(window, cx);
        cx.new(|cx| MainWindow::new(stores, cx))
    })
}

fn register_main(handle: AnyWindowHandle, main: &Entity<MainWindow>, cx: &mut App) {
    let state = cx.global_mut::<MainHandle>();
    state.handle = Some(handle);
    state.view = Some(main.downgrade());
    state.opening = false;
    if let Some(link) = state.subscription.take() {
        review_subscription(main, link, cx);
    }
    install_shortcuts(handle, main, cx);
}

fn review_subscription(view: &Entity<MainWindow>, link: SubscriptionLink, cx: &mut App) {
    view.update(cx, |view, cx| {
        view.review_subscription(link.source, link.origin, link.name, cx);
    });
    tracing::info!("subscription import is awaiting confirmation");
}

fn open_subscription(link: SubscriptionLink, cx: &mut App) {
    let state = cx.global::<MainHandle>();
    if !state.opening
        && state
            .handle
            .is_some_and(|handle| cx.windows().contains(&handle))
        && let Some(view) = state.view.as_ref().and_then(WeakEntity::upgrade)
    {
        review_subscription(&view, link, cx);
    } else {
        cx.global_mut::<MainHandle>().subscription = Some(link);
    }
    show_main(cx);
}

fn show_main(cx: &mut App) {
    let Some(state) = cx.try_global::<MainHandle>() else {
        return;
    };
    if state.opening || cx.global::<QuitState>().0 {
        return;
    }
    let handle = state.handle;
    cx.activate(true);
    if handle.is_some_and(|handle| {
        handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    }) {
        return;
    }
    let task = open_main(cx);
    cx.spawn(async move |cx| match task.await {
        Ok((handle, main)) => cx.update(|cx| register_main(handle, &main, cx)),
        Err(error) => cx.update(|cx| {
            cx.global_mut::<MainHandle>().opening = false;
            #[cfg(target_os = "macos")]
            update_dock_visibility(cx);
            tracing::error!(%error, "main window could not be reopened");
        }),
    })
    .detach();
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "vela=info,warn".into()),
        )
        .init();
    let engine = RuntimeEngine::start_options(RuntimeOptions {
        mock: cli.mock,
        mock_stress: cli.mock_stress,
        controller: cli.controller,
        secret: std::env::var_os("VELA_CONTROLLER_SECRET")
            .or_else(|| std::env::var_os("GALE_CONTROLLER_SECRET"))
            .and_then(|secret| secret.into_string().ok()),
        core_path: cli.core,
        alpha: cli.alpha,
        ..Default::default()
    })
    .context("start Vela runtime")?;
    let locale = Locale::from_system(&sys_locale::get_locale().unwrap_or_default());
    let smoke_ok = Arc::new(AtomicBool::new(false));
    let result = smoke_ok.clone();
    let app = gpui_kit::application().with_assets(gpui_kit::assets::AllAssets);
    app.on_reopen(show_main);
    let (links, mut incoming) = tokio::sync::mpsc::channel(8);
    app.on_open_urls(move |urls| {
        if let Some(link) = urls.iter().find_map(|url| SubscriptionLink::parse(url)) {
            let _ = links.try_send(link);
        }
    });
    app.run(move |cx| {
        gpui_kit::init(cx);
        #[cfg(target_os = "macos")]
        vela_platform::refresh_dock_artwork();
        install_appearance(cx);
        cx.set_global(QuitState::default());
        cx.set_global(TrayReady::default());
        cx.set_global(MainHandle::default());
        AppStores::install(engine.handle.clone(), locale, cx);
        let emergency_shutdown = engine.handle.clone();
        cx.set_global(RuntimeOwner { _engine: engine });
        cx.on_app_quit(move |cx| {
            if !cx.global::<QuitState>().0 { vela_ui::save_dashboard_placement(cx); }
            let runtime = emergency_shutdown.clone();
            async move { runtime.shutdown().await; }
        }).detach();
        cx.on_action(|_: &Quit, cx| request_quit(cx));
        cx.on_action(|_: &Dashboard, cx| open_dashboard(cx));
        cx.on_action(|_: &CloseWindow, cx| {
            let Some(active) = cx.active_window() else { return };
            vela_ui::save_dashboard_placement(cx);
            let _ = active.update(cx, |_, window, _| window.remove_window());
        });
        cx.bind_keys([
            KeyBinding::new(if cfg!(target_os = "macos") { "cmd-q" } else { "ctrl-q" }, Quit, None),
            KeyBinding::new(if cfg!(target_os = "macos") { "cmd-shift-d" } else { "ctrl-shift-d" }, Dashboard, None),
            KeyBinding::new(if cfg!(target_os = "macos") { "cmd-w" } else { "ctrl-w" }, CloseWindow, None),
        ]);
        #[cfg(target_os = "macos")]
        install_application_menu(cx);
        cx.on_window_closed(|cx, _| {
            let windows = cx.windows();
            let main = cx.global_mut::<MainHandle>();
            if main.handle.is_some_and(|handle| !windows.contains(&handle)) {
                main.handle = None;
                main.view = None;
            }
            #[cfg(target_os = "macos")]
            update_dock_visibility(cx);
            if windows.is_empty() && !may_keep_running(cx) { request_quit(cx); }
        }).detach();
        let task = open_main(cx);
        cx.spawn(async move |cx| {
            while let Some(link) = incoming.recv().await {
                cx.update(|cx| open_subscription(link, cx));
            }
        }).detach();
        cx.spawn(async move |cx| {
            let main = match task.await {
                Ok((handle, entity)) => {
                    cx.update(|cx| register_main(handle, &entity, cx));
                    #[cfg(any(target_os = "macos", target_os = "windows"))]
                    cx.update(|cx| tray::install(cli.smoke_test, cx));
                    entity
                },
                Err(error) => { tracing::error!(%error, "main window failed"); cx.update(|cx| cx.quit()); return; }
            };
            tracing::info!("main window opened");
            if !cli.smoke_test { result.store(true, Ordering::Relaxed); }
            if cli.smoke_test {
                cx.update(open_dashboard);
                for step in 0..if cli.mock_stress { 140 } else { 7 } {
                    cx.background_executor().timer(Duration::from_millis(450)).await;
                    main.update(cx, |view, cx| view.smoke_step(step % 7, cx));
                    cx.update(|cx| {
                        let mode = if step % 2 == 0 { gpui_kit::component::theme::ThemeMode::Dark }
                            else { gpui_kit::component::theme::ThemeMode::Light };
                        gpui_kit::component::theme::Theme::change(mode, None, cx);
                        let settings = cx.global::<AppStores>().settings.clone();
                        settings.update(cx, |store, cx| { store.locale = store.locale.toggle(); cx.notify(); });
                    });
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let previous_main = cx.update(|cx| {
                    let handle = cx.global::<MainHandle>().handle;
                    if let Some(handle) = handle {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                    }
                    handle
                });
                cx.background_executor().timer(Duration::from_millis(200)).await;
                #[cfg(target_os = "macos")]
                let dock_hidden_when_closed = cx.update(|_| !vela_platform::dock_visible());
                #[cfg(not(target_os = "macos"))]
                let dock_hidden_when_closed = true;
                cx.update(show_main);
                cx.background_executor().timer(Duration::from_millis(500)).await;
                cx.update(|cx| {
                    let stores = cx.global::<AppStores>();
                    let revision = stores.telemetry.read(cx).0.revision;
                    let windows = cx.windows().len();
                    let connected = stores.settings.read(cx).snapshot.connected;
                    let status_item_ok = !cfg!(target_os = "macos") || cx.global::<TrayReady>().rates_verified;
                    #[cfg(target_os = "macos")]
                    let dock_ok = dock_hidden_when_closed
                        && (vela_platform::dock_visible() != stores.settings.read(cx).snapshot.desktop.hide_dock);
                    #[cfg(not(target_os = "macos"))]
                    let dock_ok = dock_hidden_when_closed;
                    let reopened = cx.global::<MainHandle>().handle
                        .is_some_and(|handle| Some(handle) != previous_main);
                    let stress_ok = !cli.mock_stress ||
                        (stores.connections.read(cx).0.history.len() == vela_domain::CONNECTION_CAPACITY
                            && stores.logs.read(cx).0.entries.len() == vela_domain::LOG_CAPACITY
                            && stores.proxies.read(cx).0.groups.first().is_some_and(|group| group.nodes.len() == 200));
                    if revision >= 3 && windows == 2 && connected && reopened && stress_ok && status_item_ok && dock_ok {
                        result.store(true, Ordering::Relaxed);
                        tracing::info!(revision, windows, connected, reopened, status_item_ok, dock_ok, stress = cli.mock_stress, "native smoke passed: seven pages, themes, locales, shared telemetry, and main window reopening");
                    } else { tracing::error!(revision, windows, connected, reopened, stress_ok, status_item_ok, dock_ok, "native smoke failed"); }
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
