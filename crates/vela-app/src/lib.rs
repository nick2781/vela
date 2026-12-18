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
    MainWindow, Page, RestartForAppUpdate, i18n::Locale, install_appearance, install_shortcuts,
    open_about, open_dashboard, open_process_dashboard, open_update_check, open_update_dialog,
    set_dashboard_external_hooks, stores::AppStores, window_options,
};

#[derive(Parser)]
#[command(
    name = "Vela",
    bin_name = "vela",
    version,
    about = "Native desktop network toolbox, traffic analyzer & HTTPS debugger"
)]
struct Cli {
    /// Simulated offline data. Never changes the host proxy or starts a core.
    #[arg(long, conflicts_with = "controller")]
    mock: bool,
    /// Seed 10,000 closed connections, a full log buffer and 200 demo nodes.
    #[arg(long, requires = "mock")]
    mock_stress: bool,
    /// Launch only the standalone Vela Dashboard companion app.
    #[arg(long, hide = true)]
    dashboard: bool,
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
    #[cfg(target_os = "macos")]
    #[arg(long, hide = true, requires_all = ["update_parent", "update_version"])]
    apply_update_dir: Option<std::path::PathBuf>,
    #[cfg(target_os = "macos")]
    #[arg(long, hide = true, requires = "apply_update_dir")]
    update_parent: Option<u32>,
    #[cfg(target_os = "macos")]
    #[arg(long, hide = true, requires = "apply_update_dir")]
    update_version: Option<String>,
    /// Output machine-readable JSON (for CLI subcommands & AI agents).
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Option<vela_cli::Command>,
}

actions!(
    vela,
    [
        Quit,
        Dashboard,
        CloseWindow,
        Settings,
        AboutVela,
        CheckForUpdates,
        OpenMainWindow,
        ToggleSystemProxy,
        ToggleTunMode,
        ToggleCaptureProxy
    ]
);
#[cfg(target_os = "macos")]
actions!(vela, [HideVela, HideOthers, ShowAll, Minimize]);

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
    menu_action: Option<MainMenuAction>,
}
impl Global for MainHandle {}

enum MainMenuAction {
    Settings,
    About,
    Updates,
    UpdateDialog,
}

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
#[derive(Default)]
struct DockIconTheme(Option<bool>);
#[cfg(target_os = "macos")]
impl Global for DockIconTheme {}

#[cfg(target_os = "macos")]
fn sync_dock_artwork(force: bool, cx: &mut App) {
    let is_dark = gpui_kit::component::theme::Theme::global(cx).mode.is_dark();
    let changed = cx
        .try_global::<DockIconTheme>()
        .is_none_or(|state| state.0 != Some(is_dark));
    if force || changed {
        cx.set_global(DockIconTheme(Some(is_dark)));
        vela_platform::refresh_dock_artwork(is_dark);
    }
}

#[cfg(target_os = "macos")]
fn install_dock_artwork_observer(cx: &mut App) {
    sync_dock_artwork(true, cx);
    cx.observe_global::<gpui_kit::component::theme::Theme>(|cx| {
        sync_dock_artwork(false, cx);
    })
    .detach();
}

#[cfg(target_os = "macos")]
fn update_dock_visibility(cx: &mut App) {
    let main = cx.global::<MainHandle>();
    let any_visible = main.opening || !cx.windows().is_empty();
    let state = cx.global::<AppStores>().settings.read(cx);
    // Keep Regular policy while any window of this process is open so macOS always shows
    // the top-left menu bar and Cmd+Tab entry; hide the Dock icon once all windows close.
    let hidden = !any_visible && state.snapshot.desktop.hide_dock && may_keep_running(cx);
    if cx.global::<TrayReady>().dock_hidden != hidden {
        cx.global_mut::<TrayReady>().dock_hidden = hidden;
        cx.set_activation_policy(if hidden {
            ActivationPolicy::Accessory
        } else {
            ActivationPolicy::Regular
        });
        if !hidden {
            sync_dock_artwork(true, cx);
            if any_visible {
                cx.activate(true);
            }
        }
    }
}

