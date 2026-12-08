use super::{Locale, Text, column, muted, t};
use crate::stores::AppStores;
use gpui_kit::{
    component::{Sizable, WindowExt, button::Button},
    prelude::FluentBuilder as _,
    *,
};
use vela_runtime::{AppUpdate, RELEASES_URL};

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
}

impl Render for ReleaseStatus {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.locale;
        let (status, version) = match &self.result {
            None => (Text::CheckingForUpdates, None),
            Some(AppUpdate::UpToDate) => (Text::UpToDate, None),
            Some(AppUpdate::Available(version)) => (Text::UpdateAvailable, Some(version.clone())),
            Some(AppUpdate::BrowserCheck) => (Text::CheckInBrowser, None),
            Some(AppUpdate::OfflineDemo) => (Text::UpdateOfflineDemo, None),
        };
        let release_url = match &self.result {
            Some(AppUpdate::Available(version)) => Some(format!("{RELEASES_URL}/tag/v{version}")),
            Some(AppUpdate::BrowserCheck) => Some(RELEASES_URL.to_owned()),
            _ => None,
        };
        column()
            .child(muted(version_label(locale), cx))
            .child(t(locale, status))
            .children(version)
            .when_some(release_url, |panel, url| {
                panel.child(
                    Button::new("open-app-releases")
                        .small()
                        .label(t(locale, Text::OpenReleases))
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
            })
    }
}
