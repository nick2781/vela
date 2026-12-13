use super::{Locale, Text, bytes, column, dashboard_open, data_text, muted, row, t};
use crate::{stores::AppStores, tokens::text};
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, WindowExt,
        button::{Button, ButtonVariants},
    },
    prelude::FluentBuilder as _,
    *,
};
use std::sync::{Arc, LazyLock};
use vela_runtime::{AppUpdateState, ReleaseInfo};

actions!(vela, [RestartForAppUpdate]);

fn app_icon(dark: bool) -> Arc<Image> {
    static LIGHT_ICON: LazyLock<Arc<Image>> = LazyLock::new(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../../../../assets/macos/vela-app.png").to_vec(),
        ))
    });
    static DARK_ICON: LazyLock<Arc<Image>> = LazyLock::new(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../../../../assets/macos/vela-app-dark.png").to_vec(),
        ))
    });
    if dark {
        DARK_ICON.clone()
    } else {
        LIGHT_ICON.clone()
    }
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
                .child(
                    img(app_icon(cx.theme().mode.is_dark()))
                        .size(px(68.))
                        .rounded(px(15.))
                        .shadow_md(),
                )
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

pub fn open_shortcuts(window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let locale = cx.global::<AppStores>().locale(cx);
    let sections: [(&str, Vec<(&str, &str)>); 3] = [
        (
            if locale == Locale::ZhCn {
                "导航与面板"
            } else {
                "Navigation"
            },
            vec![
                ("⌘K", t(locale, Text::CommandPalette)),
                (
                    "⌘1 – ⌘9",
                    if locale == Locale::ZhCn {
                        "快速切换侧边栏页面"
                    } else {
                        "Switch sidebar pages"
                    },
                ),
                ("⌘,", t(locale, Text::Settings)),
                ("⌘/", t(locale, Text::KeyboardShortcuts)),
                (
                    "⌘S",
                    if locale == Locale::ZhCn {
                        "保存当前配置编辑"
                    } else {
                        "Save profile document"
                    },
                ),
            ],
        ),
        (
            if locale == Locale::ZhCn {
                "窗口与托盘"
            } else {
                "Windows & Menu Bar"
            },
            vec![
                ("⌘O", t(locale, Text::OpenMain)),
                ("⇧⌘D", t(locale, Text::Dashboard)),
                (
                    "⌘W",
                    if locale == Locale::ZhCn {
                        "关闭窗口（继续常驻菜单栏）"
                    } else {
                        "Close window (stay in menu bar)"
                    },
                ),
                ("⌘Q", t(locale, Text::Quit)),
            ],
        ),
        (
            if locale == Locale::ZhCn {
                "快捷开关"
            } else {
                "Quick Toggles"
            },
            vec![
                ("⇧⌘P", t(locale, Text::SystemProxy)),
                ("⇧⌘T", t(locale, Text::Tun)),
                ("⇧⌘C", t(locale, Text::CaptureProxy)),
            ],
        ),
    ];

    window.open_dialog(cx, move |dialog, _, cx| {
        let theme = cx.theme();
        let mut body = column().w_full().gap_4().py_2();
        for (title, items) in &sections {
            let mut list = column()
                .w_full()
                .gap_0()
                .rounded(px(8.))
                .border_1()
                .border_color(theme.border)
                .overflow_hidden();
            let last = items.len().saturating_sub(1);
            for (idx, (keys, label)) in items.iter().enumerate() {
                list = list.child(
                    row()
                        .w_full()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .when(idx < last, |r| {
                            r.border_b_1().border_color(theme.border.opacity(0.5))
                        })
                        .child(div().text_size(px(13.5)).child((*label).to_owned()))
                        .child(
                            data_text((*keys).to_owned(), cx)
                                .px_2()
                                .py(px(2.))
                                .rounded(px(5.))
                                .bg(theme.muted)
                                .text_size(text::BADGE)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.foreground),
                        ),
                );
            }
            body = body.child(
                column()
                    .w_full()
                    .gap_1p5()
                    .child(
                        div()
                            .text_size(text::CAPTION)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.muted_foreground)
                            .child(title.to_uppercase()),
                    )
                    .child(list),
            );
        }
        dialog
            .w(px(460.))
            .title(t(locale, Text::KeyboardShortcuts))
            .child(body)
    });
}