fn request_quit(cx: &mut App) {
    if cx.global::<QuitState>().0 {
        return;
    }
    cx.global_mut::<QuitState>().0 = true;
    vela_ui::save_dashboard_placement(cx);
    #[cfg(target_os = "macos")]
    if cx.try_global::<MainHandle>().is_some() {
        vela_platform::terminate_helper_dashboard();
    }
    let runtime = cx.global::<AppStores>().runtime.clone();
    cx.spawn(async move |cx| {
        runtime.shutdown().await;
        cx.update(|cx| cx.quit());
    })
    .detach();
}

#[cfg(target_os = "macos")]
fn install_application_menu(dashboard_mode: bool, cx: &mut App) {
    fn set_menus(dashboard_mode: bool, locale: Locale, cx: &App) {
        use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
        use vela_ui::i18n::{Text, t};
        let app_menu = if dashboard_mode {
            Menu::new("Vela Dashboard").items([
                MenuItem::action(t(locale, Text::HideVela), HideVela),
                MenuItem::action(t(locale, Text::HideOthers), HideOthers),
                MenuItem::action(t(locale, Text::ShowAll), ShowAll),
                MenuItem::separator(),
                MenuItem::action(t(locale, Text::Quit), Quit),
            ])
        } else {
            Menu::new("Vela").items([
                MenuItem::action(t(locale, Text::AboutVela), AboutVela),
                MenuItem::action(t(locale, Text::CheckForUpdates), CheckForUpdates),
                MenuItem::separator(),
                MenuItem::action(t(locale, Text::SettingsMenu), Settings),
                MenuItem::separator(),
                MenuItem::os_submenu(t(locale, Text::ServicesMenu), SystemMenuType::Services),
                MenuItem::separator(),
                MenuItem::action(t(locale, Text::HideVela), HideVela),
                MenuItem::action(t(locale, Text::HideOthers), HideOthers),
                MenuItem::action(t(locale, Text::ShowAll), ShowAll),
                MenuItem::separator(),
                MenuItem::action(t(locale, Text::Quit), Quit),
            ])
        };
        let window_menu = if dashboard_mode {
            Menu::new(t(locale, Text::WindowMenu)).items([
                MenuItem::action(t(locale, Text::Minimize), Minimize),
                MenuItem::action(t(locale, Text::CloseWindow), CloseWindow),
            ])
        } else {
            Menu::new(t(locale, Text::WindowMenu)).items([
                MenuItem::action(t(locale, Text::Minimize), Minimize),
                MenuItem::action(t(locale, Text::CloseWindow), CloseWindow),
                MenuItem::separator(),
                MenuItem::action(t(locale, Text::OpenMain), OpenMainWindow),
                MenuItem::action(t(locale, Text::Dashboard), Dashboard),
            ])
        };
        cx.set_menus([
            app_menu,
            Menu::new(t(locale, Text::EditMenu)).items([
                MenuItem::os_action(t(locale, Text::Undo), Undo, OsAction::Undo),
                MenuItem::os_action(t(locale, Text::Redo), Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action(t(locale, Text::Cut), Cut, OsAction::Cut),
                MenuItem::os_action(t(locale, Text::Copy), Copy, OsAction::Copy),
                MenuItem::os_action(t(locale, Text::Paste), Paste, OsAction::Paste),
                MenuItem::os_action(t(locale, Text::SelectAll), SelectAll, OsAction::SelectAll),
            ]),
            window_menu,
        ]);
    }

    cx.on_action(|_: &HideVela, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &Minimize, cx| {
        let Some(window) = frontmost_window(cx) else {
            return;
        };
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, _| window.minimize_window());
        });
    });
    cx.bind_keys([
        KeyBinding::new("cmd-h", HideVela, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimize, None),
    ]);
    let settings = cx.global::<AppStores>().settings.clone();
    let mut locale = settings.read(cx).locale;
    set_menus(dashboard_mode, locale, cx);
    cx.observe(&settings, move |settings, cx| {
        let current = settings.read(cx).locale;
        if current != locale {
            locale = current;
            set_menus(dashboard_mode, locale, cx);
        }
    })
    .detach();
}

