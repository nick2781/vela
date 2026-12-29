use super::{Locale, Text, bytes, card, column, dashboard_open, data_text, muted, row, t};
use crate::{
    stores::AppStores,
    tokens::{radius, text},
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        tooltip::Tooltip,
    },
    prelude::FluentBuilder as _,
    *,
};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::sync::{Arc, LazyLock};
use vela_runtime::{AppUpdateState, ReleaseInfo, RuntimeHandle};

actions!(vela, [RestartForAppUpdate]);

fn app_icon(dark: bool) -> Arc<Image> {
    static LIGHT_ICON: LazyLock<Arc<Image>> = LazyLock::new(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../../../../assets/macos/vela-app-256.png").to_vec(),
        ))
    });
    static DARK_ICON: LazyLock<Arc<Image>> = LazyLock::new(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("../../../../assets/macos/vela-app-dark-256.png").to_vec(),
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
                                .text_size(crate::tokens::text::PAGE_TITLE)
                                .font_weight(FontWeight::BOLD)
                                .child("Vela"),
                        )
                        .child(
                            data_text(version_label(locale), cx)
                                .text_size(crate::tokens::text::BODY)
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
                        .child(
                            div()
                                .text_size(crate::tokens::text::COMPACT)
                                .child((*label).to_owned()),
                        )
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

pub fn open_update_dialog(window: &mut Window, cx: &mut App) {
    if window.has_active_dialog(cx) {
        return;
    }
    let stores = cx.global::<AppStores>().clone();
    let locale = stores.locale(cx);
    let title = {
        let state = stores.update.read(cx).0.clone();
        if state.is_ready() || state.is_available() {
            t(locale, Text::UpdateAvailableTitle)
        } else {
            t(locale, Text::CheckForUpdates)
        }
    };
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
        dialog.w(px(540.)).title(title).child(content.clone())
    });
}

pub fn open_update_check(window: &mut Window, cx: &mut App) {
    let runtime = cx.global::<AppStores>().runtime.clone();
    open_update_dialog(window, cx);
    runtime.trigger_update_check();
}

fn trigger_install_update(runtime: RuntimeHandle, version: String, cx: &mut App) {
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
}

fn bytes_compact(value: u64) -> String {
    if value >= 1 << 30 {
        format!("{:.2} GiB", value as f64 / (1_u64 << 30) as f64)
    } else if value >= 1 << 20 {
        format!("{:.1} MiB", value as f64 / (1_u64 << 20) as f64)
    } else if value >= 1024 {
        format!("{:.1} KiB", value as f64 / 1024.)
    } else {
        format!("{value} B")
    }
}

fn update_ring_fraction(state: &AppUpdateState) -> Option<f32> {
    if let Some(fraction) = state.progress_fraction() {
        return Some(fraction.clamp(0.04, 1.0));
    }
    match state {
        AppUpdateState::Checking => Some(0.28),
        AppUpdateState::Downloading { downloaded, .. } => {
            Some(if *downloaded > 0 { 0.35 } else { 0.22 })
        }
        AppUpdateState::Verifying { .. } => Some(0.86),
        AppUpdateState::Installing { .. } => Some(0.95),
        _ => None,
    }
}

