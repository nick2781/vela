use super::{Locale, Text, card, column, data_text, muted, row, t};
use crate::{
    stores::AppStores,
    tokens::{height, radius, text},
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, InteractiveElementExt as _, Selectable, Sizable,
        button::{Button, ButtonCustomVariant, ButtonVariants},
        menu::{DropdownMenu as _, PopupMenuItem},
        switch::Switch,
        theme::{Theme, ThemeMode, ThemeRegistry},
    },
    prelude::FluentBuilder as _,
    *,
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};
use vela_domain::{
    AppCommand, DesktopPreferences, DesktopSetting, EnhancedServiceState, LanguagePreference,
    LoginItemStatus, SettingsSnapshot, ThemePreference, VelaError,
};

pub fn install_appearance(cx: &mut App) -> Result<(), VelaError> {
    let mode = cx.window_appearance();
    ThemeRegistry::global_mut(cx)
        .load_themes_from_str(include_str!("../../themes/vela.json"))
        .map_err(|error| VelaError::Configuration(error.to_string()))?;
    let registry = ThemeRegistry::global(cx);
    let light = registry.themes().get("Vela Light").cloned();
    let dark = registry.themes().get("Vela Dark").cloned();
    let (Some(light), Some(dark)) = (light, dark) else {
        return Err(VelaError::Configuration(
            "Vela theme variants are missing".into(),
        ));
    };
    Theme::update(cx, |theme| {
        theme.light_theme = light;
        theme.dark_theme = dark;
    });
    Theme::change(mode, None, cx);
    Ok(())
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
    let current_theme = themes
        .iter()
        .find(|(_, mode)| *mode == settings.theme)
        .map_or(t(locale, Text::MatchSystem), |(label, _)| *label);
    let current_language = languages
        .iter()
        .find(|(_, lang)| *lang == settings.language)
        .map_or(t(locale, Text::MatchSystem), |(label, _)| *label);
    let selected_theme = settings.theme;
    let selected_language = settings.language;
    let theme_stores = stores.clone();
    let lang_stores = stores.clone();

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
                .child(
                    setting_row(t(locale, Text::AppearanceMode), cx).child(
                        Button::new("desktop-theme-dropdown")
                            .small()
                            .outline()
                            .h(height::CONTROL_SM)
                            .min_w(px(136.))
                            .rounded(radius::CONTROL)
                            .child(
                                row()
                                    .w_full()
                                    .justify_between()
                                    .gap_2()
                                    .child(current_theme)
                                    .child(
                                        Icon::new(IconName::ChevronDown)
                                            .size(px(13.))
                                            .text_color(cx.theme().muted_foreground),
                                    ),
                            )
                            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                                themes.into_iter().fold(menu, |menu, (label, mode)| {
                                    let stores = theme_stores.clone();
                                    menu.item(
                                        PopupMenuItem::new(label)
                                            .checked(selected_theme == mode)
                                            .on_click(move |_, _, cx| {
                                                stores.send(
                                                    AppCommand::UpdateDesktop(
                                                        DesktopSetting::Theme(mode),
                                                    ),
                                                    cx,
                                                )
                                            }),
                                    )
                                })
                            }),
                    ),
                )
                .child(
                    setting_row(t(locale, Text::InterfaceLanguage), cx).child(
                        Button::new("desktop-language-dropdown")
                            .small()
                            .outline()
                            .h(height::CONTROL_SM)
                            .min_w(px(136.))
                            .rounded(radius::CONTROL)
                            .child(
                                row()
                                    .w_full()
                                    .justify_between()
                                    .gap_2()
                                    .child(current_language)
                                    .child(
                                        Icon::new(IconName::ChevronDown)
                                            .size(px(13.))
                                            .text_color(cx.theme().muted_foreground),
                                    ),
                            )
                            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                                languages.into_iter().fold(menu, |menu, (label, language)| {
                                    let stores = lang_stores.clone();
                                    menu.item(
                                        PopupMenuItem::new(label)
                                            .checked(selected_language == language)
                                            .on_click(move |_, _, cx| {
                                                stores.send(
                                                    AppCommand::UpdateDesktop(
                                                        DesktopSetting::Language(language),
                                                    ),
                                                    cx,
                                                )
                                            }),
                                    )
                                })
                            }),
                    ),
                ),
        );
    if cfg!(target_os = "macos") {
        panel = panel.child(
            column()
                .gap_0()
                .child(
                    setting_row(t(locale, Text::KeepRunning), cx).child(setting_switch(
                        "desktop-background",
                        t(locale, Text::KeepRunning),
                        settings.keep_running,
                        DesktopSetting::KeepRunning,
                        stores,
                    )),
                )
                .child(
                    setting_row(t(locale, Text::MenuBarRates), cx).child(setting_switch(
                        "desktop-menu-rates",
                        t(locale, Text::MenuBarRates),
                        settings.menu_bar_rates,
                        DesktopSetting::MenuBarRates,
                        stores,
                    )),
                )
                .child(
                    setting_row(t(locale, Text::HideDock), cx).child(setting_switch(
                        "desktop-hide-dock",
                        t(locale, Text::HideDock),
                        settings.hide_dock,
                        DesktopSetting::HideDock,
                        stores,
                    )),
                ),
        );
    }
    panel
}