pub fn open_update_check(window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let stores = cx.global::<AppStores>().clone();
    let locale = stores.locale(cx);
    let runtime = stores.runtime.clone();
    let content = cx.new(|cx| {
        let subscriptions = vec![
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
            cx.observe(&stores.update, |_, _, cx| cx.notify()),
        ];
        ReleaseStatus {
            stores,
            _subscriptions: subscriptions,
        }
    });
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .w(px(540.))
            .title(t(locale, Text::CheckForUpdates))
            .child(content.clone())
    });
    runtime.trigger_update_check();
}

struct ReleaseStatus {
    stores: AppStores,
    _subscriptions: Vec<Subscription>,
}

impl Render for ReleaseStatus {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let theme = cx.theme();
        let state = self.stores.update.read(cx).0.clone();
        let release = state.release().cloned();
        let supported = cfg!(target_os = "macos");

        let status = match state.as_ref() {
            AppUpdateState::Idle | AppUpdateState::Checking => Text::CheckingForUpdates,
            AppUpdateState::UpToDate => Text::UpToDate,
            AppUpdateState::Downloading { .. } => Text::DownloadingUpdate,
            AppUpdateState::Verifying { .. } => Text::VerifyingUpdate,
            AppUpdateState::ReadyToInstall { .. } => Text::UpdateReady,
            AppUpdateState::Installing { .. } => Text::InstallingUpdate,
            AppUpdateState::Error { .. } => Text::UpdateAvailable,
            AppUpdateState::Unavailable => Text::UpdateCheckUnavailable,
            AppUpdateState::OfflineDemo => Text::UpdateOfflineDemo,
        };

        let header = row()
            .w_full()
            .gap_3()
            .items_center()
            .child(
                img(app_icon(cx.theme().mode.is_dark()))
                    .size(px(46.))
                    .rounded(px(11.))
                    .shadow_sm(),
            )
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
                                .text_color(if state.is_ready() {
                                    theme.success
                                } else {
                                    theme.muted_foreground
                                }),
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

        let progress_panel = match state.as_ref() {
            AppUpdateState::Downloading {
                downloaded, total, ..
            } => Some(render_progress(
                t(locale, Text::DownloadingUpdate),
                *downloaded,
                *total,
                None,
                cx,
            )),
            AppUpdateState::Verifying { .. } => Some(render_progress(
                t(locale, Text::VerifyingUpdate),
                0,
                None,
                Some(0.88),
                cx,
            )),
            AppUpdateState::Installing { .. } => Some(render_progress(
                t(locale, Text::InstallingUpdate),
                0,
                None,
                Some(0.96),
                cx,
            )),
            _ => None,
        };

        let notes_panel = release
            .as_ref()
            .filter(|info| {
                !info.notes.trim().is_empty()
                    || info
                        .changelog
                        .iter()
                        .any(|entry| !entry.notes.trim().is_empty())
            })
            .map(|info| render_release_notes(locale, info, cx));

        let error = match state.as_ref() {
            AppUpdateState::Error { message, .. } => Some(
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
                    .child(message.clone()),
            ),
            _ => None,
        };

        let platform_note = if release.is_some() && !supported {
            Some(muted(t(locale, Text::UpdateInstallUnavailable), cx))
        } else {
            None
        };

        let runtime = self.stores.runtime.clone();
        let action_row = match state.as_ref() {
            AppUpdateState::ReadyToInstall { release } => {
                let version = release.version.clone();
                Some(
                    row().w_full().justify_end().pt_1().child(
                        Button::new("install-app-update")
                            .primary()
                            .label(t(locale, Text::InstallUpdate))
                            .disabled(!supported)
                            .on_click(move |_, _, cx| {
                                let version = version.clone();
                                let runtime = runtime.clone();
                                let keep_dashboard = dashboard_open(cx);
                                cx.spawn(async move |cx| {
                                    if runtime
                                        .install_app_update(version, keep_dashboard)
                                        .await
                                        .is_ok()
                                    {
                                        cx.update(|cx| cx.dispatch_action(&RestartForAppUpdate));
                                    }
                                })
                                .detach();
                            }),
                    ),
                )
            }
            AppUpdateState::Installing { .. } => Some(
                row().w_full().justify_end().pt_1().child(
                    Button::new("installing-app-update")
                        .primary()
                        .label(t(locale, Text::InstallUpdate))
                        .disabled(true),
                ),
            ),
            AppUpdateState::Error { .. } | AppUpdateState::Unavailable => Some(
                row().w_full().justify_end().pt_1().child(
                    Button::new("retry-app-update")
                        .label(t(locale, Text::Retry))
                        .on_click(move |_, _, _| runtime.trigger_update_check()),
                ),
            ),
            AppUpdateState::UpToDate => Some(
                row().w_full().justify_end().pt_1().child(
                    Button::new("recheck-app-update")
                        .label(t(locale, Text::CheckAgain))
                        .on_click(move |_, _, _| runtime.trigger_update_check()),
                ),
            ),
            _ => None,
        };

