use crate::i18n::Locale;
use gale_domain::*;
use gale_runtime::RuntimeHandle;
use gpui_kit::{App, AppContext, Entity, Global};
use std::sync::Arc;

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
}

pub struct SettingsStore {
    pub snapshot: Arc<SettingsSnapshot>,
    pub locale: Locale,
}

#[derive(Clone)]
pub struct AppStores {
    pub telemetry: Entity<TelemetryStore>,
    pub proxies: Entity<ProxyStore>,
    pub connections: Entity<ConnectionStore>,
    pub rules: Entity<RuleStore>,
    pub profiles: Entity<ProfileStore>,
    pub logs: Entity<LogStore>,
    pub settings: Entity<SettingsStore>,
    pub runtime: RuntimeHandle,
}
impl Global for AppStores {}

impl AppStores {
    pub fn install(runtime: RuntimeHandle, locale: Locale, cx: &mut App) -> Self {
        let stores = Self {
            telemetry: cx.new(|_| TelemetryStore(runtime.telemetry.borrow().clone())),
            proxies: cx.new(|_| ProxyStore(runtime.proxies.borrow().clone())),
            connections: cx.new(|_| ConnectionStore(runtime.connections.borrow().clone())),
            rules: cx.new(|_| RuleStore(runtime.rules.borrow().clone())),
            profiles: cx.new(|_| ProfileStore(runtime.profiles.borrow().clone())),
            logs: cx.new(|_| LogStore(runtime.logs.borrow().clone())),
            settings: cx.new(|_| SettingsStore {
                snapshot: runtime.settings.borrow().clone(),
                locale,
            }),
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
            }};
        }
        bridge!(telemetry);
        bridge!(proxies);
        bridge!(connections);
        bridge!(rules);
        bridge!(profiles);
        bridge!(logs);
        let mut receiver = stores.runtime.settings.clone();
        let entity = stores.settings.downgrade();
        cx.spawn(async move |cx| {
            loop {
                let value = receiver.borrow_and_update().clone();
                if entity
                    .update(cx, |store, cx| {
                        store.snapshot = value;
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

    pub fn send(&self, command: AppCommand, cx: &mut App) {
        if let Err(error) = self.runtime.send(command) {
            self.settings.update(cx, |store, cx| {
                Arc::make_mut(&mut store.snapshot).error = Some(error.to_string());
                cx.notify();
            });
        }
    }
}
