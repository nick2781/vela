use gpui_kit::*;
use std::time::Duration;
use vela_domain::AppCommand;
use vela_platform::tray::{PlatformTray, TrayAction, TrayLabels};
use vela_ui::{
    i18n::{Locale, Text, t},
    open_dashboard, open_process_dashboard,
    stores::AppStores,
};

fn labels(locale: Locale) -> TrayLabels<'static> {
    TrayLabels {
        open: t(locale, Text::OpenMain),
        settings: t(locale, Text::SettingsMenu),
        dashboard: t(locale, Text::Dashboard),
        proxy: t(locale, Text::SystemProxy),
        tun: t(locale, Text::Tun),
        capture: t(locale, Text::CaptureProxy),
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
        let mut notified_update_version: Option<String> = None;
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
                let enabled = state.snapshot.system_proxy;
                let tun = state.snapshot.tun;
                let can_toggle_tun = state.snapshot.can_toggle_tun();
                let capture_snap = stores.capture.read(cx).0.clone();
                let capture_enabled = capture_snap.config.enabled;
                let mixed_port = state.snapshot.mixed_port;
                let can_copy_shell = cfg!(target_os = "macos")
                    && state.snapshot.connected
                    && !state.snapshot.mock
                    && state.snapshot.managed_core
                    && mixed_port > 0;
                if ticks.is_multiple_of(7) {
                    let telemetry = &stores.telemetry.read(cx).0;
                    let upload = rate(telemetry.traffic.upload);
                    let download = rate(telemetry.traffic.download);
                    let rates = state
                        .snapshot
                        .desktop
                        .menu_bar_rates
                        .then_some((upload.as_str(), download.as_str()));
                    let update_state = stores.update.read(cx).0.clone();
                    let is_zh = matches!(state.locale, Locale::ZhCn);
                    let (update_menu, update_tooltip, badge_dot, notify_ready) =
                        match update_state.as_ref() {
                            vela_runtime::AppUpdateState::Available { release }
                                if !state.snapshot.desktop.is_version_skipped(&release.version) =>
                            {
                                let menu_label = if is_zh {
                                    format!("↑ 发现新版本 v{}", release.version)
                                } else {
                                    format!("↑ Update Available: v{}", release.version)
                                };
                                let tip = if is_zh {
                                    format!(" · 发现新版本 v{}", release.version)
                                } else {
                                    format!(" · v{} Available", release.version)
                                };
                                (Some((menu_label, true)), tip, true, None)
                            }
                            vela_runtime::AppUpdateState::ReadyToInstall { release }
                                if !state.snapshot.desktop.is_version_skipped(&release.version) =>
                            {
                                let menu_label = if is_zh {
                                    format!("↑ 发现新版本 v{}（重启并更新）", release.version)
                                } else {
                                    format!("↑ Update Ready: v{} (Restart & Update)", release.version)
                                };
                                let tip = if is_zh {
                                    format!(" · 新版本 v{} 就绪", release.version)
                                } else {
                                    format!(" · v{} Ready", release.version)
                                };
                                (
                                    Some((menu_label, true)),
                                    tip,
                                    true,
                                    Some(release.version.clone()),
                                )
                            }
                            vela_runtime::AppUpdateState::Downloading {
                                release,
                                downloaded,
                                total,
                            } if !state.snapshot.desktop.is_version_skipped(&release.version) => {
                                let pct = total
                                    .filter(|&t| t > 0)
                                    .map(|t| ((*downloaded as f64 / t as f64) * 100.0).round() as u8);
                                let menu_label = match (is_zh, pct) {
                                    (true, Some(p)) => {
                                        format!("正在后台下载更新 v{} ({p}%)…", release.version)
                                    }
                                    (true, None) => {
                                        format!("正在后台下载更新 v{}…", release.version)
                                    }
                                    (false, Some(p)) => {
                                        format!("Downloading v{} ({p}%)…", release.version)
                                    }
                                    (false, None) => {
                                        format!("Downloading v{}…", release.version)
                                    }
                                };
                                (Some((menu_label, true)), String::new(), false, None)
                            }
                            vela_runtime::AppUpdateState::Verifying { release }
                                if !state.snapshot.desktop.is_version_skipped(&release.version) =>
                            {
                                let menu_label = if is_zh {
                                    format!("正在校验更新 v{}…", release.version)
                                } else {
                                    format!("Verifying v{}…", release.version)
                                };
                                (Some((menu_label, true)), String::new(), false, None)
                            }
                            _ => (None, String::new(), false, None),
                        };
                    if let Some(version) = notify_ready
                        && !smoke_test
                        && !state.snapshot.mock
                        && notified_update_version.as_deref() != Some(version.as_str())
                    {
                        notified_update_version = Some(version.clone());
                        let (subtitle, body) = if is_zh {
                            (
                                format!("Vela v{version} 已准备就绪"),
                                "新版本已后台下载并校验完成，打开 Vela 或点击状态栏即可重启更新。",
                            )
                        } else {
                            (
                                format!("Vela v{version} is ready"),
                                "Downloaded and verified in the background. Open Vela or the menu bar to restart and update.",
                            )
                        };
                        vela_platform::send_system_notification("Vela", &subtitle, body);
                    }
                    let menu_text = update_menu.as_ref().map(|(label, _)| label.as_str());
                    let menu_clickable = update_menu.as_ref().is_some_and(|(_, enabled)| *enabled);
                    if let Err(error) = tray.update_app_release(menu_text, menu_clickable, badge_dot)
                    {
                        tracing::warn!(%error, "native tray update item failed");
                    }
                    tray.update_routing(
                        labels(state.locale),
                        state.snapshot.mode,
                        state.snapshot.connected,
                        refreshable.is_some() && !state.snapshot.busy,
                    );
                    tray.update(
                        labels(state.locale),
                        state.snapshot.system_proxy,
                        &format!("Vela · ↑ {upload}  ↓ {download}{update_tooltip}"),
                        state.snapshot.mode,
                        rates,
                    );
                    tray.update_controls(
                        labels(state.locale),
                        tun,
                        can_toggle_tun,
                        capture_enabled,
                        can_copy_shell,
                    );
                    if let Err(error) = tray.update_profiles(
                        t(state.locale, Text::Profile),
                        &profiles,
                        state.snapshot.connected && !state.snapshot.busy && !state.snapshot.mock,
                    ) {
                        tracing::warn!(%error, "native tray profile menu failed");
                    }
                    if let Err(error) = tray.update_processes(
                        t(state.locale, Text::ActiveProcesses),
                        t(state.locale, Text::Unknown),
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
                    if smoke_test && tray.shows_status(rates, state.snapshot.mode) {
                        cx.global_mut::<super::TrayReady>().rates_verified = true;
                    }
                }
                #[cfg(target_os = "macos")]
                super::update_dock_visibility(cx);
                match action {
                    Some(TrayAction::OpenMain) => {
                        super::show_main(cx);
                    }
                    Some(TrayAction::OpenUpdate) => {
                        super::show_main_menu(super::MainMenuAction::UpdateDialog, cx);
                    }
                    Some(TrayAction::Settings) => {
                        super::show_main_menu(super::MainMenuAction::Settings, cx)
                    }
                    Some(TrayAction::Dashboard) => open_dashboard(cx),
                    Some(TrayAction::ShowProcess(process)) => open_process_dashboard(process, cx),
                    Some(TrayAction::ToggleProxy) => {
                        stores.send(AppCommand::SetSystemProxy(!enabled), cx)
                    }
                    Some(TrayAction::ToggleTun) if can_toggle_tun => {
                        stores.send(AppCommand::SetTun(!tun), cx)
                    }
                    Some(TrayAction::ToggleCapture) => {
                        let mut next = capture_snap.config.clone();
                        next.enabled = !capture_enabled;
                        stores.update_capture_config(next, cx);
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
    if bytes_per_second < 100 {
        return "0 KB/s".into();
    }
    let units = ["KB/s", "MB/s", "GB/s", "TB/s", "PB/s", "EB/s"];
    let scaled = units.iter().enumerate().rev().find_map(|(index, unit)| {
        let size = 1_u64 << ((index + 1) * 10);
        (bytes_per_second >= size).then_some((bytes_per_second as f64 / size as f64, unit))
    });
    match scaled {
        Some((rate, unit)) if rate < 100. => format!("{rate:.1} {unit}"),
        Some((rate, unit)) => format!("{rate:.0} {unit}"),
        None => format!("{:.1} KB/s", bytes_per_second as f64 / 1024.),
    }
}

#[cfg(test)]
mod tests {
    use super::rate;

    #[test]
    fn large_rates_keep_a_short_unit_label() {
        assert_eq!(rate(0), "0 KB/s");
        assert_eq!(rate(512), "0.5 KB/s");
        assert_eq!(rate(1 << 30), "1.0 GB/s");
        assert_eq!(rate(u64::MAX), "16.0 EB/s");
    }
}