/// Paints a crisp circular progress ring (subtle background track + clockwise arc from 12 o'clock).
fn update_progress_ring(
    diameter: Pixels,
    stroke_width: f32,
    fraction: f32,
    track_color: Hsla,
    arc_color: Hsla,
) -> impl IntoElement {
    let clamped = fraction.clamp(0.0, 1.0);
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let side = bounds.size.width.as_f32().min(bounds.size.height.as_f32());
            let radius = (side - stroke_width) * 0.5 - 0.5;
            if radius <= 0.5 {
                return;
            }
            let cx = bounds.origin.x.as_f32() + bounds.size.width.as_f32() * 0.5;
            let cy = bounds.origin.y.as_f32() + bounds.size.height.as_f32() * 0.5;
            let stroke_options = StrokeOptions {
                line_width: stroke_width,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };

            // Background track circle.
            const TRACK_STEPS: usize = 48;
            let mut track =
                PathBuilder::stroke(px(stroke_width)).with_style(PathStyle::Stroke(stroke_options));
            for i in 0..TRACK_STEPS {
                let theta = -FRAC_PI_2 + TAU * (i as f32 / TRACK_STEPS as f32);
                let pt = point(px(cx + radius * theta.cos()), px(cy + radius * theta.sin()));
                if i == 0 {
                    track.move_to(pt);
                } else {
                    track.line_to(pt);
                }
            }
            track.close();
            if let Ok(path) = track.build() {
                window.paint_path(path, track_color);
            }

            // Clockwise foreground progress arc starting at 12 o'clock (-pi/2).
            if clamped > 0.001 {
                let sweep = TAU * clamped;
                let steps = ((clamped * 48.0).ceil() as usize).clamp(6, 48);
                let mut arc = PathBuilder::stroke(px(stroke_width))
                    .with_style(PathStyle::Stroke(stroke_options));
                for i in 0..=steps {
                    let theta = -FRAC_PI_2 + sweep * (i as f32 / steps as f32);
                    let pt = point(px(cx + radius * theta.cos()), px(cy + radius * theta.sin()));
                    if i == 0 {
                        arc.move_to(pt);
                    } else {
                        arc.line_to(pt);
                    }
                }
                if clamped >= 0.999 {
                    arc.close();
                }
                if let Ok(path) = arc.build() {
                    window.paint_path(path, arc_color);
                }
            }
        },
    )
    .size(diameter)
    .flex_none()
}

pub(super) fn update_tooltip_text(state: &AppUpdateState, locale: Locale) -> Option<String> {
    let is_zh = matches!(locale, Locale::ZhCn);
    match state {
        AppUpdateState::Checking => Some(t(locale, Text::CheckingForUpdates).to_owned()),
        AppUpdateState::Downloading {
            release,
            downloaded,
            total,
        } => {
            if let Some(total) = total.filter(|&total| total > 0) {
                let pct = ((*downloaded as f64 / total as f64) * 100.0).round() as u8;
                Some(if is_zh {
                    format!(
                        "正在下载 v{} · {pct}% ({} / {})",
                        release.version,
                        bytes_compact(*downloaded),
                        bytes_compact(total)
                    )
                } else {
                    format!(
                        "Downloading v{} · {pct}% ({} / {})",
                        release.version,
                        bytes_compact(*downloaded),
                        bytes_compact(total)
                    )
                })
            } else if *downloaded > 0 {
                Some(if is_zh {
                    format!(
                        "正在下载 v{} ({})…",
                        release.version,
                        bytes_compact(*downloaded)
                    )
                } else {
                    format!(
                        "Downloading v{} ({})…",
                        release.version,
                        bytes_compact(*downloaded)
                    )
                })
            } else {
                Some(if is_zh {
                    format!("正在下载 v{}…", release.version)
                } else {
                    format!("Downloading v{}…", release.version)
                })
            }
        }
        AppUpdateState::Verifying { release } => Some(if is_zh {
            format!("正在校验 v{}…", release.version)
        } else {
            format!("Verifying v{}…", release.version)
        }),
        AppUpdateState::Installing { release } => Some(if is_zh {
            format!("正在安装 v{} 并重启…", release.version)
        } else {
            format!("Installing v{}…", release.version)
        }),
        AppUpdateState::Available { release } => Some(if is_zh {
            format!("发现新版本 v{} — 点击查看并下载", release.version)
        } else {
            format!(
                "v{} available — click to review & download",
                release.version
            )
        }),
        AppUpdateState::ReadyToInstall { release } => Some(if is_zh {
            format!("v{} 已下载就绪 — 点击重启并更新", release.version)
        } else {
            format!("v{} ready — Restart & Update", release.version)
        }),
        _ => None,
    }
}