fn setting_switch(
    id: impl Into<ElementId>,
    aria_label: &'static str,
    checked: bool,
    setting: fn(bool) -> DesktopSetting,
    stores: &AppStores,
) -> Switch {
    let stores = stores.clone();
    Switch::new(id)
        .checked(checked)
        .accessibility_label(aria_label)
        .on_click(move |next, _, cx| stores.send(AppCommand::UpdateDesktop(setting(*next)), cx))
}

fn setting_row(label: &str, cx: &App) -> Div {
    row()
        .flex_wrap()
        .justify_between()
        .gap_3()
        .min_h(height::SETTING_ROW)
        .py_1p5()
        .text_size(text::BODY)
        .border_t_1()
        .border_color(cx.theme().border)
        .child(div().min_w_0().child(label.to_owned()))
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
    card(cx).p_4().child(
        row()
            .justify_between()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t(locale, Text::LoginItem)),
            )
            .child(
                controls.child(
                    Switch::new("login-item")
                        .checked(enabled)
                        .accessibility_label(t(locale, Text::LoginItem))
                        .disabled(busy || status == LoginItemStatus::Unavailable)
                        .on_click(move |next, _, cx| {
                            toggle.send(AppCommand::SetLoginItem(*next), cx)
                        }),
                ),
            ),
    )
}

pub(super) fn proxy_guard_controls(
    stores: &AppStores,
    state: &SettingsSnapshot,
    locale: Locale,
    cx: &App,
) -> Div {
    let enabled = state.desktop.system_proxy_guard;
    card(cx)
        .p_4()
        .gap_1()
        .child(
            row()
                .justify_between()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t(locale, Text::SystemProxyGuard)),
                )
                .child(setting_switch(
                    "desktop-proxy-guard",
                    t(locale, Text::SystemProxyGuard),
                    enabled,
                    DesktopSetting::SystemProxyGuard,
                    stores,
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

pub(super) fn cli_controls(stores: &AppStores, locale: Locale, cx: &App) -> Div {
    let installed = stores.runtime.cli_install_status();
    let runtime = stores.runtime.clone();
    let runtime_skill = stores.runtime.clone();
    let skill_md = stores.runtime.agent_skill_markdown().to_owned();
    let status_text = installed
        .as_ref()
        .map(|p| {
            format!(
                "Installed: {}  ·  Try: vela doctor · vela capture watch --json",
                p.display()
            )
        })
        .unwrap_or_else(|| {
            "Not linked in PATH yet  ·  Try: vela doctor · vela capture watch --json".to_owned()
        });
    let install_label = if installed.is_some() {
        t(locale, Text::ReinstallCli)
    } else {
        t(locale, Text::InstallCli)
    };
    let settings_store = stores.settings.clone();
    let settings_store_skill = stores.settings.clone();

    card(cx)
        .p_4()
        .gap_2()
        .child(
            row()
                .w_full()
                .flex_wrap()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t(locale, Text::CliToolTitle)),
                )
                .child(
                    row()
                        .flex_wrap()
                        .gap_1p5()
                        .child(
                            Button::new("copy-vela-agent-skill")
                                .small()
                                .ghost()
                                .rounded(radius::CONTROL)
                                .icon(IconName::Copy)
                                .label(t(locale, Text::CopyAgentSkill))
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        skill_md.clone(),
                                    ));
                                }),
                        )
                        .child(
                            Button::new("install-vela-agent-skill")
                                .small()
                                .outline()
                                .rounded(radius::CONTROL)
                                .icon(IconName::Bot)
                                .label(t(locale, Text::InstallAgentSkill))
                                .on_click(move |_, _, cx| {
                                    if let Err(err) = runtime_skill.install_agent_skill() {
                                        settings_store_skill.update(cx, |s, cx| {
                                            Arc::make_mut(&mut s.snapshot).error =
                                                Some(err.to_string());
                                            cx.notify();
                                        });
                                    } else {
                                        settings_store_skill.update(cx, |s, cx| {
                                            Arc::make_mut(&mut s.snapshot).error = None;
                                            cx.notify();
                                        });
                                    }
                                }),
                        )
                        .child(
                            Button::new("install-vela-cli")
                                .small()
                                .primary()
                                .rounded(radius::CONTROL)
                                .icon(IconName::SquareTerminal)
                                .label(install_label)
                                .on_click(move |_, _, cx| {
                                    if let Err(err) = runtime.install_cli() {
                                        settings_store.update(cx, |s, cx| {
                                            Arc::make_mut(&mut s.snapshot).error =
                                                Some(err.to_string());
                                            cx.notify();
                                        });
                                    } else {
                                        settings_store.update(cx, |_, cx| cx.notify());
                                    }
                                }),
                        ),
                ),
        )
        .child(muted(t(locale, Text::CliToolHint), cx))
        .child(
            data_text(status_text, cx)
                .text_size(text::CAPTION)
                .text_color(cx.theme().muted_foreground),
        )
}

