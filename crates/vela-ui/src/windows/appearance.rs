use super::{Locale, Text, card, column, row, t};
use crate::stores::AppStores;
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, Selectable, Sizable,
        button::{Button, ButtonCustomVariant, ButtonVariants},
        theme::{Theme, ThemeConfig, ThemeMode},
    },
    *,
};
use std::rc::Rc;
use vela_domain::{
    AppCommand, DesktopPreferences, DesktopSetting, LanguagePreference, LoginItemStatus,
    ThemePreference,
};

pub fn install_appearance(cx: &mut App) {
    let mode = cx.window_appearance();
    Theme::update(cx, |theme| {
        theme.light_theme = Rc::new(configure((*theme.light_theme).clone(), false));
        theme.dark_theme = Rc::new(configure((*theme.dark_theme).clone(), true));
    });
    Theme::change(mode, None, cx);
}

pub(crate) fn apply_theme_preference(preference: ThemePreference, cx: &mut App) {
    let mode = match preference {
        ThemePreference::System => ThemeMode::from(cx.window_appearance()),
        ThemePreference::Light => ThemeMode::Light,
        ThemePreference::Dark => ThemeMode::Dark,
    };
    apply_theme(mode, cx);
}

pub(crate) fn apply_theme(mode: ThemeMode, cx: &mut App) {
    if cx.theme().mode != mode {
        Theme::change(mode, None, cx);
    }
}

pub(super) fn desktop_controls(
    stores: &AppStores,
    settings: &DesktopPreferences,
    locale: Locale,
    cx: &App,
) -> Div {
    let themes = [
        (t(locale, Text::MatchSystem), ThemePreference::System),
        (t(locale, Text::LightTheme), ThemePreference::Light),
        (t(locale, Text::DarkTheme), ThemePreference::Dark),
    ];
    let languages = [
        (t(locale, Text::MatchSystem), LanguagePreference::System),
        ("English", LanguagePreference::En),
        ("简体中文", LanguagePreference::ZhCn),
    ];
    let mut panel = card(cx)
        .gap_2()
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(t(locale, Text::Appearance)),
        )
        .child(
            column()
                .gap_0()
                .child(setting_row(t(locale, Text::AppearanceMode), cx).child(
                    row().gap_1().children(themes.into_iter().enumerate().map(
                        |(i, (label, mode))| {
                            setting_button(
                                ("desktop-theme", i),
                                label,
                                settings.theme == mode,
                                DesktopSetting::Theme(mode),
                                stores,
                                cx,
                            )
                        },
                    )),
                ))
                .child(
                    setting_row(t(locale, Text::InterfaceLanguage), cx).child(
                        row()
                            .gap_1()
                            .children(languages.into_iter().enumerate().map(
                                |(i, (label, language))| {
                                    setting_button(
                                        ("desktop-language", i),
                                        label,
                                        settings.language == language,
                                        DesktopSetting::Language(language),
                                        stores,
                                        cx,
                                    )
                                },
                            )),
                    ),
                ),
        );
    if cfg!(target_os = "macos") {
        panel = panel.child(
            column()
                .gap_0()
                .child(
                    setting_row(t(locale, Text::KeepRunning), cx).child(setting_button(
                        "desktop-background",
                        t(
                            locale,
                            if settings.keep_running {
                                Text::On
                            } else {
                                Text::Off
                            },
                        ),
                        settings.keep_running,
                        DesktopSetting::KeepRunning(!settings.keep_running),
                        stores,
                        cx,
                    )),
                )
                .child(
                    setting_row(t(locale, Text::MenuBarRates), cx).child(setting_button(
                        "desktop-menu-rates",
                        t(
                            locale,
                            if settings.menu_bar_rates {
                                Text::On
                            } else {
                                Text::Off
                            },
                        ),
                        settings.menu_bar_rates,
                        DesktopSetting::MenuBarRates(!settings.menu_bar_rates),
                        stores,
                        cx,
                    )),
                ),
        );
        panel = panel.child(
            setting_row(t(locale, Text::HideDock), cx).child(setting_button(
                "desktop-hide-dock",
                t(
                    locale,
                    if settings.hide_dock {
                        Text::On
                    } else {
                        Text::Off
                    },
                ),
                settings.hide_dock,
                DesktopSetting::HideDock(!settings.hide_dock),
                stores,
                cx,
            )),
        );
    }
    panel
}

fn setting_row(label: &str, cx: &App) -> Div {
    row()
        .justify_between()
        .min_h(px(33.))
        .py_1()
        .text_sm()
        .border_t_1()
        .border_color(cx.theme().border)
        .child(label.to_owned())
}

pub(super) fn login_controls(
    stores: &AppStores,
    status: LoginItemStatus,
    mock: bool,
    busy: bool,
    locale: Locale,
    cx: &App,
) -> Div {
    let status = if mock && status == LoginItemStatus::Unavailable {
        LoginItemStatus::Disabled
    } else {
        status
    };
    let enabled = matches!(
        status,
        LoginItemStatus::Enabled | LoginItemStatus::NeedsApproval
    );
    let settings = stores.clone();
    let toggle = stores.clone();
    let mut controls = row().gap_2();
    match status {
        LoginItemStatus::NeedsApproval => {
            controls = controls.child(
                Button::new("open-login-approval")
                    .small()
                    .ghost()
                    .label(t(locale, Text::LoginApproval))
                    .on_click(move |_, _, cx| {
                        settings.send(AppCommand::OpenLoginItemsSettings, cx)
                    }),
            );
        }
        LoginItemStatus::Unavailable => {
            controls = controls.child(super::muted(t(locale, Text::LoginUnavailable), cx));
        }
        _ => {}
    }
    card(cx).p_3().child(
        row()
            .justify_between()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t(locale, Text::LoginItem)),
            )
            .child(
                controls.child(
                    Button::new("login-item")
                        .small()
                        .ghost()
                        .label(t(locale, if enabled { Text::On } else { Text::Off }))
                        .selected(enabled)
                        .disabled(busy || status == LoginItemStatus::Unavailable)
                        .on_click(move |_, _, cx| {
                            toggle.send(AppCommand::SetLoginItem(!enabled), cx)
                        }),
                ),
            ),
    )
}

