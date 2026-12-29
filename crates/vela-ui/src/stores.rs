use crate::i18n::Locale;
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Entity, Global, Window, WindowId, component::theme::ThemeMode,
};
use std::collections::HashSet;
use std::sync::Arc;
use vela_domain::*;
use vela_runtime::{AppUpdateState, RuntimeHandle};

#[derive(Default)]
struct UiActivity {
    visible: HashSet<WindowId>,
    active: Option<AnyWindowHandle>,
}
impl Global for UiActivity {}

fn views_visible(cx: &App) -> bool {
    !cx.global::<UiActivity>().visible.is_empty()
}

pub fn active_window(cx: &App) -> Option<AnyWindowHandle> {
    let windows = cx.windows();
    cx.try_global::<UiActivity>()
        .and_then(|activity| activity.active)
        .filter(|handle| windows.contains(handle))
}

pub fn record_window_activation(window: &Window, cx: &mut App) {
    let handle = window.window_handle();
    let activity = cx.global_mut::<UiActivity>();
    if window.is_window_active() {
        activity.active = Some(handle);
    } else if activity.active == Some(handle) {
        activity.active = None;
    }
}

pub fn track_window_visibility(window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    let id = handle.window_id();
    let desktop_theme = cx
        .global::<AppStores>()
        .settings
        .read(cx)
        .snapshot
        .desktop
        .theme;
    if desktop_theme == ThemePreference::System {
        crate::windows::apply_theme(ThemeMode::from(window.appearance()), cx);
    }
    record_window_activation(window, cx);
    if window.is_visible() {
        let activity = cx.global_mut::<UiActivity>();
        let was_hidden = activity.visible.is_empty();
        activity.visible.insert(id);
        if was_hidden {
            let stores = cx.global::<AppStores>().clone();
            stores.notify_all(cx);
        }
    }
    window
        .observe_window_visibility(move |visibility, window, cx| {
            let activity = cx.global_mut::<UiActivity>();
            if visibility.is_visible() {
                let inserted = activity.visible.insert(id);
                let desktop_theme = cx
                    .global::<AppStores>()
                    .settings
                    .read(cx)
                    .snapshot
                    .desktop
                    .theme;
                if desktop_theme == ThemePreference::System {
                    crate::windows::apply_theme(ThemeMode::from(window.appearance()), cx);
                }
                if inserted {
                    let stores = cx.global::<AppStores>().clone();
                    stores.notify_all(cx);
                    window.refresh();
                }
            } else {
                activity.visible.remove(&id);
                if activity.active == Some(handle) {
                    activity.active = None;
                }
            }
        })
        .detach();
    window
        .observe_window_appearance(|window, cx| {
            let desktop_theme = cx
                .global::<AppStores>()
                .settings
                .read(cx)
                .snapshot
                .desktop
                .theme;
            if desktop_theme == ThemePreference::System {
                crate::windows::apply_theme(ThemeMode::from(window.appearance()), cx);
            }
        })
        .detach();
}

macro_rules! stores {
    ($($store:ident => $snapshot:ty),+ $(,)?) => {
        $(pub struct $store(pub Arc<$snapshot>);)+
    };
}
stores! {
    TelemetryStore => TelemetrySnapshot,
    ProxyStore => ProxySnapshot,
    ConnectionStore => ConnectionSnapshot,
    RuleStore => RuleSnapshot,
    ProfileStore => ProfileSnapshot,
    LogStore => LogSnapshot,
    UpdateStore => AppUpdateState,
    CaptureStore => CaptureSnapshot,
    DnsStreamStore => DnsStreamSnapshot,
    StabilityStore => StabilitySnapshot,
    TrafficHistoryStore => TrafficHistorySnapshot,
    NodeGeoStore => NodeGeoSnapshot,
}

pub struct SettingsStore {
    pub snapshot: Arc<SettingsSnapshot>,
    pub locale: Locale,
}

#[derive(Default)]
pub struct EgressStore {
    pub pending: bool,
    pub result: Option<Arc<Result<EgressReport, VelaError>>>,
    pub probe_pending: bool,
    pub probe_result: Option<Arc<Result<EndpointProbeReport, VelaError>>>,
}

#[derive(Clone, Debug)]
pub struct ToastNotice {
    pub is_error: bool,
    pub message: String,
}