pub(super) fn service_controls(
    stores: &AppStores,
    state: &SettingsSnapshot,
    locale: Locale,
    cx: &App,
) -> Div {
    let info = &state.enhanced_service;
    let (status_label, status_color) = match info.state {
        EnhancedServiceState::Ready => (Text::ServiceReady, cx.theme().success),
        EnhancedServiceState::NotInstalled => {
            (Text::ServiceNotInstalled, cx.theme().muted_foreground)
        }
        EnhancedServiceState::NeedsUpdate => (Text::ServiceNeedsUpdate, cx.theme().warning),
        EnhancedServiceState::Incompatible => (Text::ServiceIncompatible, cx.theme().danger),
        EnhancedServiceState::Busy => (Text::ServiceBusy, cx.theme().warning),
        EnhancedServiceState::Unavailable => {
            (Text::ServiceUnavailable, cx.theme().muted_foreground)
        }
    };
    let installed = matches!(
        info.state,
        EnhancedServiceState::Ready
            | EnhancedServiceState::NeedsUpdate
            | EnhancedServiceState::Incompatible
            | EnhancedServiceState::Busy
    );
    let version_text = match (&info.installed_version, &info.bundled_version) {
        (Some(inst), Some(bundled)) if inst != bundled => format!("v{inst} → v{bundled}"),
        (Some(inst), _) => format!("v{inst}"),
        (None, Some(bundled)) => format!("v{bundled}"),
        (None, None) => String::new(),
    };
    let reinstall_stores = stores.clone();
    let uninstall_stores = stores.clone();
    let mut actions = row().gap_1p5();
    if info.can_install {
        let label = if installed {
            Text::ServiceUpdateAction
        } else {
            Text::ServiceInstallAction
        };
        actions = actions.child(
            Button::new("service-reinstall")
                .small()
                .ghost()
                .icon(IconName::RefreshCw)
                .label(t(locale, label))
                .disabled(state.busy || info.state == EnhancedServiceState::Busy)
                .on_click(move |_, _, cx| reinstall_stores.send(AppCommand::ReinstallService, cx)),
        );
    }
    if installed && info.can_uninstall {
        actions = actions.child(
            Button::new("service-uninstall")
                .small()
                .danger()
                .icon(IconName::Trash)
                .label(t(locale, Text::ServiceUninstallAction))
                .disabled(state.busy || info.state == EnhancedServiceState::Busy)
                .on_click(move |_, _, cx| uninstall_stores.send(AppCommand::UninstallService, cx)),
        );
    }
    let mut section = column()
        .gap_1()
        .pt_2()
        .border_t_1()
        .border_color(cx.theme().border)
        .child(
            row()
                .flex_wrap()
                .justify_between()
                .gap_2()
                .child(
                    row()
                        .gap_2()
                        .child(
                            div()
                                .text_size(crate::tokens::text::BODY)
                                .font_weight(FontWeight::MEDIUM)
                                .child(t(locale, Text::PrivilegedService)),
                        )
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(4.))
                                .bg(status_color.opacity(0.16))
                                .text_size(text::BADGE)
                                .text_color(status_color)
                                .child(t(locale, status_label)),
                        )
                        .when(!version_text.is_empty(), |r| {
                            r.child(
                                data_text(version_text, cx)
                                    .text_size(text::CAPTION)
                                    .text_color(cx.theme().muted_foreground),
                            )
                        }),
                )
                .child(actions),
        );
    if info.core_outdated {
        section = section.child(muted(t(locale, Text::ServiceCoreOutdated), cx));
    }
    section
}

pub(super) fn segment_group(cx: &App) -> Div {
    row()
        .gap_0p5()
        .p(px(2.))
        .rounded(radius::PANEL)
        .bg(cx.theme().tab_bar_segmented)
}

