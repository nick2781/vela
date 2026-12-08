use super::{Locale, Text, column, data_text, muted, row, t};
use crate::stores::AppStores;
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, WindowExt,
        button::{Button, ButtonVariants},
    },
    *,
};
use std::sync::{Arc, LazyLock};
use vela_runtime::{AppUpdate, ReleaseInfo, RuntimeHandle};

actions!(vela, [RestartForAppUpdate]);

fn app_icon() -> Arc<Image> {
    static ICON: LazyLock<Arc<Image>> = LazyLock::new(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../../../../assets/macos/vela-app.png").to_vec(),
        ))
    });
    ICON.clone()
}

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
        dialog.w(px(380.)).title(t(locale, Text::AboutVela)).child(
            column()
                .w_full()
                .items_center()
                .gap_3()
                .py_3()
                .child(img(app_icon()).size(px(68.)).rounded(px(15.)).shadow_md())
                .child(
                    column()
                        .items_center()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(20.))
                                .font_weight(FontWeight::BOLD)
                                .child("Vela"),
                        )
                        .child(
                            data_text(version_label(locale), cx)
                                .text_sm()
                                .text_color(cx.theme().muted_foreground),
                        )
                        .child(
                            muted(t(locale, Text::AboutTagline), cx)
                                .text_center()
                                .pt_1(),
                        ),
                ),
        )
    });
}

pub fn open_update_check(window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let stores = cx.global::<AppStores>().clone();
    let runtime = stores.runtime.clone();
    let locale = stores.locale(cx);
    let content = cx.new(|cx| {
        let subscription = cx.observe(&stores.settings, |_, _, cx| cx.notify());
        ReleaseStatus {
            stores,
            result: None,
            installing: false,
            error: None,
            runtime: runtime.clone(),
            _subscription: subscription,
        }
    });
    let pending = content.downgrade();
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .w(px(540.))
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
    stores: AppStores,
    result: Option<AppUpdate>,
    installing: bool,
    error: Option<String>,
    runtime: RuntimeHandle,
    _subscription: Subscription,
}

impl Render for ReleaseStatus {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let theme = cx.theme();
        let (status, release) = match &self.result {
            None => (Text::CheckingForUpdates, None),
            Some(AppUpdate::UpToDate) => (Text::UpToDate, None),
            Some(AppUpdate::Available(info)) => (Text::UpdateAvailable, Some(info.clone())),
            Some(AppUpdate::Unavailable) => (Text::UpdateCheckUnavailable, None),
            Some(AppUpdate::OfflineDemo) => (Text::UpdateOfflineDemo, None),
        };
        let status = if self.installing {
            Text::InstallingUpdate
        } else {
            status
        };
        let supported = cfg!(target_os = "macos");
        let version_for_install = release.as_ref().map(|info| info.version.clone());
        let install_button = version_for_install.map(|version| {
            Button::new("install-app-update")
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

        let header = row()
            .w_full()
            .gap_3()
            .items_center()
            .child(img(app_icon()).size(px(46.)).rounded(px(11.)).shadow_sm())
            .child(
                column()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(
                        row()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(release.as_ref().map_or_else(
                                        || t(locale, status).to_owned(),
                                        |info| format!("Vela {}", info.version),
                                    )),
                            )
                            .children(release.as_ref().map(|info| {
                                data_text(
                                    format!("{} → {}", env!("CARGO_PKG_VERSION"), info.version),
                                    cx,
                                )
                                .text_size(px(12.5))
                                .px_2()
                                .py_0p5()
                                .rounded(px(6.))
                                .bg(theme.accent)
                                .text_color(theme.accent_foreground)
                            })),
                    )
                    .child(
                        row()
                            .gap_2()
                            .flex_wrap()
                            .child(
                                data_text(
                                    if release.is_some() {
                                        t(locale, status).to_owned()
                                    } else {
                                        version_label(locale)
                                    },
                                    cx,
                                )
                                .text_size(px(13.5))
                                .text_color(theme.muted_foreground),
                            )
                            .children(release.as_ref().and_then(|info| {
                                info.published_at.as_ref().map(|date| {
                                    data_text(format!("· {date}"), cx)
                                        .text_size(px(13.))
                                        .text_color(theme.muted_foreground)
                                })
                            })),
                    ),
            );

        let notes_panel = release
            .as_ref()
            .filter(|info| !info.notes.trim().is_empty())
            .map(|info| render_release_notes(locale, info, cx));

        let error = self.error.as_ref().map(|error| {
            div()
                .w_full()
                .px_3()
                .py_2()
                .rounded(px(8.))
                .border_1()
                .border_color(theme.danger.opacity(0.45))
                .bg(theme.danger.opacity(0.1))
                .text_size(px(13.5))
                .text_color(theme.danger)
                .child(error.clone())
        });

        let platform_note = if release.is_some() && !supported {
            Some(muted(t(locale, Text::UpdateInstallUnavailable), cx))
        } else {
            None
        };

        column()
            .w_full()
            .gap_3p5()
            .pt_1()
            .child(header)
            .children(notes_panel)
            .children(error)
            .children(platform_note)
            .children(install_button.map(|btn| row().w_full().justify_end().pt_1().child(btn)))
    }
}

fn render_release_notes(locale: Locale, release: &ReleaseInfo, cx: &App) -> Div {
    let theme = cx.theme();
    let mut blocks = column().w_full().gap_2();
    for line in release.notes.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(heading) = trimmed.strip_prefix('#') {
            let title = strip_inline_markdown(heading.trim_start_matches('#').trim());
            if !title.is_empty() {
                blocks = blocks.child(
                    div()
                        .pt_1()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(title),
                );
            }
            continue;
        }
        if let Some(item) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("• "))
        {
            let text = strip_inline_markdown(item.trim());
            if !text.is_empty() {
                blocks = blocks.child(
                    row()
                        .w_full()
                        .items_start()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(14.))
                                .text_color(theme.primary)
                                .child("•"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(14.))
                                .line_height(px(21.))
                                .text_color(theme.foreground.opacity(0.92))
                                .child(text),
                        ),
                );
            }
            continue;
        }
        let paragraph = strip_inline_markdown(trimmed);
        if !paragraph.is_empty() {
            blocks = blocks.child(
                div()
                    .w_full()
                    .text_size(px(14.))
                    .line_height(px(21.))
                    .text_color(theme.muted_foreground)
                    .child(paragraph),
            );
        }
    }

    column()
        .w_full()
        .gap_2()
        .child(
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(t(locale, Text::ReleaseNotes)),
        )
        .child(
            div()
                .id("update-release-notes")
                .w_full()
                .max_h(px(340.))
                .overflow_y_scroll()
                .px_3p5()
                .py_3()
                .rounded(px(10.))
                .border_1()
                .border_color(theme.border)
                .bg(theme.group_box)
                .child(blocks),
        )
}

fn strip_inline_markdown(text: &str) -> String {
    text.replace("**", "").replace('`', "")
}