pub(super) fn sidebar_update_indicator(
    state: &AppUpdateState,
    locale: Locale,
    cx: &App,
) -> Option<AnyElement> {
    let theme = cx.theme();
    let dark = theme.mode.is_dark();
    let tooltip_text = update_tooltip_text(state, locale)?;

    if matches!(state, AppUpdateState::Available { .. }) {
        let tip: SharedString = tooltip_text.into();
        return Some(
            div()
                .id("sidebar-settings-update-available")
                .w(px(24.))
                .h(px(24.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .child(
                    div()
                        .size(px(20.))
                        .rounded_full()
                        .bg(theme.accent.opacity(if dark { 0.85 } else { 0.95 }))
                        .border_1()
                        .border_color(theme.progress_bar.opacity(if dark { 0.6 } else { 0.5 }))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(IconName::Download)
                                .size(px(11.))
                                .text_color(theme.accent_foreground),
                        ),
                )
                .into_any_element(),
        );
    }

    if matches!(state, AppUpdateState::ReadyToInstall { .. }) {
        let tip: SharedString = tooltip_text.into();
        return Some(
            div()
                .id("sidebar-settings-update-ready")
                .w(px(24.))
                .h(px(24.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .child(
                    div()
                        .size(px(20.))
                        .rounded_full()
                        .bg(theme.success.opacity(if dark { 0.22 } else { 0.16 }))
                        .border_1()
                        .border_color(theme.success.opacity(if dark { 0.62 } else { 0.5 }))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(IconName::RotateCw)
                                .size(px(11.5))
                                .text_color(theme.success),
                        ),
                )
                .into_any_element(),
        );
    }

    let fraction = update_ring_fraction(state)?;
    let track_color = theme
        .muted_foreground
        .opacity(if dark { 0.30 } else { 0.24 });
    let arc_color = if matches!(state, AppUpdateState::Installing { .. }) {
        theme.success
    } else {
        theme.progress_bar
    };
    let tip: SharedString = tooltip_text.into();
    Some(
        div()
            .id("sidebar-settings-update-progress")
            .w(px(24.))
            .h(px(24.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
            .child(update_progress_ring(
                px(16.),
                2.0,
                fraction,
                track_color,
                arc_color,
            ))
            .into_any_element(),
    )
}

pub(super) fn sidebar_collapsed_settings_icon(state: &AppUpdateState, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let dark = theme.mode.is_dark();
    let base = Icon::new(IconName::Settings).size(px(20.));

    if matches!(state, AppUpdateState::Available { .. }) {
        return div()
            .relative()
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .child(base)
            .child(
                div()
                    .absolute()
                    .top(px(-3.))
                    .right(px(-4.))
                    .size(px(14.))
                    .rounded_full()
                    .bg(theme.progress_bar)
                    .border_1()
                    .border_color(theme.sidebar)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(IconName::Download)
                            .size(px(8.5))
                            .text_color(theme.primary_foreground),
                    ),
            )
            .into_any_element();
    }

    if matches!(state, AppUpdateState::ReadyToInstall { .. }) {
        return div()
            .relative()
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .child(base)
            .child(
                div()
                    .absolute()
                    .top(px(-3.))
                    .right(px(-4.))
                    .size(px(14.))
                    .rounded_full()
                    .bg(theme.success)
                    .border_1()
                    .border_color(theme.sidebar)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(IconName::RotateCw)
                            .size(px(8.5))
                            .text_color(theme.success_foreground),
                    ),
            )
            .into_any_element();
    }

    if let Some(fraction) = update_ring_fraction(state) {
        let track_color = theme
            .muted_foreground
            .opacity(if dark { 0.32 } else { 0.24 });
        let arc_color = if matches!(state, AppUpdateState::Installing { .. }) {
            theme.success
        } else {
            theme.progress_bar
        };
        return div()
            .relative()
            .size(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .child(base)
            .child(
                div()
                    .absolute()
                    .top(px(-3.))
                    .right(px(-4.))
                    .size(px(14.))
                    .rounded_full()
                    .bg(theme.sidebar)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(update_progress_ring(
                        px(12.),
                        1.8,
                        fraction,
                        track_color,
                        arc_color,
                    )),
            )
            .into_any_element();
    }

    base.into_any_element()
}

pub(super) fn settings_update_card(stores: &AppStores, locale: Locale, cx: &App) -> Div {
    let theme = cx.theme();
    let dark = theme.mode.is_dark();
    let is_zh = matches!(locale, Locale::ZhCn);
    let state = stores.update.read(cx).0.clone();
    let supported = cfg!(target_os = "macos");

    let version_title = format!("Vela v{}", env!("CARGO_PKG_VERSION"));
    let version_badge = match state.as_ref() {
        AppUpdateState::Available { release }
        | AppUpdateState::Downloading { release, .. }
        | AppUpdateState::Verifying { release } => Some((
            format!("→ v{}", release.version),
            theme.accent,
            theme.accent_foreground,
        )),
        AppUpdateState::ReadyToInstall { release } | AppUpdateState::Installing { release } => {
            Some((
                format!("→ v{}", release.version),
                theme.success.opacity(if dark { 0.20 } else { 0.14 }),
                theme.success,
            ))
        }
        _ => None,
    };

    let (subtitle, subtitle_color) = match state.as_ref() {
        AppUpdateState::Idle => (
            t(locale, Text::UpdateBackgroundIdle).to_owned(),
            theme.muted_foreground,
        ),
        AppUpdateState::UpToDate => (
            t(locale, Text::UpdateUpToDateShort).to_owned(),
            theme.muted_foreground,
        ),
        AppUpdateState::OfflineDemo => (
            t(locale, Text::UpdateOfflineDemo).to_owned(),
            theme.muted_foreground,
        ),
        AppUpdateState::Unavailable => (
            t(locale, Text::UpdateCheckUnavailable).to_owned(),
            theme.muted_foreground,
        ),
        AppUpdateState::Checking => (
            t(locale, Text::CheckingForUpdates).to_owned(),
            theme.muted_foreground,
        ),
        AppUpdateState::Available { release } => {
            let skipped = stores
                .settings
                .read(cx)
                .snapshot
                .desktop
                .is_version_skipped(&release.version);
            if skipped {
                (
                    if is_zh {
                        format!(
                            "发现新版本 v{}（已跳过自动提醒，可随时下载）",
                            release.version
                        )
                    } else {
                        format!(
                            "v{} available (skipped — download anytime from here)",
                            release.version
                        )
                    },
                    theme.muted_foreground,
                )
            } else {
                (
                    if is_zh {
                        format!("发现新版本 v{} — 点击下载更新", release.version)
                    } else {
                        format!("v{} available — click to download", release.version)
                    },
                    theme.foreground,
                )
            }
        }
        AppUpdateState::Downloading {
            release,
            downloaded,
            total,
        } => {
            let text = if let Some(total) = total.filter(|&total| total > 0) {
                let pct = ((*downloaded as f64 / total as f64) * 100.0).round() as u8;
                if is_zh {
                    format!(
                        "正在后台下载 v{} · {pct}% ({} / {})",
                        release.version,
                        bytes_compact(*downloaded),
                        bytes_compact(total)
                    )
                } else {
                    format!(
                        "Downloading v{} in background · {pct}% ({} / {})",
                        release.version,
                        bytes_compact(*downloaded),
                        bytes_compact(total)
                    )
                }
            } else if *downloaded > 0 {
                if is_zh {
                    format!(
                        "正在后台下载 v{} ({})…",
                        release.version,
                        bytes_compact(*downloaded)
                    )
                } else {
                    format!(
                        "Downloading v{} in background ({})…",
                        release.version,
                        bytes_compact(*downloaded)
                    )
                }
            } else if is_zh {
                format!("正在后台下载 v{}…", release.version)
            } else {
                format!("Downloading v{} in background…", release.version)
            };
            (text, theme.muted_foreground)
        }
        AppUpdateState::Verifying { release } => (
            if is_zh {
                format!("正在校验 v{} 安装包与签名…", release.version)
            } else {
                format!("Verifying v{}…", release.version)
            },
            theme.muted_foreground,
        ),
        AppUpdateState::ReadyToInstall { release } => {
            let skipped = stores
                .settings
                .read(cx)
                .snapshot
                .desktop
                .is_version_skipped(&release.version);
            if skipped {
                (
                    if is_zh {
                        format!(
                            "v{} 已下载就绪（已跳过自动提醒，可随时更新）",
                            release.version
                        )
                    } else {
                        format!(
                            "v{} ready (skipped — install anytime from here)",
                            release.version
                        )
                    },
                    theme.muted_foreground,
                )
            } else {
                (
                    if is_zh {
                        format!("v{} 已下载就绪 — 重启即可完成更新", release.version)
                    } else {
                        format!(
                            "v{} downloaded — ready to restart and update",
                            release.version
                        )
                    },
                    theme.success,
                )
            }
        }
        AppUpdateState::Installing { release } => (
            if is_zh {
                format!("正在安装 v{} 并重启…", release.version)
            } else {
                format!("Applying v{} and restarting…", release.version)
            },
            theme.success,
        ),
        AppUpdateState::Error { message, .. } => (message.clone(), theme.danger),
    };

    let trailing: AnyElement = match state.as_ref() {
        AppUpdateState::Available { release } => {
            let runtime = stores.runtime.clone();
            let version = release.version.clone();
            row()
                .flex_none()
                .gap_2()
                .child(
                    Button::new("settings-available-release-notes")
                        .small()
                        .ghost()
                        .rounded(radius::CONTROL)
                        .label(t(locale, Text::ReleaseNotesAction))
                        .on_click(|_, window, cx| open_update_dialog(window, cx)),
                )
                .child(
                    Button::new("settings-download-update")
                        .small()
                        .primary()
                        .rounded(radius::CONTROL)
                        .icon(IconName::Download)
                        .label(t(locale, Text::DownloadUpdate))
                        .disabled(!supported)
                        .on_click(move |_, _, _| {
                            runtime.download_app_update(version.clone());
                        }),
                )
                .into_any_element()
        }
        AppUpdateState::ReadyToInstall { release } => {
            let runtime = stores.runtime.clone();
            let version = release.version.clone();
            row()
                .flex_none()
                .gap_2()
                .child(
                    Button::new("settings-update-release-notes")
                        .small()
                        .ghost()
                        .rounded(radius::CONTROL)
                        .label(t(locale, Text::ReleaseNotesAction))
                        .on_click(|_, window, cx| open_update_dialog(window, cx)),
                )
                .child(
                    Button::new("settings-restart-and-update")
                        .small()
                        .primary()
                        .rounded(radius::CONTROL)
                        .icon(IconName::RotateCw)
                        .label(t(locale, Text::RestartAndUpdate))
                        .disabled(!supported)
                        .on_click(move |_, _, cx| {
                            trigger_install_update(runtime.clone(), version.clone(), cx);
                        }),
                )
                .into_any_element()
        }
        AppUpdateState::Checking
        | AppUpdateState::Downloading { .. }
        | AppUpdateState::Verifying { .. }
        | AppUpdateState::Installing { .. } => {
            let fraction = update_ring_fraction(state.as_ref()).unwrap_or(0.28);
            let track_color = theme
                .muted_foreground
                .opacity(if dark { 0.28 } else { 0.22 });
            let arc_color = if matches!(state.as_ref(), AppUpdateState::Installing { .. }) {
                theme.success
            } else {
                theme.progress_bar
            };
            let center_icon = match state.as_ref() {
                AppUpdateState::Downloading { .. } => IconName::Download,
                AppUpdateState::Verifying { .. } => IconName::ShieldCheck,
                AppUpdateState::Installing { .. } => IconName::RotateCw,
                _ => IconName::RefreshCw,
            };
            let tip: SharedString = update_tooltip_text(state.as_ref(), locale)
                .unwrap_or_else(|| t(locale, Text::CheckingForUpdates).to_owned())
                .into();
            div()
                .id("settings-update-progress-ring")
                .size(px(36.))
                .flex_none()
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.bg(theme.list_hover))
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                .on_click(|_, window, cx| open_update_dialog(window, cx))
                .child(
                    div()
                        .relative()
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(update_progress_ring(
                            px(28.),
                            2.6,
                            fraction,
                            track_color,
                            arc_color,
                        ))
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::new(center_icon).size(px(11.)).text_color(arc_color)),
                        ),
                )
                .into_any_element()
        }
        AppUpdateState::Idle
        | AppUpdateState::UpToDate
        | AppUpdateState::Unavailable
        | AppUpdateState::OfflineDemo
        | AppUpdateState::Error { .. } => Button::new("check-app-updates")
            .small()
            .outline()
            .rounded(radius::CONTROL)
            .icon(IconName::RefreshCw)
            .label(t(locale, Text::CheckForUpdates))
            .on_click(|_, window, cx| open_update_check(window, cx))
            .into_any_element(),
    };

    card(cx).flex_none().w_full().p_4().child(
        row()
            .w_full()
            .justify_between()
            .items_center()
            .gap_4()
            .child(
                column()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(
                        row()
                            .items_center()
                            .gap_2()
                            .child(
                                data_text(version_title, cx)
                                    .text_size(text::SECTION)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground),
                            )
                            .children(version_badge.map(|(badge, bg, fg)| {
                                data_text(badge, cx)
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .px_1p5()
                                    .py(px(1.))
                                    .rounded(radius::BADGE)
                                    .bg(bg)
                                    .text_size(text::BADGE)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(fg)
                            })),
                    )
                    .child(
                        data_text(subtitle, cx)
                            .text_size(text::CAPTION)
                            .text_color(subtitle_color),
                    ),
            )
            .child(trailing),
    )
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
            AppUpdateState::Available { .. } => Text::UpdateAvailable,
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
                                    .text_size(crate::tokens::text::SECTION)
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
                                .text_size(crate::tokens::text::CAPTION)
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
                                .text_size(crate::tokens::text::COMPACT)
                                .text_color(if state.is_ready() {
                                    theme.success
                                } else {
                                    theme.muted_foreground
                                }),
                            )
                            .children(release.as_ref().and_then(|info| {
                                info.published_at.as_ref().map(|date| {
                                    data_text(format!("· {date}"), cx)
                                        .text_size(crate::tokens::text::COMPACT)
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
                    .text_size(crate::tokens::text::COMPACT)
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
        let stores_for_skip = self.stores.clone();
        let action_row = match state.as_ref() {
            AppUpdateState::Available { release } => {
                let version = release.version.clone();
                let skip_version = release.version.clone();
                let skipped = self
                    .stores
                    .settings
                    .read(cx)
                    .snapshot
                    .desktop
                    .is_version_skipped(&release.version);
                Some(
                    row()
                        .w_full()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .pt_1()
                        .child(
                            Button::new("skip-available-update")
                                .ghost()
                                .label(t(locale, Text::SkipThisVersion))
                                .disabled(skipped)
                                .on_click(move |_, window, cx| {
                                    stores_for_skip.send(
                                        vela_domain::AppCommand::UpdateDesktop(
                                            vela_domain::DesktopSetting::SkippedUpdateVersion(
                                                Some(skip_version.clone()),
                                            ),
                                        ),
                                        cx,
                                    );
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            row()
                                .gap_2()
                                .items_center()
                                .child(
                                    Button::new("later-available-update")
                                        .outline()
                                        .label(t(locale, Text::UpdateLater))
                                        .on_click(|_, window, cx| window.close_dialog(cx)),
                                )
                                .child(
                                    Button::new("download-app-update")
                                        .primary()
                                        .icon(IconName::Download)
                                        .label(t(locale, Text::DownloadUpdate))
                                        .disabled(!supported)
                                        .on_click(move |_, _, _| {
                                            runtime.download_app_update(version.clone());
                                        }),
                                ),
                        ),
                )
            }
            AppUpdateState::ReadyToInstall { release } => {
                let version = release.version.clone();
                let skip_version = release.version.clone();
                let skipped = self
                    .stores
                    .settings
                    .read(cx)
                    .snapshot
                    .desktop
                    .is_version_skipped(&release.version);
                Some(
                    row()
                        .w_full()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .pt_1()
                        .child(
                            Button::new("skip-app-update")
                                .ghost()
                                .label(t(locale, Text::SkipThisVersion))
                                .disabled(skipped)
                                .on_click(move |_, window, cx| {
                                    stores_for_skip.send(
                                        vela_domain::AppCommand::UpdateDesktop(
                                            vela_domain::DesktopSetting::SkippedUpdateVersion(
                                                Some(skip_version.clone()),
                                            ),
                                        ),
                                        cx,
                                    );
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            row()
                                .gap_2()
                                .items_center()
                                .child(
                                    Button::new("later-app-update")
                                        .outline()
                                        .label(t(locale, Text::UpdateLater))
                                        .on_click(|_, window, cx| window.close_dialog(cx)),
                                )
                                .child(
                                    Button::new("install-app-update")
                                        .primary()
                                        .icon(IconName::RotateCw)
                                        .label(t(locale, Text::RestartAndUpdate))
                                        .disabled(!supported)
                                        .on_click(move |_, _, cx| {
                                            trigger_install_update(
                                                runtime.clone(),
                                                version.clone(),
                                                cx,
                                            );
                                        }),
                                ),
                        ),
                )
            }
            AppUpdateState::Downloading { release, .. } | AppUpdateState::Verifying { release } => {
                let skip_version = release.version.clone();
                Some(
                    row()
                        .w_full()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .pt_1()
                        .child(
                            Button::new("skip-downloading-update")
                                .ghost()
                                .label(t(locale, Text::SkipThisVersion))
                                .on_click(move |_, window, cx| {
                                    stores_for_skip.send(
                                        vela_domain::AppCommand::UpdateDesktop(
                                            vela_domain::DesktopSetting::SkippedUpdateVersion(
                                                Some(skip_version.clone()),
                                            ),
                                        ),
                                        cx,
                                    );
                                    window.close_dialog(cx);
                                }),
                        )
                        .child(
                            Button::new("background-downloading-update")
                                .outline()
                                .label(t(locale, Text::UpdateLater))
                                .on_click(|_, window, cx| window.close_dialog(cx)),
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
            AppUpdateState::Error { release, .. } => {
                let retry_version = release.as_ref().map(|r| r.version.clone());
                Some(
                    row().w_full().justify_end().pt_1().child(
                        Button::new("retry-app-update")
                            .label(t(locale, Text::Retry))
                            .on_click(move |_, _, _| {
                                if let Some(version) = retry_version.clone() {
                                    runtime.download_app_update(version);
                                } else {
                                    runtime.trigger_update_check();
                                }
                            }),
                    ),
                )
            }
            AppUpdateState::Unavailable => Some(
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
                        .text_size(crate::tokens::text::COMPACT)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground)
                        .child(label.to_owned()),
                )
                .children((!stats.is_empty()).then(|| {
                    data_text(stats, cx)
                        .text_size(crate::tokens::text::CAPTION)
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
                        .text_size(crate::tokens::text::BODY)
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
                                .text_size(crate::tokens::text::BODY)
                                .text_color(theme.primary)
                                .child("•"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(crate::tokens::text::BODY)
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
                    .text_size(crate::tokens::text::BODY)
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
                .text_size(crate::tokens::text::CAPTION)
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
                    .text_size(crate::tokens::text::CAPTION)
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
                .text_size(crate::tokens::text::COMPACT)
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