fn frontmost_window(cx: &App) -> Option<AnyWindowHandle> {
    vela_ui::stores::active_window(cx)
        .or_else(|| cx.active_window())
        .or_else(|| cx.window_stack().and_then(|stack| stack.into_iter().next()))
        .or_else(|| cx.windows().into_iter().last())
}

fn open_main(cx: &mut App) -> Task<Result<(AnyWindowHandle, Entity<MainWindow>)>> {
    cx.global_mut::<MainHandle>().opening = true;
    #[cfg(target_os = "macos")]
    update_dock_visibility(cx);
    let stores = cx.global::<AppStores>().clone();
    gpui_kit::open_window(window_options(false, cx), cx, move |window, cx| {
        window.set_window_title("Vela");
        vela_ui::stores::track_window_visibility(window, cx);
        cx.new(|cx| MainWindow::new(stores, window, cx))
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
    #[cfg(target_os = "macos")]
    update_dock_visibility(cx);
    cx.activate(true);
    let _ = handle.update(cx, |_, window, _| window.activate_window());
    run_main_menu_action(handle, main, cx);
}

fn run_main_menu_action(handle: AnyWindowHandle, main: &Entity<MainWindow>, cx: &mut App) {
    let Some(action) = cx.global_mut::<MainHandle>().menu_action.take() else {
        return;
    };
    let _ = handle.update(cx, |_, window, cx| {
        main.update(cx, |view, cx| match action {
            MainMenuAction::Settings => view.navigate(Page::Settings, cx),
            MainMenuAction::About => open_about(window, cx),
            MainMenuAction::Updates => open_update_check(window, cx),
            MainMenuAction::UpdateDialog => open_update_dialog(window, cx),
        });
        window.refresh();
    });
}

fn show_main_menu(action: MainMenuAction, cx: &mut App) {
    cx.global_mut::<MainHandle>().menu_action = Some(action);
    show_main(cx);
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
    if let Some(handle) = handle {
        #[cfg(target_os = "macos")]
        update_dock_visibility(cx);
        cx.activate(true);
        if handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            if let Some(main) = cx
                .global::<MainHandle>()
                .view
                .as_ref()
                .and_then(WeakEntity::upgrade)
            {
                run_main_menu_action(handle, &main, cx);
            }
            return;
        }
    }
    let task = open_main(cx);
    cx.activate(true);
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

fn run_standalone_dashboard(cli: Cli) -> Result<()> {
    let engine = RuntimeEngine::start_options(RuntimeOptions {
        mock: cli.mock,
        mock_stress: cli.mock_stress,
        dashboard_client: true,
        ..Default::default()
    })
    .context("start Vela Dashboard runtime")?;
    let locale = Locale::from_system(&sys_locale::get_locale().unwrap_or_default());
    let app = gpui_kit::application().with_assets(VelaAssets);
    app.on_reopen(|cx| {
        if let Some(window) = frontmost_window(cx) {
            cx.activate(true);
            let _ = window.update(cx, |_, window, _| window.activate_window());
        } else {
            open_dashboard(cx);
        }
    });
    app.run(move |cx| {
        gpui_kit::init(cx);
        if let Err(error) = install_appearance(cx) {
            tracing::warn!(%error, "using gpui-kit’s default theme");
        }
        cx.set_global(QuitState::default());
        AppStores::install(engine.handle.clone(), locale, cx);
        #[cfg(target_os = "macos")]
        install_dock_artwork_observer(cx);
        let emergency_shutdown = engine.handle.clone();
        cx.set_global(RuntimeOwner { _engine: engine });
        cx.on_app_quit(move |cx| {
            if !cx.global::<QuitState>().0 {
                vela_ui::save_dashboard_placement(cx);
            }
            let runtime = emergency_shutdown.clone();
            async move {
                runtime.shutdown().await;
            }
        })
        .detach();
        cx.on_action(|_: &Quit, cx| request_quit(cx));
        cx.on_action(|_: &CloseWindow, cx| {
            let Some(active) = frontmost_window(cx) else {
                return;
            };
            cx.defer(move |cx| {
                vela_ui::save_dashboard_placement(cx);
                let _ = active.update(cx, |_, window, _| window.remove_window());
            });
        });
        cx.bind_keys([
            KeyBinding::new(
                if cfg!(target_os = "macos") {
                    "cmd-q"
                } else {
                    "ctrl-q"
                },
                Quit,
                None,
            ),
            KeyBinding::new(
                if cfg!(target_os = "macos") {
                    "cmd-w"
                } else {
                    "ctrl-w"
                },
                CloseWindow,
                None,
            ),
        ]);
        #[cfg(target_os = "macos")]
        install_application_menu(true, cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                request_quit(cx);
            }
        })
        .detach();
        if let Some(process) = vela_runtime::take_dashboard_process_focus() {
            open_process_dashboard(process, cx);
        } else {
            open_dashboard(cx);
        }
        if cli.mock {
            apply_mock_preview_overrides(None, cx);
        }
        cx.activate(true);
    });
    Ok(())
}