/// Cross-page UI coordination (e.g., jumping from Capture to Rewrite with a YAML draft,
/// or delivering transient top-right toast notifications).
#[derive(Default)]
pub struct WorkspaceBridge {
    pub pending_page: Option<crate::Page>,
    pub pending_yaml_draft: Option<String>,
    pub pending_toolbox_jwt: Option<String>,
    pub pending_toolbox_url: Option<String>,
    pub pending_toasts: Vec<ToastNotice>,
    pub prompted_update_version: Option<String>,
    pub focus_mode: bool,
}

#[derive(Clone)]
pub struct AppStores {
    pub telemetry: Entity<TelemetryStore>,
    pub proxies: Entity<ProxyStore>,
    pub connections: Entity<ConnectionStore>,
    pub rules: Entity<RuleStore>,
    pub profiles: Entity<ProfileStore>,
    pub logs: Entity<LogStore>,
    pub update: Entity<UpdateStore>,
    pub capture: Entity<CaptureStore>,
    pub dns_stream: Entity<DnsStreamStore>,
    pub stability: Entity<StabilityStore>,
    pub traffic_history: Entity<TrafficHistoryStore>,
    pub node_geo: Entity<NodeGeoStore>,
    pub settings: Entity<SettingsStore>,
    pub egress: Entity<EgressStore>,
    pub bridge: Entity<WorkspaceBridge>,
    pub runtime: RuntimeHandle,
}
impl Global for AppStores {}