        column()
            .w_full()
            .gap_3p5()
            .pt_1()
            .child(header)
            .children(progress_panel)
            .children(notes_panel)
            .children(error)
            .children(platform_note)
            .children(action_row)
    }
}

fn render_progress(
    label: &str,
    downloaded: u64,
    total: Option<u64>,
    fixed_fraction: Option<f32>,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let fraction = if let Some(fixed) = fixed_fraction {
        fixed.clamp(0.0, 1.0)
    } else if let Some(total) = total.filter(|&total| total > 0) {
        (downloaded as f64 / total as f64).clamp(0.0, 1.0) as f32
    } else if downloaded > 0 {
        0.35
    } else {
        0.12
    };
    let stats = if fixed_fraction.is_some() {
        String::new()
    } else if let Some(total) = total.filter(|&total| total > 0) {
        let percent = ((downloaded as f64 / total as f64) * 100.0).round() as u8;
        format!("{} / {} · {percent}%", bytes(downloaded), bytes(total))
    } else if downloaded > 0 {
        bytes(downloaded)
    } else {
        String::new()
    };

    column()
        .w_full()
        .gap_1p5()
        .px_3p5()
        .py_2p5()
        .rounded(px(9.))
        .border_1()
        .border_color(theme.border)
        .bg(theme.group_box)
        .child(
            row()
                .w_full()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child(label.to_owned()),
                )
                .children((!stats.is_empty()).then(|| {
                    data_text(stats, cx)
                        .text_size(px(12.5))
                        .text_color(theme.muted_foreground)
                })),
        )
        .child(
            div()
                .w_full()
                .h(px(7.))
                .rounded(px(4.))
                .bg(theme.muted)
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(relative(fraction))
                        .rounded(px(4.))
                        .bg(theme.primary),
                ),
        )
}

fn render_notes_markdown(notes: &str, cx: &App) -> Div {
    let theme = cx.theme();
    let mut blocks = column().w_full().gap_1p5();
    for line in notes.lines() {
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
    blocks
}

fn render_release_notes(locale: Locale, release: &ReleaseInfo, cx: &App) -> Div {
    let theme = cx.theme();
    let mut sections = column().w_full().gap_3();
    let entries: Vec<(&str, Option<&str>, &str)> = if !release.changelog.is_empty() {
        release
            .changelog
            .iter()
            .filter(|entry| !entry.notes.trim().is_empty())
            .map(|entry| {
                (
                    entry.version.as_str(),
                    entry.published_at.as_deref(),
                    entry.notes.as_str(),
                )
            })
            .collect()
    } else {
        vec![(
            release.version.as_str(),
            release.published_at.as_deref(),
            release.notes.as_str(),
        )]
    };

    for (index, (version, published_at, notes)) in entries.into_iter().enumerate() {
        let is_latest = index == 0;
        let mut header = row().w_full().items_center().gap_2().child(
            data_text(format!("v{version}"), cx)
                .px_2()
                .py(px(1.5))
                .rounded(px(5.))
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .bg(if is_latest {
                    theme
                        .primary
                        .opacity(if theme.mode.is_dark() { 0.22 } else { 0.12 })
                } else {
                    theme.muted
                })
                .text_color(if is_latest {
                    theme.primary
                } else {
                    theme.foreground
                }),
        );
        if let Some(date) = published_at {
            header = header.child(
                data_text(date.to_owned(), cx)
                    .text_size(px(12.5))
                    .text_color(theme.muted_foreground),
            );
        }
        let mut section = column()
            .w_full()
            .gap_1p5()
            .child(header)
            .child(render_notes_markdown(notes, cx));
        if index > 0 {
            section = section.pt_3().border_t_1().border_color(theme.border);
        }
        sections = sections.child(section);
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
                .child(sections),
        )
}

fn strip_inline_markdown(text: &str) -> String {
    text.replace("**", "").replace('`', "")
}