pub fn run(default_dashboard: bool) -> Result<()> {
    let cli = Cli::parse();
    if let Some(command) = cli.command {
        return vela_cli::run(command, cli.json);
    }
    #[cfg(target_os = "macos")]
    if let Some(stage) = &cli.apply_update_dir {
        vela_runtime::finish_app_update(
            stage,
            cli.update_parent.context("missing Vela parent process")?,
            cli.update_version
                .as_deref()
                .context("missing Vela update version")?,
        )?;
        return Ok(());
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "vela=info,warn".into()),
        )
        .init();
    if default_dashboard || cli.dashboard {
        return run_standalone_dashboard(cli);
    }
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
    let app = gpui_kit::application().with_assets(VelaAssets);
    app.on_reopen(|cx| {
        if let Some(window) = frontmost_window(cx) {
            cx.activate(true);
            let _ = window.update(cx, |_, window, _| window.activate_window());
        } else {
            show_main(cx);
        }
    });
    let (links, mut incoming) = tokio::sync::mpsc::channel(8);
    app.on_open_urls(move |urls| {
        if let Some(link) = urls.iter().find_map(|url| SubscriptionLink::parse(url)) {
            let _ = links.try_send(link);
        }
    });
    app.run(move |cx| {
        gpui_kit::init(cx);
        if let Err(error) = install_appearance(cx) {
            tracing::warn!(%error, "using gpui-kit’s default theme");
        }
        cx.set_global(QuitState::default());
        cx.set_global(TrayReady::default());
        cx.set_global(MainHandle::default());
        AppStores::install(engine.handle.clone(), locale, cx);
        #[cfg(target_os = "macos")]
        install_dock_artwork_observer(cx);
        #[cfg(target_os = "macos")]
        if !cli.smoke_test {
            let mock = cli.mock;
            set_dashboard_external_hooks(
                Arc::new(move |process| {
                    if let Some(process) = process {
                        vela_runtime::request_dashboard_process_focus(&process);
                    }
                    vela_platform::launch_helper_dashboard(mock)
                }),
                Arc::new(vela_platform::helper_dashboard_running),
                cx,
            );
        }
        let emergency_shutdown = engine.handle.clone();
        cx.set_global(RuntimeOwner { _engine: engine });
        cx.on_app_quit(move |cx| {
            if !cx.global::<QuitState>().0 {
                vela_ui::save_dashboard_placement(cx);
            }
            let runtime = emergency_shutdown.clone();
            async move {
                runtime.shutdown().await;
            }
        })
        .detach();
        cx.on_action(|_: &Quit, cx| request_quit(cx));
        cx.on_action(|_: &RestartForAppUpdate, cx| request_quit(cx));
        cx.on_action(|_: &Dashboard, cx| cx.defer(open_dashboard));
        cx.on_action(|_: &OpenMainWindow, cx| cx.defer(show_main));
        cx.on_action(|_: &ToggleSystemProxy, cx| {
            let stores = cx.global::<AppStores>().clone();
            let snapshot = &stores.settings.read(cx).snapshot;
            if !snapshot.busy && (snapshot.connected || snapshot.system_proxy) {
                let next = !snapshot.system_proxy;
                stores.send(vela_domain::AppCommand::SetSystemProxy(next), cx);
            }
        });
        cx.on_action(|_: &ToggleTunMode, cx| {
            let stores = cx.global::<AppStores>().clone();
            let snapshot = &stores.settings.read(cx).snapshot;
            if snapshot.can_toggle_tun() {
                let next = !snapshot.tun;
                stores.send(vela_domain::AppCommand::SetTun(next), cx);
            }
        });
        cx.on_action(|_: &ToggleCaptureProxy, cx| {
            let stores = cx.global::<AppStores>().clone();
            let mut next = stores.capture.read(cx).0.config.clone();
            next.enabled = !next.enabled;
            stores.update_capture_config(next, cx);
        });
        cx.on_action(|_: &Settings, cx| {
            cx.defer(|cx| show_main_menu(MainMenuAction::Settings, cx));
        });
        cx.on_action(|_: &AboutVela, cx| {
            cx.defer(|cx| show_main_menu(MainMenuAction::About, cx));
        });
        cx.on_action(|_: &CheckForUpdates, cx| {
            cx.defer(|cx| show_main_menu(MainMenuAction::Updates, cx));
        });
        cx.on_action(|_: &CloseWindow, cx| {
            let Some(active) = frontmost_window(cx) else {
                return;
            };
            cx.defer(move |cx| {
                vela_ui::save_dashboard_placement(cx);
                let _ = active.update(cx, |_, window, _| window.remove_window());
            });
        });
        cx.bind_keys([
            KeyBinding::new(
                if cfg!(target_os = "macos") {
                    "cmd-q"
                } else {
                    "ctrl-q"
                },
                Quit,
                None,
            ),
            KeyBinding::new(
                if cfg!(target_os = "macos") {
                    "cmd-shift-d"
                } else {
                    "ctrl-shift-d"
                },
                Dashboard,
                None,
            ),
            KeyBinding::new(
                if cfg!(target_os = "macos") {
                    "cmd-w"
                } else {
                    "ctrl-w"
                },
                CloseWindow,
                None,
            ),
            KeyBinding::new(
                if cfg!(target_os = "macos") {
                    "cmd-o"
                } else {
                    "ctrl-o"
                },
                OpenMainWindow,
                None,
            ),
            KeyBinding::new(
                if cfg!(target_os = "macos") {
                    "cmd-shift-p"
                } else {
                    "ctrl-shift-p"
                },
                ToggleSystemProxy,
                None,
            ),
            KeyBinding::new(
                if cfg!(target_os = "macos") {
                    "cmd-shift-t"
                } else {
                    "ctrl-shift-t"
                },
                ToggleTunMode,
                None,
            ),
            KeyBinding::new(
                if cfg!(target_os = "macos") {
                    "cmd-shift-c"
                } else {
                    "ctrl-shift-c"
                },
                ToggleCaptureProxy,
                None,
            ),
            KeyBinding::new(
                if cfg!(target_os = "macos") {
                    "cmd-,"
                } else {
                    "ctrl-,"
                },
                Settings,
                None,
            ),
        ]);
        #[cfg(target_os = "macos")]
        install_application_menu(false, cx);
        cx.on_window_closed(|cx, _| {
            let windows = cx.windows();
            let main = cx.global_mut::<MainHandle>();
            if main.handle.is_some_and(|handle| !windows.contains(&handle)) {
                main.handle = None;
                main.view = None;
            }
            #[cfg(target_os = "macos")]
            update_dock_visibility(cx);
            if windows.is_empty() && !may_keep_running(cx) {
                request_quit(cx);
            }
        })
        .detach();
        let task = open_main(cx);
        let mut reopen_dashboard = cx.global::<AppStores>().runtime.reopen_dashboard.clone();
        cx.spawn(async move |cx| {
            loop {
                if *reopen_dashboard.borrow_and_update() {
                    cx.update(open_dashboard);
                    break;
                }
                if reopen_dashboard.changed().await.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            while let Some(link) = incoming.recv().await {
                cx.update(|cx| open_subscription(link, cx));
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            let main = match task.await {
                Ok((handle, entity)) => {
                    cx.update(|cx| register_main(handle, &entity, cx));
                    #[cfg(any(target_os = "macos", target_os = "windows"))]
                    cx.update(|cx| tray::install(cli.smoke_test, cx));
                    entity
                }
                Err(error) => {
                    tracing::error!(%error, "main window failed");
                    cx.update(|cx| cx.quit());
                    return;
                }
            };
            tracing::info!("main window opened");
            if !cli.smoke_test {
                result.store(true, Ordering::Relaxed);
                if cli.mock {
                    cx.update(|cx| apply_mock_preview_overrides(Some(&main), cx));
                }
            }
            if cli.smoke_test {
                cx.update(open_dashboard);
                let page_count = Page::ALL.len();
                for step in 0..if cli.mock_stress { 140 } else { page_count } {
                    cx.background_executor()
                        .timer(Duration::from_millis(450))
                        .await;
                    main.update(cx, |view, cx| view.smoke_step(step % page_count, cx));
                    cx.update(|cx| {
                        let mode = if step % 2 == 0 {
                            gpui_kit::component::theme::ThemeMode::Dark
                        } else {
                            gpui_kit::component::theme::ThemeMode::Light
                        };
                        gpui_kit::component::theme::Theme::change(mode, None, cx);
                        let settings = cx.global::<AppStores>().settings.clone();
                        settings.update(cx, |store, cx| {
                            store.locale = store.locale.toggle();
                            cx.notify();
                        });
                    });
                }
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let previous_main = cx.update(|cx| {
                    let handle = cx.global::<MainHandle>().handle;
                    for window in cx.windows() {
                        let _ = window.update(cx, |_, window, _| window.remove_window());
                    }
                    handle
                });
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                #[cfg(target_os = "macos")]
                let dock_hidden_when_closed = cx.update(|_| !vela_platform::dock_visible());
                #[cfg(not(target_os = "macos"))]
                let dock_hidden_when_closed = true;
                cx.update(|cx| {
                    open_dashboard(cx);
                    cx.dispatch_action(&Settings);
                });
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let (
                    revision,
                    windows,
                    connected,
                    reopened,
                    settings_open,
                    stress_ok,
                    status_item_ok,
                    dock_ok,
                    theme_ok,
                ) = cx.update(|cx| {
                    let stores = cx.global::<AppStores>();
                    let revision = stores.telemetry.read(cx).0.revision;
                    let windows = cx.windows().len();
                    let connected = stores.settings.read(cx).snapshot.connected;
                    let status_item_ok =
                        !cfg!(target_os = "macos") || cx.global::<TrayReady>().rates_verified;
                    let theme = gpui_kit::component::theme::Theme::global(cx);
                    let system_font = ".SystemUIFont";
                    let theme_ok = theme.light_theme.name == "Vela Light"
                        && theme.dark_theme.name == "Vela Dark"
                        && [&theme.light_theme, &theme.dark_theme]
                            .iter()
                            .all(|config| {
                                config.font_family.as_deref() == Some(system_font)
                                    && config.mono_font_family.as_deref() == Some(system_font)
                            })
                        && theme.font_family == system_font
                        && theme.mono_font_family == system_font;
                    #[cfg(target_os = "macos")]
                    let dock_ok = dock_hidden_when_closed && vela_platform::dock_visible();
                    #[cfg(not(target_os = "macos"))]
                    let dock_ok = dock_hidden_when_closed;
                    let reopened = cx
                        .global::<MainHandle>()
                        .handle
                        .is_some_and(|handle| Some(handle) != previous_main);
                    let settings_open = cx
                        .global::<MainHandle>()
                        .view
                        .as_ref()
                        .and_then(WeakEntity::upgrade)
                        .is_some_and(|main| main.read(cx).page() == Page::Settings);
                    let stress_ok = !cli.mock_stress
                        || (stores.connections.read(cx).0.history.len()
                            == vela_domain::CONNECTION_CAPACITY
                            && stores.logs.read(cx).0.entries.len() == vela_domain::LOG_CAPACITY
                            && stores
                                .proxies
                                .read(cx)
                                .0
                                .groups
                                .first()
                                .is_some_and(|group| group.nodes.len() == 200));
                    if let Some(handle) = cx.global::<MainHandle>().handle {
                        let _ = handle.update(cx, |_, window, cx| {
                            window.dispatch_action(CloseWindow.boxed_clone(), cx);
                        });
                    }
                    (
                        revision,
                        windows,
                        connected,
                        reopened,
                        settings_open,
                        stress_ok,
                        status_item_ok,
                        dock_ok,
                        theme_ok,
                    )
                });
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                cx.update(|cx| {
                    let close_action_ok = cx.windows().len() == 1;
                    if revision >= 3
                        && windows == 2
                        && connected
                        && reopened
                        && settings_open
                        && stress_ok
                        && status_item_ok
                        && dock_ok
                        && theme_ok
                        && close_action_ok
                    {
                        result.store(true, Ordering::Relaxed);
                        tracing::info!(
                            revision,
                            windows,
                            connected,
                            reopened,
                            settings_open,
                            status_item_ok,
                            dock_ok,
                            theme_ok,
                            close_action_ok,
                            stress = cli.mock_stress,
                            "native smoke passed: seven pages, themes, locales, shared telemetry, CloseWindow, and reopening Settings"
                        );
                    } else {
                        tracing::error!(
                            revision,
                            windows,
                            connected,
                            reopened,
                            settings_open,
                            stress_ok,
                            status_item_ok,
                            dock_ok,
                            theme_ok,
                            close_action_ok,
                            "native smoke failed"
                        );
                    }
                    request_quit(cx);
                });
            }
        })
        .detach();
        cx.activate(true);
    });
    anyhow::ensure!(
        smoke_ok.load(Ordering::Relaxed),
        "application startup or native smoke failed"
    );
    Ok(())
}

fn apply_mock_preview_overrides(main: Option<&Entity<MainWindow>>, cx: &mut App) {
    let stores = cx.global::<AppStores>().clone();
    if let Ok(theme) = std::env::var("VELA_MOCK_THEME") {
        let parsed = match theme.trim().to_ascii_lowercase().as_str() {
            "light" => Some((
                vela_domain::ThemePreference::Light,
                gpui_kit::component::theme::ThemeMode::Light,
            )),
            "dark" => Some((
                vela_domain::ThemePreference::Dark,
                gpui_kit::component::theme::ThemeMode::Dark,
            )),
            _ => None,
        };
        if let Some((pref, mode)) = parsed {
            gpui_kit::component::theme::Theme::change(mode, None, cx);
            stores.send(
                vela_domain::AppCommand::UpdateDesktop(vela_domain::DesktopSetting::Theme(pref)),
                cx,
            );
        }
    }
    if let Ok(lang) = std::env::var("VELA_MOCK_LOCALE") {
        let pref = match lang.trim().to_ascii_lowercase().as_str() {
            "en" | "english" => Some(vela_domain::LanguagePreference::En),
            "zh" | "zh-cn" => Some(vela_domain::LanguagePreference::ZhCn),
            _ => None,
        };
        if let Some(pref) = pref {
            stores.send(
                vela_domain::AppCommand::UpdateDesktop(vela_domain::DesktopSetting::Language(pref)),
                cx,
            );
        }
    }
    if let (Some(main), Ok(page)) = (main, std::env::var("VELA_MOCK_PAGE")) {
        let target = match page.trim().to_ascii_lowercase().as_str() {
            "overview" | "activity" => Some(Page::Overview),
            "requests" => Some(Page::Requests),
            "history" => Some(Page::History),
            "capture" => Some(Page::Capture),
            "rewrite" | "yaml" | "mock" => Some(Page::RewriteRules),
            "tools" | "toolbox" => Some(Page::Tools),
            "plugins" | "proto" | "protobuf" => Some(Page::Plugins),
            "connectivity" => Some(Page::Connectivity),
            "policy" => Some(Page::Policy),
            "rules" => Some(Page::Rules),
            "profiles" => Some(Page::Profiles),
            "logs" => Some(Page::Logs),
            "settings" => Some(Page::Settings),
            _ => None,
        };
        if let Some(target) = target {
            main.update(cx, |view, cx| view.navigate(target, cx));
        }
    }
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn vela_desktop_main(dashboard: u8) -> i32 {
    match run(dashboard != 0) {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("vela: {error:?}");
            1
        }
    }
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
pub extern "C" fn vela_cli_main() -> i32 {
    match vela_cli::run_standalone() {
        Ok(()) => 0,
        Err(error) => {
            eprintln!("vela: {error:?}");
            1
        }
    }
}

gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        AppWindow,
        ArrowLeftRight,
        ArrowUpDown,
        ArrowUpRight,
        Bug,
        ChevronsDownUp,
        Clock,
        Columns3Cog,
        Command,
        Download,
        FileCode,
        FilePlus,
        FileSliders,
        Gauge,
        Import,
        Keyboard,
        Laptop,
        LayoutGrid,
        Link,
        ListFilter,
        LocateFixed,
        Pencil,
        Pin,
        PinOff,
        QrCode,
        Radar,
        Route,
        Save,
        Shield,
        ShieldCheck,
        Smartphone,
        Trash,
        Unplug,
        Upload,
        Waypoints,
        Wifi,
        Zap,
    ]
);

