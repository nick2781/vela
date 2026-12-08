use super::{Locale, Text, column, muted, t};
use crate::stores::AppStores;
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, Sizable, WindowExt,
        button::{Button, ButtonVariants},
    },
    *,
};
use vela_runtime::{AppUpdate, RuntimeHandle};

actions!(vela, [RestartForAppUpdate]);

pub(super) fn version_label(locale: Locale) -> String {
    format!(
        "{} {}",
        t(locale, Text::AppVersion),
        env!("CARGO_PKG_VERSION")
    )
}

pub fn open_about(window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let locale = cx.global::<AppStores>().locale(cx);
    window.open_dialog(cx, move |dialog, _, cx| {
        dialog
            .w(px(360.))
            .title(t(locale, Text::AboutVela))
            .child(muted(version_label(locale), cx))
    });
}

pub fn open_update_check(window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let stores = cx.global::<AppStores>();
    let runtime = stores.runtime.clone();
    let locale = stores.locale(cx);
    let content = cx.new(|_| ReleaseStatus {
        locale,
        result: None,
        installing: false,
        error: None,
        runtime: runtime.clone(),
    });
    let pending = content.downgrade();
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .w(px(440.))
            .title(t(locale, Text::CheckForUpdates))
            .child(content.clone())
    });
    cx.spawn(async move |cx| {
        let result = runtime.check_app_update().await;
        let _ = pending.update(cx, |view, cx| {
            view.result = Some(result);
            cx.notify();
        });
    })
    .detach();
}

struct ReleaseStatus {
    locale: Locale,
    result: Option<AppUpdate>,
    installing: bool,
    error: Option<String>,
    runtime: RuntimeHandle,
}

impl Render for ReleaseStatus {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.locale;
        let (status, version) = match &self.result {
            None => (Text::CheckingForUpdates, None),
            Some(AppUpdate::UpToDate) => (Text::UpToDate, None),
            Some(AppUpdate::Available(version)) => (Text::UpdateAvailable, Some(version.clone())),
            Some(AppUpdate::Unavailable) => (Text::UpdateCheckUnavailable, None),
            Some(AppUpdate::OfflineDemo) => (Text::UpdateOfflineDemo, None),
        };
        let status = if self.installing {
            Text::InstallingUpdate
        } else {
            status
        };
        let supported = cfg!(target_os = "macos");
        let visible_version = version.clone();
        let install_button = version.map(|version| {
            Button::new("install-app-update")
                .small()
                .primary()
                .label(t(locale, Text::InstallUpdate))
                .disabled(self.installing || !supported)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.installing = true;
                    view.error = None;
                    let version = version.clone();
                    let runtime = view.runtime.clone();
                    cx.spawn(async move |entity, cx| {
                        match runtime.install_app_update(version).await {
                            Ok(()) => cx.update(|cx| cx.dispatch_action(&RestartForAppUpdate)),
                            Err(error) => {
                                let _ = entity.update(cx, |view, cx| {
                                    view.installing = false;
                                    view.error = Some(error.to_string());
                                    cx.notify();
                                });
                            }
                        }
                    })
                    .detach();
                    cx.notify();
                }))
        });
        let error = self.error.as_ref().map(|error| {
            div()
                .text_sm()
                .text_color(cx.theme().danger)
                .child(error.clone())
        });
        let platform_note = if visible_version.is_some() && !supported {
            Some(muted(t(locale, Text::UpdateInstallUnavailable), cx))
        } else {
            None
        };
        column()
            .child(muted(version_label(locale), cx))
            .child(t(locale, status))
            .children(visible_version)
            .children(error)
            .children(platform_note)
            .children(install_button)
    }
}