pub(super) fn segment_tab(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    cx: &App,
) -> Button {
    Button::new(id)
        .small()
        .h(height::CONTROL_SM)
        .px_3()
        .rounded(radius::CONTROL)
        .text_size(text::COMPACT)
        .font_weight(if selected {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .label(label)
        .selected(selected)
        .custom(segment_control(cx, selected))
        .when(selected, |btn| btn.shadow_xs())
}

pub(super) fn segment_control(cx: &App, selected: bool) -> ButtonCustomVariant {
    let theme = cx.theme();
    ButtonCustomVariant::new(cx)
        .color(if selected {
            theme.tab_active
        } else {
            theme.transparent
        })
        .foreground(if selected {
            theme.tab_active_foreground
        } else {
            theme.tab_foreground
        })
        .hover_foreground(theme.foreground)
        .hover(if selected {
            theme.tab_active
        } else {
            theme.list_hover
        })
        .active(theme.tab_active)
}

pub(super) fn sidebar_control(cx: &App, selected: bool) -> ButtonCustomVariant {
    let theme = cx.theme();
    ButtonCustomVariant::new(cx)
        .color(if selected {
            theme.sidebar_accent
        } else {
            theme.transparent
        })
        .foreground(if selected {
            theme.sidebar_accent_foreground
        } else {
            theme.sidebar_foreground
        })
        .hover_foreground(if selected {
            theme.sidebar_accent_foreground
        } else {
            theme.foreground
        })
        .hover(if selected {
            theme.sidebar_accent
        } else {
            theme.list_hover
        })
        .active(theme.sidebar_accent)
}

pub(super) fn control(cx: &App, selected: bool, color: Hsla) -> ButtonCustomVariant {
    let theme = cx.theme();
    ButtonCustomVariant::new(cx)
        .color(if selected {
            theme.accent
        } else {
            theme.transparent
        })
        .foreground(if selected {
            color
        } else {
            theme.foreground.opacity(0.75)
        })
        .hover_foreground(if selected { color } else { theme.foreground })
        .hover(if selected {
            theme.accent
        } else {
            theme.list_hover
        })
        .active(theme.accent)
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

pub(super) fn process_icon(
    process: &str,
    process_path: &str,
    size: Pixels,
    cx: &App,
) -> AnyElement {
    type ImageCache = HashMap<String, Option<Arc<Image>>>;
    static CACHE: OnceLock<Mutex<ImageCache>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = if !process_path.is_empty() {
        process_path.to_owned()
    } else {
        process.to_owned()
    };
    let cached = if key.is_empty() {
        None
    } else if let Ok(guard) = cache.lock()
        && let Some(hit) = guard.get(&key)
    {
        hit.clone()
    } else {
        let image = vela_runtime::process_icon_png(process, process_path)
            .map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec())));
        if let Ok(mut guard) = cache.lock() {
            if guard.len() > 256 {
                guard.clear();
            }
            guard.insert(key, image.clone());
        }
        image
    };
    if let Some(image) = cached {
        img(image)
            .size(size)
            .rounded(size * 0.22)
            .flex_none()
            .into_any_element()
    } else {
        let cli = !process.is_empty()
            && process
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
        Icon::new(if cli {
            IconName::SquareTerminal
        } else {
            IconName::AppWindow
        })
        .size(size - px(2.))
        .text_color(cx.theme().muted_foreground)
        .flex_none()
        .into_any_element()
    }
}

struct DragBarState {
    should_move: bool,
}

/// Draggable titlebar strip compatible with `TitleBar::window_options()` (`app_owns_titlebar_drag`).
#[derive(IntoElement)]
pub(super) struct DragBar {
    id: ElementId,
    style: StyleRefinement,
    children: Vec<AnyElement>,
}

impl DragBar {
    pub(super) fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            children: Vec::new(),
        }
    }
}

impl Styled for DragBar {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for DragBar {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for DragBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_state(cx, |_, _| DragBarState { should_move: false });
        let mut bar = div()
            .id(self.id)
            .flex()
            .items_center()
            .window_control_area(WindowControlArea::Drag)
            .when(cfg!(target_os = "macos"), |this| {
                this.on_double_click(|_, window, _| window.titlebar_double_click())
            })
            .when(cfg!(target_os = "linux"), |this| {
                this.on_double_click(|_, window, _| window.zoom_window())
            })
            .on_mouse_down_out(window.listener_for(&state, |state, _, _, _| {
                state.should_move = false;
            }))
            .on_mouse_down(
                MouseButton::Left,
                window.listener_for(&state, |state, _, window, _| {
                    state.should_move = !window.default_prevented();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                window.listener_for(&state, |state, _, _, _| {
                    state.should_move = false;
                }),
            )
            .on_mouse_move(window.listener_for(
                &state,
                |state, event: &MouseMoveEvent, window, cx| {
                    if event.pressed_button != Some(MouseButton::Left) {
                        state.should_move = false;
                        return;
                    }
                    if state.should_move {
                        state.should_move = false;
                        cx.stop_active_drag(window);
                        window.start_window_move();
                    }
                },
            ))
            .children(self.children);
        bar.style().refine(&self.style);
        bar
    }
}
