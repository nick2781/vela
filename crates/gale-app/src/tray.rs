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
        quit: t(locale, Text::Quit),
    }
}

pub fn install(main: AnyWindowHandle, cx: &mut App) {
    let stores = cx.global::<AppStores>();
    let tray = match PlatformTray::new(labels(stores.locale(cx))) {
        Ok(tray) => tray,
        Err(error) => {
            tracing::warn!(%error, "tray initialization failed");
            return;
        }
    };
    tracing::info!("native tray initialized");
    cx.spawn(async move |cx| {
        let mut ticks = 0_u64;
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            ticks += 1;
            cx.update(|cx| {
                let stores = cx.global::<AppStores>().clone();
                let state = stores.settings.read(cx);
                if ticks.is_multiple_of(7) {
                    let telemetry = &stores.telemetry.read(cx).0;
                    tray.update(
                        labels(state.locale),
                        state.snapshot.system_proxy,
                        &format!(
                            "Gale · ↑ {} B/s  ↓ {} B/s",
                            telemetry.traffic.upload, telemetry.traffic.download
                        ),
                    );
                }
                let enabled = state.snapshot.system_proxy;
                match tray.poll() {
                    Some(TrayAction::OpenMain) => {
                        let _ = main.update(cx, |_, window, _| window.activate_window());
                    }
                    Some(TrayAction::Dashboard) => open_dashboard(cx),
                    Some(TrayAction::ToggleProxy) => {
                        stores.send(AppCommand::SetSystemProxy(!enabled), cx)
                    }
                    Some(TrayAction::Quit) => super::request_quit(cx),
                    None => {}
                }
            });
        }
    })
    .detach();
}