pub(super) fn proxy_guard_controls(
    stores: &AppStores,
    state: &vela_domain::SettingsSnapshot,
    locale: Locale,
    cx: &App,
) -> Div {
    let enabled = state.desktop.system_proxy_guard;
    card(cx)
        .p_3()
        .gap_1()
        .child(
            row()
                .justify_between()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t(locale, Text::SystemProxyGuard)),
                )
                .child(setting_button(
                    "desktop-proxy-guard",
                    t(locale, if enabled { Text::On } else { Text::Off }),
                    enabled,
                    DesktopSetting::SystemProxyGuard(!enabled),
                    stores,
                    cx,
                )),
        )
        .child(super::muted(
            t(
                locale,
                if state.proxy_guard_paused {
                    Text::SystemProxyGuardPaused
                } else {
                    Text::SystemProxyGuardHint
                },
            ),
            cx,
        ))
}

fn setting_button(
    id: impl Into<ElementId>,
    label: &'static str,
    selected: bool,
    setting: DesktopSetting,
    stores: &AppStores,
    cx: &App,
) -> Button {
    let stores = stores.clone();
    Button::new(id)
        .small()
        .label(label)
        .selected(selected)
        .custom(control(cx, selected, cx.theme().accent_foreground))
        .on_click(move |_, _, cx| stores.send(AppCommand::UpdateDesktop(setting), cx))
}

fn configure(mut theme: ThemeConfig, dark: bool) -> ThemeConfig {
    let [
        surface,
        chrome,
        sidebar,
        muted,
        foreground,
        secondary,
        border,
        primary,
        tint,
        primary_text,
        chart_blue,
        chart_teal,
        success,
    ] = if dark {
        [
            "#1D2430", "#202834", "#191F29", "#283343", "#EEF2F7", "#ABB9CC", "#344253", "#5682C4",
            "#293E59", "#B9D3FA", "#78A9EE", "#55D4BA", "#61D4A7",
        ]
    } else {
        [
            "#FFFFFF", "#F9FBFD", "#EDF1F6", "#F1F4F8", "#1C2736", "#54647A", "#E0E6EE", "#335D9C",
            "#E4EDFA", "#2A5187", "#375FB7", "#087F77", "#16825E",
        ]
    };
    theme.font_size = Some(14.);
    theme.radius = Some(6);
    theme.radius_lg = Some(10);
    let colors = &mut theme.colors;
    colors.background = Some(surface.into());
    colors.foreground = Some(foreground.into());
    colors.border = Some(border.into());
    colors.input = Some(border.into());
    colors.muted = Some(muted.into());
    colors.muted_foreground = Some(secondary.into());
    colors.title_bar = Some(chrome.into());
    colors.title_bar_border = Some(border.into());
    colors.sidebar = Some(sidebar.into());
    colors.sidebar_border = Some(border.into());
    colors.sidebar_foreground = Some(secondary.into());
    colors.sidebar_accent = Some(tint.into());
    colors.sidebar_accent_foreground = Some(primary_text.into());
    colors.accent = Some(tint.into());
    colors.accent_foreground = Some(primary_text.into());
    colors.selection = Some(tint.into());
    colors.primary = Some(primary.into());
    colors.ring = Some(primary.into());
    colors.primary_foreground = Some("#FFFFFF".into());
    colors.info = Some(chart_blue.into());
    colors.success = Some(success.into());
    colors.chart_1 = Some(chart_blue.into());
    colors.chart_2 = Some(chart_teal.into());
    colors.list_head = Some(muted.into());
    colors.list_hover = Some(muted.into());
    colors.list_active = Some(tint.into());
    colors.list_active_border = Some(primary.into());
    colors.popover = Some(surface.into());
    colors.popover_foreground = Some(foreground.into());
    theme
}

pub(super) fn workspace(cx: &App) -> Hsla {
    if cx.theme().mode.is_dark() {
        rgb(0x151d29).into()
    } else {
        rgb(0xf5f7fa).into()
    }
}

pub(super) fn control(cx: &App, selected: bool, color: Hsla) -> ButtonCustomVariant {
    let theme = cx.theme();
    ButtonCustomVariant::new(cx)
        .color(if selected { color } else { theme.transparent })
        .foreground(if selected {
            color
        } else {
            theme.muted_foreground
        })
        .hover_foreground(if selected { color } else { theme.foreground })
        .hover(if selected {
            color.opacity(0.19)
        } else {
            theme.muted
        })
        .active(if selected {
            color.opacity(0.25)
        } else {
            theme.accent
        })
}

pub(super) fn status_dot(connected: bool, cx: &App) -> Div {
    let color = if connected {
        cx.theme().success
    } else {
        cx.theme().muted_foreground
    };
    div()
        .size(px(16.))
        .rounded_full()
        .bg(color.opacity(0.13))
        .flex()
        .items_center()
        .justify_center()
        .child(div().size(px(6.)).rounded_full().bg(color))
}