impl AppStores {
    pub fn install(runtime: RuntimeHandle, locale: Locale, cx: &mut App) -> Self {
        cx.set_global(UiActivity::default());
        cx.on_window_closed(|cx, id| {
            cx.global_mut::<UiActivity>().visible.remove(&id);
        })
        .detach();
        let settings = runtime.settings.borrow().clone();
        crate::windows::apply_theme_preference(settings.desktop.theme, cx);
        let stores = Self {
            telemetry: cx.new(|_| TelemetryStore(runtime.telemetry.borrow().clone())),
            proxies: cx.new(|_| ProxyStore(runtime.proxies.borrow().clone())),
            connections: cx.new(|_| ConnectionStore(runtime.connections.borrow().clone())),
            rules: cx.new(|_| RuleStore(runtime.rules.borrow().clone())),
            profiles: cx.new(|_| ProfileStore(runtime.profiles.borrow().clone())),
            logs: cx.new(|_| LogStore(runtime.logs.borrow().clone())),
            update: cx.new(|_| UpdateStore(runtime.update.borrow().clone())),
            capture: cx.new(|_| CaptureStore(runtime.capture.borrow().clone())),
            dns_stream: cx.new(|_| DnsStreamStore(runtime.dns_stream.borrow().clone())),
            stability: cx.new(|_| StabilityStore(runtime.stability.borrow().clone())),
            traffic_history: cx
                .new(|_| TrafficHistoryStore(runtime.traffic_history.borrow().clone())),
            node_geo: cx.new(|_| NodeGeoStore(runtime.node_geo.borrow().clone())),
            settings: cx.new(|_| SettingsStore {
                locale: mock_locale_override(settings.mock)
                    .unwrap_or_else(|| preferred_locale(settings.desktop.language, locale)),
                snapshot: settings,
            }),
            egress: cx.new(|_| EgressStore::default()),
            bridge: cx.new(|_| WorkspaceBridge::default()),
            runtime,
        };
        // watch::changed is executor-independent. There is no polling timer, block_on,
        // Tokio I/O, or heavy processing on the GPUI foreground executor.
        macro_rules! bridge {
            ($field:ident) => {{
                let mut receiver = stores.runtime.$field.clone();
                let entity = stores.$field.downgrade();
                cx.spawn(async move |cx| {
                    loop {
                        let value = receiver.borrow_and_update().clone();
                        if entity
                            .update(cx, |store, cx| {
                                store.0 = value;
                                if views_visible(cx) {
                                    cx.notify();
                                }
                            })
                            .is_err()
                        {
                            break;
                        }
                        if receiver.changed().await.is_err() {
                            break;
                        }
                    }
                })
                .detach();
            }};
        }
        bridge!(telemetry);
        bridge!(proxies);
        bridge!(connections);
        bridge!(rules);
        bridge!(profiles);
        bridge!(logs);
        bridge!(capture);
        bridge!(dns_stream);
        bridge!(stability);
        bridge!(traffic_history);
        bridge!(node_geo);
        let mut update_rx = stores.runtime.update.clone();
        let update_entity = stores.update.downgrade();
        cx.spawn(async move |cx| {
            loop {
                let value = update_rx.borrow_and_update().clone();
                if update_entity
                    .update(cx, |store, cx| {
                        store.0 = value;
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
                if update_rx.changed().await.is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut receiver = stores.runtime.settings.clone();
        let entity = stores.settings.downgrade();
        cx.spawn(async move |cx| {
            loop {
                let value = receiver.borrow_and_update().clone();
                if entity
                    .update(cx, |store, cx| {
                        if store.snapshot.desktop.theme != value.desktop.theme {
                            crate::windows::apply_theme_preference(value.desktop.theme, cx);
                        }
                        if store.snapshot.desktop.language != value.desktop.language {
                            store.locale = preferred_locale(value.desktop.language, locale);
                        }
                        store.snapshot = value;
                        // Tray actions can change settings while windows are occluded.
                        // The header and native menu need the latest state on return.
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
                if receiver.changed().await.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.set_global(stores.clone());
        stores
    }

    pub fn locale(&self, cx: &App) -> Locale {
        self.settings.read(cx).locale
    }

    pub fn navigate_to(&self, page: crate::Page, cx: &mut App) {
        self.bridge.update(cx, |bridge, cx| {
            bridge.pending_page = Some(page);
            cx.notify();
        });
    }

    pub fn focus_mode(&self, cx: &App) -> bool {
        self.bridge.read(cx).focus_mode
    }

    pub fn set_focus_mode(&self, enabled: bool, cx: &mut App) {
        self.bridge.update(cx, |bridge, cx| {
            if bridge.focus_mode != enabled {
                bridge.focus_mode = enabled;
                cx.notify();
            }
        });
    }

    pub fn open_yaml_draft(&self, yaml: String, cx: &mut App) {
        self.bridge.update(cx, |bridge, cx| {
            bridge.pending_yaml_draft = Some(yaml);
            bridge.pending_page = Some(crate::Page::RewriteRules);
            cx.notify();
        });
    }

    pub fn open_toolbox_jwt(&self, token: String, cx: &mut App) {
        self.bridge.update(cx, |bridge, cx| {
            bridge.pending_toolbox_jwt = Some(token);
            bridge.pending_page = Some(crate::Page::Tools);
            cx.notify();
        });
    }

    pub fn open_toolbox_url(&self, value: String, cx: &mut App) {
        self.bridge.update(cx, |bridge, cx| {
            bridge.pending_toolbox_url = Some(value);
            bridge.pending_page = Some(crate::Page::Tools);
            cx.notify();
        });
    }

    fn notify_all(&self, cx: &mut App) {
        self.telemetry.update(cx, |_, cx| cx.notify());
        self.proxies.update(cx, |_, cx| cx.notify());
        self.connections.update(cx, |_, cx| cx.notify());
        self.rules.update(cx, |_, cx| cx.notify());
        self.profiles.update(cx, |_, cx| cx.notify());
        self.logs.update(cx, |_, cx| cx.notify());
        self.capture.update(cx, |_, cx| cx.notify());
        self.dns_stream.update(cx, |_, cx| cx.notify());
        self.stability.update(cx, |_, cx| cx.notify());
        self.traffic_history.update(cx, |_, cx| cx.notify());
        self.settings.update(cx, |_, cx| cx.notify());
    }

    pub fn send(&self, command: AppCommand, cx: &mut App) {
        if let Err(error) = self.runtime.send(command) {
            self.report_error(error, cx);
        }
    }

    pub(crate) fn report_error(&self, error: vela_domain::VelaError, cx: &mut App) {
        self.settings.update(cx, |store, cx| {
            Arc::make_mut(&mut store.snapshot).error = Some(error.to_string());
            cx.notify();
        });
    }

    pub(crate) fn push_error_toast(&self, message: impl Into<String>, cx: &mut App) {
        let message = message.into();
        if message.trim().is_empty() {
            return;
        }
        self.bridge.update(cx, |bridge, cx| {
            bridge.pending_toasts.push(ToastNotice {
                is_error: true,
                message,
            });
            cx.notify();
        });
    }

    pub(crate) fn push_success_toast(&self, message: impl Into<String>, cx: &mut App) {
        let message = message.into();
        if message.trim().is_empty() {
            return;
        }
        self.bridge.update(cx, |bridge, cx| {
            bridge.pending_toasts.push(ToastNotice {
                is_error: false,
                message,
            });
            cx.notify();
        });
    }

    pub(crate) fn clear_error(&self, cx: &mut App) {
        let had_error = self.settings.read(cx).snapshot.error.is_some();
        if had_error {
            self.settings.update(cx, |store, cx| {
                Arc::make_mut(&mut store.snapshot).error = None;
                cx.notify();
            });
            let _ = self.runtime.send(AppCommand::DismissError);
        }
    }

    pub(crate) fn run_egress_check(&self, cx: &mut App) {
        if self.egress.read(cx).pending {
            return;
        }
        self.egress.update(cx, |store, cx| {
            store.pending = true;
            cx.notify();
        });
        let runtime = self.runtime.clone();
        let egress = self.egress.downgrade();
        let stores = self.clone();
        cx.spawn(async move |cx| {
            let result = runtime.check_egress().await;
            let err_msg = result.as_ref().err().map(ToString::to_string);
            let _ = egress.update(cx, |store, cx| {
                store.pending = false;
                store.result = Some(Arc::new(result));
                cx.notify();
            });
            if let Some(msg) = err_msg {
                cx.update(|cx| stores.push_error_toast(msg, cx));
            }
        })
        .detach();
    }

    pub(crate) fn run_proxy_egress_check(&self, proxy: String, cx: &mut App) {
        if self.egress.read(cx).pending {
            return;
        }
        self.egress.update(cx, |store, cx| {
            store.pending = true;
            cx.notify();
        });
        let runtime = self.runtime.clone();
        let egress = self.egress.downgrade();
        let stores = self.clone();
        cx.spawn(async move |cx| {
            let result = runtime.check_proxy_egress(proxy).await;
            let err_msg = result.as_ref().err().map(ToString::to_string);
            let _ = egress.update(cx, |store, cx| {
                store.pending = false;
                store.result = Some(Arc::new(result));
                cx.notify();
            });
            if let Some(msg) = err_msg {
                cx.update(|cx| stores.push_error_toast(msg, cx));
            }
        })
        .detach();
    }

    pub(crate) fn add_quick_rule(&self, rule: String, cx: &mut App) {
        let stores = self.clone();
        cx.spawn(async move |cx| {
            if let Err(error) = stores.runtime.add_quick_rule(rule).await {
                cx.update(|cx| stores.report_error(error, cx));
            }
        })
        .detach();
    }

    pub fn update_capture_config(&self, config: CaptureConfig, cx: &mut App) {
        let stores = self.clone();
        cx.spawn(async move |cx| {
            if let Err(error) = stores.runtime.update_capture_config(config).await {
                cx.update(|cx| stores.report_error(error, cx));
            }
        })
        .detach();
    }

    pub(crate) fn run_endpoint_probe(&self, target: String, cx: &mut App) {
        if self.egress.read(cx).probe_pending {
            return;
        }
        self.egress.update(cx, |store, cx| {
            store.probe_pending = true;
            store.probe_result = None;
            cx.notify();
        });
        let runtime = self.runtime.clone();
        let egress = self.egress.downgrade();
        let stores = self.clone();
        cx.spawn(async move |cx| {
            let result = runtime.probe_endpoint(target).await;
            let err_msg = result.as_ref().err().map(ToString::to_string);
            let _ = egress.update(cx, |store, cx| {
                store.probe_pending = false;
                store.probe_result = Some(Arc::new(result));
                cx.notify();
            });
            if let Some(msg) = err_msg {
                cx.update(|cx| stores.push_error_toast(msg, cx));
            }
        })
        .detach();
    }
}

fn mock_locale_override(mock: bool) -> Option<Locale> {
    if !mock {
        return None;
    }
    match std::env::var("VELA_MOCK_LOCALE")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "en" | "english" => Some(Locale::En),
        "zh" | "zh-cn" => Some(Locale::ZhCn),
        _ => None,
    }
}

fn preferred_locale(preference: LanguagePreference, system: Locale) -> Locale {
    match preference {
        LanguagePreference::System => system,
        LanguagePreference::En => Locale::En,
        LanguagePreference::ZhCn => Locale::ZhCn,
    }
}
