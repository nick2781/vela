use gale_domain::AppCommand;
use gale_platform::tray::{PlatformTray, TrayAction, TrayLabels};
use gale_ui::{
    i18n::{Locale, Text, t},
    open_dashboard,
    stores::AppStores,
};
use gpui_kit::*;
use std::time::Duration;

fn labels(locale: Locale) -> TrayLabels<'static> {
    TrayLabels {
        open: t(locale, Text::OpenMain),
        dashboard: t(locale, Text::Dashboard),
        proxy: t(locale, Text::SystemProxy),
        tun: t(locale, Text::Tun),
        shell: t(locale, Text::CopyShellProxy),
        mode: t(locale, Text::OutboundMode),
        direct: t(locale, Text::Direct),
        rule: t(locale, Text::RuleMode),
        global: t(locale, Text::Global),
        refresh: t(locale, Text::RefreshSubscription),
        policies: t(locale, Text::ProxyGroups),
        profiles: t(locale, Text::Profile),
        processes: t(locale, Text::ActiveProcesses),
        quit: t(locale, Text::Quit),
    }
}

pub fn install(smoke_test: bool, cx: &mut App) {
    let stores = cx.global::<AppStores>();
    let mut tray = match PlatformTray::new(labels(stores.locale(cx))) {
        Ok(tray) => tray,
        Err(error) => {
            tracing::warn!(%error, "tray initialization failed");
            return;
        }
    };
    cx.global_mut::<super::TrayReady>().installed = true;
    tracing::info!("native tray initialized");
    cx.spawn(async move |cx| {
        let mut ticks = 0_u64;
        let mut accessory = false;
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            ticks += 1;
            cx.update(|cx| {
                let stores = cx.global::<AppStores>().clone();
                let action = tray.poll();
                let state = stores.settings.read(cx);
                let profiles = stores.profiles.read(cx).0.clone();
                let refreshable = profiles.profiles.iter().find(|profile| {
                    profile.refreshable && profiles.selected.as_deref() == Some(&profile.id)
                });
                let hide_dock = state.snapshot.desktop.hide_dock;
                let enabled = state.snapshot.system_proxy;
                let tun = state.snapshot.tun;
                let can_toggle_tun = state.snapshot.connected
                    && (state.snapshot.mock || !state.snapshot.managed_core || tun);
                let mixed_port = state.snapshot.mixed_port;
                let can_copy_shell = cfg!(target_os = "macos")
                    && state.snapshot.connected
                    && !state.snapshot.mock
                    && state.snapshot.managed_core
                    && mixed_port > 0;
                if ticks.is_multiple_of(7) {
                    let telemetry = &stores.telemetry.read(cx).0;
                    let rates = format!(
                        "↑ {}  ↓ {}",
                        rate(telemetry.traffic.upload),
                        rate(telemetry.traffic.download)
                    );
                    let rate_title = state
                        .snapshot
                        .desktop
                        .menu_bar_rates
                        .then_some(rates.as_str());
                    tray.update(
                        labels(state.locale),
                        state.snapshot.system_proxy,
                        &format!("Vela · {rates}"),
                        rate_title,
                    );
                    tray.update_routing(
                        labels(state.locale),
                        state.snapshot.mode,
                        state.snapshot.connected,
                        refreshable.is_some() && !state.snapshot.busy,
                    );
                    tray.update_controls(labels(state.locale), tun, can_toggle_tun, can_copy_shell);
                    if let Err(error) = tray.update_profiles(
                        t(state.locale, Text::Profile),
                        &profiles,
                        state.snapshot.connected && !state.snapshot.busy && !state.snapshot.mock,
                    ) {
                        tracing::warn!(%error, "native tray profile menu failed");
                    }
                    if let Err(error) = tray.update_processes(
                        t(state.locale, Text::ActiveProcesses),
                        &stores.connections.read(cx).0.by_process,
                    ) {
                        tracing::warn!(%error, "native tray process menu failed");
                    }
                    let group_label = t(state.locale, Text::ProxyGroups);
                    if let Err(error) = tray.update_policies(
                        group_label,
                        &stores.proxies.read(cx).0.groups,
                        state.snapshot.connected,
                    ) {
                        tracing::warn!(%error, "native tray policy menu failed");
                    }
                    if smoke_test && tray.shows_title(rate_title.unwrap_or_default()) {
                        cx.global_mut::<super::TrayReady>().rates_verified = true;
                    }
                }
                if cfg!(target_os = "macos") && accessory != hide_dock {
                    accessory = hide_dock;
                    cx.set_activation_policy(if accessory {
                        ActivationPolicy::Accessory
                    } else {
                        ActivationPolicy::Regular
                    });
                }
                match action {
                    Some(TrayAction::OpenMain) => {
                        super::show_main(cx);
                    }
                    Some(TrayAction::Dashboard) => open_dashboard(cx),
                    Some(TrayAction::ToggleProxy) => {
                        stores.send(AppCommand::SetSystemProxy(!enabled), cx)
                    }
                    Some(TrayAction::ToggleTun) if can_toggle_tun => {
                        stores.send(AppCommand::SetTun(!tun), cx)
                    }
                    Some(TrayAction::CopyShellProxy) if can_copy_shell => {
                        let address = format!("http://127.0.0.1:{mixed_port}");
                        cx.write_to_clipboard(ClipboardItem::new_string(format!(
                            "export http_proxy={address} https_proxy={address}\n"
                        )));
                    }
                    Some(TrayAction::SelectMode(mode)) => {
                        stores.send(AppCommand::SetMode(mode), cx)
                    }
                    Some(TrayAction::SelectNode { group, node }) => {
                        stores.send(AppCommand::SelectProxy { group, node }, cx)
                    }
                    Some(TrayAction::RefreshProfile) => {
                        if let Some(profile) = refreshable {
                            stores.send(
                                AppCommand::RefreshProfile {
                                    id: profile.id.clone(),
                                },
                                cx,
                            );
                        }
                    }
                    Some(TrayAction::ActivateProfile(id)) => {
                        stores.send(AppCommand::ActivateProfile { id }, cx)
                    }
                    Some(TrayAction::Quit) => super::request_quit(cx),
                    Some(TrayAction::ToggleTun | TrayAction::CopyShellProxy) | None => {}
                }
            });
        }
    })
    .detach();
}

fn rate(bytes_per_second: u64) -> String {
    if bytes_per_second >= 1_048_576 {
        format!("{:.1} MiB/s", bytes_per_second as f64 / 1_048_576.)
    } else if bytes_per_second >= 1_024 {
        format!("{:.0} KiB/s", bytes_per_second as f64 / 1_024.)
    } else {
        format!("{bytes_per_second} B/s")
    }
}