#[derive(Clone, Copy, Debug, Default)]
struct VelaAssets;

impl gpui_kit::AssetSource for VelaAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<gpui_kit::SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[cfg(test)]
mod asset_tests {
    use super::VelaAssets;
    use gpui_kit::{AssetSource as _, assets::IconName};

    #[test]
    fn vela_assets_bundle_includes_every_used_icon() {
        let icons = [
            IconName::AppWindow,
            IconName::ArrowDown,
            IconName::ArrowLeftRight,
            IconName::ArrowUp,
            IconName::ArrowUpDown,
            IconName::ArrowUpRight,
            IconName::Bot,
            IconName::Bug,
            IconName::Check,
            IconName::ChevronDown,
            IconName::ChevronRight,
            IconName::ChevronsDownUp,
            IconName::ChevronsUpDown,
            IconName::CircleAlert,
            IconName::CircleCheck,
            IconName::CircleX,
            IconName::Clock,
            IconName::Columns3Cog,
            IconName::Command,
            IconName::Copy,
            IconName::Download,
            IconName::Ellipsis,
            IconName::FileCode,
            IconName::FilePlus,
            IconName::FileSliders,
            IconName::FileText,
            IconName::FolderOpen,
            IconName::Gauge,
            IconName::Globe,
            IconName::Import,
            IconName::Info,
            IconName::Keyboard,
            IconName::Laptop,
            IconName::LayoutDashboard,
            IconName::LayoutGrid,
            IconName::Link,
            IconName::ListFilter,
            IconName::LocateFixed,
            IconName::MemoryStick,
            IconName::PanelLeft,
            IconName::PanelRight,
            IconName::Pause,
            IconName::Pencil,
            IconName::Pin,
            IconName::PinOff,
            IconName::Play,
            IconName::Plus,
            IconName::QrCode,
            IconName::Radar,
            IconName::RefreshCw,
            IconName::RotateCw,
            IconName::Route,
            IconName::Save,
            IconName::Search,
            IconName::Settings,
            IconName::Shield,
            IconName::ShieldCheck,
            IconName::Smartphone,
            IconName::SquareTerminal,
            IconName::Trash,
            IconName::Undo,
            IconName::Unplug,
            IconName::Upload,
            IconName::Waypoints,
            IconName::Wifi,
            IconName::Zap,
        ];
        for icon in icons {
            let path = icon.path();
            assert!(
                matches!(VelaAssets.load(&path), Ok(Some(_))),
                "missing bundled icon asset: {path}"
            );
        }
    }
}
