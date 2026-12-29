mod activity;
mod app_info;
mod appearance;
mod capture;
mod capture_helpers;
mod dashboard;
mod egress;
mod hero_map;
mod history;
mod hosts;
mod migration;
mod network_settings;
mod network_tools;
mod palette;
mod plugins;
mod policy;
mod profile_editor;
mod requests;
mod rule_management;
mod telemetry;
mod toolbox;
mod yaml_rules;
pub use app_info::{
    RestartForAppUpdate, open_about, open_shortcuts, open_update_check, open_update_dialog,
};
pub use appearance::install_appearance;
pub(crate) use appearance::{apply_theme, apply_theme_preference};
pub use dashboard::{
    dashboard_open, open_dashboard, open_process_dashboard, save_dashboard_placement,
    set_dashboard_external_hooks,
};
pub use palette::install_shortcuts;

use crate::{
    i18n::{Locale, Text, t},
    stores::AppStores,
    tokens::{height, radius, text, typography},
};
use appearance::{
    DragBar, control, process_icon, segment_control, segment_group, segment_tab, sidebar_control,
    status_dot,
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable, TitleBar, WindowExt,
        button::{Button, ButtonCustomVariant, ButtonVariants},
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        notification::Notification,
        resizable::{h_resizable, resizable_panel},
        switch::Switch,
    },
    prelude::FluentBuilder as _,
    *,
};
use network_tools::NetworkTools;
use profile_editor::ProfileEditorView;
use requests::RequestsView;
use rule_management::RulesView;
use std::sync::LazyLock;
use telemetry::rate;
use vela_domain::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Overview,
    Requests,
    History,
    Capture,
    RewriteRules,
    Connectivity,
    Policy,
    Rules,
    Profiles,
    Logs,
    Tools,
    Plugins,
    Settings,
}
impl Page {
    pub const ALL: [Self; 13] = [
        Self::Overview,
        Self::Requests,
        Self::History,
        Self::Capture,
        Self::RewriteRules,
        Self::Connectivity,
        Self::Policy,
        Self::Rules,
        Self::Profiles,
        Self::Logs,
        Self::Tools,
        Self::Plugins,
        Self::Settings,
    ];
    fn section(self) -> Option<Text> {
        match self {
            Self::Overview | Self::Requests | Self::History => Some(Text::SectionAnalysis),
            Self::Capture | Self::RewriteRules | Self::Connectivity => Some(Text::SectionInspect),
            Self::Policy | Self::Rules | Self::Profiles | Self::Logs => Some(Text::SectionRouting),
            Self::Tools | Self::Plugins => Some(Text::SectionUtilities),
            Self::Settings => None,
        }
    }
    fn label(self) -> Text {
        match self {
            Self::Overview => Text::Overview,
            Self::Requests => Text::Requests,
            Self::History => Text::TrafficHistoryTab,
            Self::Capture => Text::CaptureMitm,
            Self::RewriteRules => Text::RewriteRulesPage,
            Self::Plugins => Text::PluginsPage,
            Self::Tools => Text::ToolsPage,
            Self::Connectivity => Text::Connectivity,
            Self::Policy => Text::Policy,
            Self::Rules => Text::Rules,
            Self::Profiles => Text::Profiles,
            Self::Logs => Text::LogsTools,
            Self::Settings => Text::Settings,
        }
    }
    fn icon(self) -> IconName {
        match self {
            Self::Overview => IconName::LayoutDashboard,
            Self::Requests => IconName::ArrowLeftRight,
            Self::History => IconName::Clock,
            Self::Capture => IconName::Bug,
            Self::RewriteRules => IconName::FileCode,
            Self::Plugins => IconName::LayoutGrid,
            Self::Tools => IconName::Command,
            Self::Connectivity => IconName::Radar,
            Self::Policy => IconName::Waypoints,
            Self::Rules => IconName::ListFilter,
            Self::Profiles => IconName::FileSliders,
            Self::Logs => IconName::SquareTerminal,
            Self::Settings => IconName::Settings,
        }
    }
}

pub fn window_options(dashboard: bool, cx: &App) -> WindowOptions {
    let dimensions = if dashboard {
        size(px(1120.), px(720.))
    } else {
        size(px(1280.), px(800.))
    };
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None, dimensions, cx,
        ))),
        window_min_size: Some(if dashboard {
            size(px(760.), px(620.))
        } else {
            size(px(920.), px(620.))
        }),
        titlebar: Some(TitlebarOptions {
            traffic_light_position: Some(point(px(14.), px(16.))),
            ..TitleBar::title_bar_options()
        }),
        ..TitleBar::window_options()
    }
}

fn column() -> Div {
    div().flex().flex_col().gap_3()
}
fn row() -> Div {
    div().flex().items_center().gap_2()
}
fn card(cx: &App) -> Div {
    column()
        .p_4()
        .rounded(radius::CARD)
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().group_box)
        .shadow_xs()
}
fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(text::COMPACT)
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}
fn error_text(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(text::COMPACT)
        .text_color(cx.theme().danger)
        .child(text.into())
}
fn confirm_reset_overrides(
    profile_id: String,
    profile_name: String,
    stores: AppStores,
    editor: Option<Entity<ProfileEditorView>>,
    window: &mut Window,
    cx: &mut App,
) {
    if window.has_active_dialog(cx) {
        return;
    }
    let locale = stores.locale(cx);
    window.open_dialog(cx, move |dialog, _, cx| {
        let stores = stores.clone();
        let profile_id = profile_id.clone();
        let editor = editor.clone();
        dialog
            .w(px(420.))
            .title(t(locale, Text::ResetOverridesTitle))
            .child(
                column()
                    .gap_3()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(profile_name.clone()),
                    )
                    .child(muted(t(locale, Text::ResetOverridesDetail), cx))
                    .child(
                        row()
                            .justify_end()
                            .gap_2()
                            .pt_1()
                            .child(
                                Button::new("cancel-reset-overrides")
                                    .small()
                                    .ghost()
                                    .label(t(locale, Text::Cancel))
                                    .on_click(|_, window, cx| window.close_dialog(cx)),
                            )
                            .child(
                                Button::new("confirm-reset-overrides")
                                    .small()
                                    .danger()
                                    .label(t(locale, Text::ResetOverrides))
                                    .on_click(move |_, window, cx| {
                                        window.close_dialog(cx);
                                        let stores = stores.clone();
                                        let id = profile_id.clone();
                                        let editor = editor.clone();
                                        cx.spawn(async move |cx| {
                                            match stores
                                                .runtime
                                                .reset_profile_overrides(id.clone())
                                                .await
                                            {
                                                Ok(()) => {
                                                    if let Some(editor) = editor {
                                                        editor.update(cx, |view, cx| {
                                                            if view.editing(&id) {
                                                                view.open(id, cx);
                                                            }
                                                        });
                                                    }
                                                }
                                                Err(error) => {
                                                    cx.update(|cx| stores.report_error(error, cx));
                                                }
                                            }
                                        })
                                        .detach();
                                    }),
                            ),
                    ),
            )
    });
}
pub(super) fn tabular_figures() -> FontFeatures {
    static FIGURES: LazyLock<FontFeatures> = LazyLock::new(|| {
        FontFeatures(std::sync::Arc::new(vec![
            ("tnum".into(), 1),
            ("zero".into(), 0),
        ]))
    });
    FIGURES.clone()
}
fn data_text(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .font_family(cx.theme().font_family.clone())
        .font_features(tabular_figures())
        .child(text.into())
}

fn mode_short_label(mode: OutboundMode) -> Text {
    match mode {
        OutboundMode::Rule => Text::RuleMode,
        OutboundMode::Global => Text::Global,
        OutboundMode::Direct => Text::Direct,
    }
}

fn toolbar_pill(
    id: &'static str,
    enabled: bool,
    disabled: bool,
    locale: Locale,
    cx: &App,
) -> Button {
    let typo = typography(locale);
    let theme = cx.theme();
    let tokens = &theme.tokens;
    let (base, hover, pressed, border, foreground) = if enabled {
        (
            &tokens.button_success,
            &tokens.button_success_hover,
            &tokens.button_success_active,
            theme.success.opacity(0.65),
            theme.button_success_foreground,
        )
    } else {
        (
            &tokens.button_secondary,
            &tokens.button_secondary_hover,
            &tokens.button_secondary_active,
            theme.border,
            theme.button_secondary_foreground,
        )
    };
    let mut btn = Button::new(id)
        .xsmall()
        .h(height::TOOLBAR_PILL)
        .px_2p5()
        .text_size(typo.caption)
        .font_weight(FontWeight::MEDIUM)
        .rounded(radius::CONTROL)
        .custom(
            ButtonCustomVariant::new(cx)
                .color(if disabled {
                    base.color.opacity(0.75)
                } else {
                    base.color
                })
                .foreground(if disabled {
                    foreground.opacity(0.72)
                } else {
                    foreground
                })
                .hover(hover.color)
                .active(pressed.color),
        )
        .border_1()
        .border_color(if disabled {
            border.opacity(0.7)
        } else {
            border
        });
    if !disabled {
        btn = btn.bg(base.background);
    }
    btn.disabled(disabled)
}

fn status_pill(
    id: &'static str,
    label: &'static str,
    enabled: bool,
    disabled: bool,
    locale: Locale,
    cx: &App,
) -> Button {
    let typo = typography(locale);
    let theme = cx.theme();
    let dot_color = if enabled {
        theme.success
    } else {
        theme.muted_foreground.opacity(0.45)
    };
    let dot_color = if disabled {
        dot_color.opacity(0.55)
    } else {
        dot_color
    };
    toolbar_pill(id, enabled, disabled, locale, cx)
        .accessibility_label(label)
        .toggled(enabled)
        .child(
            div()
                .size(px(5.5))
                .rounded_full()
                .flex_none()
                .when(enabled, |d| d.bg(dot_color))
                .when(!enabled, |d| d.border_1().border_color(dot_color)),
        )
        .child(div().text_size(typo.caption).child(label))
}

fn bytes(value: u64) -> String {
    if value >= 1 << 30 {
        format!("{:.2} GiB", value as f64 / (1_u64 << 30) as f64)
    } else if value >= 1 << 20 {
        format!("{:.2} MiB", value as f64 / (1_u64 << 20) as f64)
    } else if value >= 1024 {
        format!("{:.1} KiB", value as f64 / 1024.)
    } else {
        format!("{value} B")
    }
}
pub struct MainWindow {
    stores: AppStores,
    collapsed: bool,
    page: Page,
    pages: [Option<Entity<PageView>>; 13],
    content: Entity<PageView>,
    header: Entity<Header>,
    active_requests: usize,
    last_capture_error: Option<String>,
    _subscriptions: Vec<Subscription>,
}
impl MainWindow {
    pub fn new(stores: AppStores, window: &mut Window, cx: &mut Context<Self>) -> Self {
        if let Some(error) = stores.settings.read(cx).snapshot.error.clone() {
            let locale = stores.locale(cx);
            window.push_notification(
                Notification::error(error)
                    .title(t(locale, Text::Error))
                    .placement(Anchor::TopRight)
                    .autohide(true),
                cx,
            );
            stores.clear_error(cx);
        }
        let subscriptions = vec![
            cx.observe_window_activation(window, |_, window, cx| {
                crate::stores::record_window_activation(window, cx);
            }),
            cx.observe_in(&stores.settings, window, |main, settings, window, cx| {
                let error = settings.read(cx).snapshot.error.clone();
                if let Some(error) = error {
                    let locale = main.stores.locale(cx);
                    window.push_notification(
                        Notification::error(error)
                            .title(t(locale, Text::Error))
                            .placement(Anchor::TopRight)
                            .autohide(true),
                        cx,
                    );
                    main.stores.clear_error(cx);
                }
                cx.notify();
            }),
            cx.observe_in(&stores.update, window, |main, _, window, cx| {
                main.maybe_prompt_for_update(window, cx);
                cx.notify();
            }),
            cx.observe_in(&stores.capture, window, |main, capture, window, cx| {
                let err = capture.read(cx).0.last_error.clone();
                if err != main.last_capture_error {
                    main.last_capture_error = err.clone();
                    if let Some(err) = err {
                        let locale = main.stores.locale(cx);
                        window.push_notification(
                            Notification::error(err)
                                .title(t(locale, Text::Error))
                                .placement(Anchor::TopRight)
                                .autohide(true),
                            cx,
                        );
                    }
                }
                cx.notify();
            }),
            cx.observe_in(&stores.bridge, window, |main, bridge, window, cx| {
                let (target, pending_jwt, pending_url, toasts) = bridge.update(cx, |b, _| {
                    (
                        b.pending_page.take(),
                        b.pending_toolbox_jwt.take(),
                        b.pending_toolbox_url.take(),
                        std::mem::take(&mut b.pending_toasts),
                    )
                });
                if let Some(page) = target {
                    main.navigate(page, cx);
                }
                if let Some(token) = pending_jwt {
                    let tools_page = main.page_entity(Page::Tools, cx);
                    if let Some(toolbox) = tools_page.read(cx).toolbox.clone() {
                        toolbox.update(cx, |view, cx| view.open_jwt(token, window, cx));
                    }
                }
                if let Some(value) = pending_url {
                    let tools_page = main.page_entity(Page::Tools, cx);
                    if let Some(toolbox) = tools_page.read(cx).toolbox.clone() {
                        toolbox.update(cx, |view, cx| view.open_url(value, window, cx));
                    }
                }
                let locale = main.stores.locale(cx);
                for toast in toasts {
                    let note = if toast.is_error {
                        Notification::error(toast.message).title(t(locale, Text::Error))
                    } else {
                        Notification::success(toast.message)
                    };
                    window.push_notification(note.placement(Anchor::TopRight).autohide(true), cx);
                }
            }),
            cx.observe(&stores.telemetry, |view, telemetry, cx| {
                let count = telemetry.read(cx).0.active_connections;
                if view.active_requests != count {
                    view.active_requests = count;
                    cx.notify();
                }
            }),
        ];
        let is_mock = stores.settings.read(cx).snapshot.mock;
        let initial_page = if is_mock {
            std::env::var("VELA_MOCK_VIEW")
                .or_else(|_| std::env::var("VELA_MOCK_PAGE"))
                .ok()
                .and_then(|v| match v.trim().to_ascii_lowercase().as_str() {
                    "overview" | "activity" => Some(Page::Overview),
                    "requests" => Some(Page::Requests),
                    "history" => Some(Page::History),
                    "capture" => Some(Page::Capture),
                    "rewrite" | "yaml" | "mock" => Some(Page::RewriteRules),
                    "plugins" | "proto" | "protobuf" => Some(Page::Plugins),
                    "tools" | "toolbox" => Some(Page::Tools),
                    "connectivity" | "probe" => Some(Page::Connectivity),
                    "policy" => Some(Page::Policy),
                    "rules" => Some(Page::Rules),
                    "profiles" => Some(Page::Profiles),
                    "logs" => Some(Page::Logs),
                    "settings" => Some(Page::Settings),
                    _ => None,
                })
                .unwrap_or(Page::Overview)
        } else {
            Page::Overview
        };
        let initial_view = cx.new(|cx| PageView::new(initial_page, stores.clone(), cx));
        let mut pages: [Option<Entity<PageView>>; 13] = Default::default();
        pages[initial_page as usize] = Some(initial_view.clone());
        let main_weak = cx.entity().downgrade();
        let mock_collapsed = is_mock
            && (std::env::var("VELA_MOCK_COLLAPSED").as_deref() == Ok("1")
                || std::env::var("VELA_MOCK_FOCUS").as_deref() == Ok("1"));
        if mock_collapsed {
            stores.set_focus_mode(true, cx);
        }
        let collapsed = mock_collapsed;
        let mut this = Self {
            collapsed,
            page: initial_page,
            pages,
            content: initial_view,
            header: cx.new(|cx| Header::new(stores.clone(), main_weak, cx)),
            active_requests: stores.telemetry.read(cx).0.active_connections,
            last_capture_error: stores.capture.read(cx).0.last_error.clone(),
            stores,
            _subscriptions: subscriptions,
        };
        this.maybe_prompt_for_update(window, cx);
        this
    }

    fn maybe_prompt_for_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self.stores.settings.read(cx).snapshot.clone();
        let mock_auto_prompt =
            settings.mock && std::env::var("VELA_MOCK_AUTO_PROMPT").as_deref() == Ok("1");
        if settings.mock && !mock_auto_prompt {
            return;
        }
        let state = self.stores.update.read(cx).0.clone();
        let release = match state.as_ref() {
            vela_runtime::AppUpdateState::ReadyToInstall { release } => release,
            vela_runtime::AppUpdateState::Available { release } if mock_auto_prompt => release,
            _ => return,
        };
        if settings.desktop.is_version_skipped(&release.version) {
            return;
        }
        let already_prompted = self
            .stores
            .bridge
            .read(cx)
            .prompted_update_version
            .as_deref()
            == Some(release.version.as_str());
        if already_prompted {
            return;
        }
        let version = release.version.clone();
        self.stores.bridge.update(cx, |bridge, _| {
            bridge.prompted_update_version = Some(version);
        });
        window.defer(cx, |window, cx| {
            open_update_dialog(window, cx);
        });
    }

    fn page_entity(&mut self, page: Page, cx: &mut Context<Self>) -> Entity<PageView> {
        let slot = &mut self.pages[page as usize];
        if let Some(existing) = slot {
            return existing.clone();
        }
        let created = cx.new(|cx| PageView::new(page, self.stores.clone(), cx));
        *slot = Some(created.clone());
        created
    }

    pub fn navigate(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page != page {
            self.stores.clear_error(cx);
        }
        self.page = page;
        self.content = self.page_entity(page, cx);
        cx.notify();
    }

    pub fn open_connectivity_tool(&mut self, cx: &mut Context<Self>) {
        self.navigate(Page::Connectivity, cx);
    }

    pub fn page(&self) -> Page {
        self.page
    }

    pub fn review_subscription(
        &mut self,
        source: String,
        origin: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let profiles = self.page_entity(Page::Profiles, cx);
        profiles.update(cx, |view, cx| {
            view.subscription = Some(SubscriptionDraft {
                source,
                origin,
                name,
            });
            cx.notify();
        });
        self.navigate(Page::Profiles, cx);
    }

    fn save_profile(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Profiles
            && let Some(profiles) = &self.pages[Page::Profiles as usize]
            && let Some(editor) = profiles.read(cx).profile_editor.clone()
        {
            editor.update(cx, |editor, cx| editor.save(cx));
        }
        if self.page == Page::Logs
            && let Some(tools) = self.content.read(cx).network_tools.clone()
        {
            tools.update(cx, |tools, cx| tools.save_hosts(cx));
        }
    }

    /// Exercised by the optional native smoke run after the first frame.
    pub fn smoke_step(&mut self, step: usize, cx: &mut Context<Self>) {
        if let Some(page) = Page::ALL.get(step) {
            self.navigate(*page, cx);
        }
        self.collapsed = step % 2 == 1;
        cx.notify();
    }
}
impl Render for MainWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let state = &self.stores.settings.read(cx).snapshot;
        let mut sidebar = column()
            .w(px(if self.collapsed { 88. } else { 220. }))
            .h_full()
            .flex_shrink_0()
            .gap_1()
            .px_2p5()
            .pb_3()
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .bg(cx.theme().sidebar)
            .child(
                DragBar::new("main-sidebar-drag")
                    .w_full()
                    .h(px(46.))
                    .flex_none(),
            );
        let capture_running = self.stores.capture.read(cx).0.running;
        let update_state = self.stores.update.read(cx).0.clone();
        let plugins_snap = self.stores.settings.read(cx).snapshot.plugins.clone();
        let routing_enabled = plugins_snap.is_enabled(vela_domain::PLUGIN_ROUTING);
        let diagnostics_enabled = plugins_snap.is_enabled(vela_domain::PLUGIN_DIAGNOSTICS);
        let yaml_rules_enabled = plugins_snap.is_enabled(vela_domain::PLUGIN_YAML_RULES);
        let toolbox_enabled = plugins_snap.is_enabled(vela_domain::PLUGIN_TOOLBOX);
        let mut current_section: Option<Text> = None;
        let mut rendered_section = false;
        let mut emit_section = |sidebar: Div, section: Text| -> Div {
            if current_section == Some(section) {
                return sidebar;
            }
            let first = !rendered_section;
            current_section = Some(section);
            rendered_section = true;
            if self.collapsed {
                if first {
                    sidebar
                } else {
                    sidebar.child(
                        div()
                            .w_full()
                            .h(px(1.))
                            .my_1()
                            .bg(cx.theme().sidebar_border),
                    )
                }
            } else {
                let typo = typography(locale);
                sidebar.child(
                    div()
                        .px_3()
                        .pt(px(if first { 2. } else { 8. }))
                        .pb(px(2.))
                        .text_size(typo.badge)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(cx.theme().muted_foreground.opacity(0.8))
                        .child(t(locale, section).to_uppercase()),
                )
            }
        };

        let typo = typography(locale);
        let mut dashboard = Button::new("dashboard")
            .custom(sidebar_control(cx, false))
            .h(if self.collapsed {
                px(38.)
            } else {
                height::NAV_ITEM
            })
            .rounded(radius::PANEL)
            .text_size(typo.body)
            .w_full()
            .tooltip(t(locale, Text::Dashboard))
            .on_click(|_, _, cx| open_dashboard(cx));
        if self.collapsed {
            dashboard = dashboard
                .accessibility_label(t(locale, Text::Dashboard))
                .child(Icon::new(IconName::Gauge).size(px(20.)));
        } else {
            dashboard = dashboard
                .accessibility_label(t(locale, Text::Dashboard))
                .icon(IconName::Gauge)
                .child(
                    div()
                        .min_w_0()
                        .whitespace_nowrap()
                        .truncate()
                        .text_size(typo.body)
                        .child(t(locale, Text::Dashboard)),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .w(px(24.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(IconName::ArrowUpRight)
                                .xsmall()
                                .text_color(cx.theme().muted_foreground),
                        ),
                );
        }
        let mut dashboard = Some(dashboard);

        for (index, page) in Page::ALL.into_iter().enumerate() {
            if !routing_enabled && matches!(page, Page::Policy | Page::Rules | Page::Profiles) {
                continue;
            }
            if !diagnostics_enabled && page == Page::Connectivity {
                continue;
            }
            if !yaml_rules_enabled && page == Page::RewriteRules {
                continue;
            }
            if !toolbox_enabled && page == Page::Tools {
                continue;
            }
            if let Some(section) = page.section() {
                sidebar = emit_section(sidebar, section);
            }
            if page == Page::Settings {
                if let Some(monitor) = dashboard.take() {
                    sidebar = emit_section(sidebar, Text::SectionUtilities);
                    sidebar = sidebar.child(monitor);
                }
                sidebar = sidebar.child(div().flex_1());
            }
            let selected = self.page == page;
            let sidebar_update_skipped = update_state
                .release()
                .is_some_and(|release| state.desktop.is_version_skipped(&release.version));
            let effective_sidebar_update = if sidebar_update_skipped {
                &vela_runtime::AppUpdateState::Idle
            } else {
                update_state.as_ref()
            };
            let tooltip_text = if page == Page::Settings {
                app_info::update_tooltip_text(effective_sidebar_update, locale)
                    .unwrap_or_else(|| t(locale, page.label()).to_owned())
            } else {
                t(locale, page.label()).to_owned()
            };
            let mut button = Button::new(("nav", index))
                .custom(sidebar_control(cx, selected))
                .h(if self.collapsed {
                    px(38.)
                } else {
                    height::NAV_ITEM
                })
                .w_full()
                .rounded(radius::PANEL)
                .text_size(typo.body)
                .selected(selected)
                .tooltip(tooltip_text);
            if self.collapsed {
                button = button.accessibility_label(t(locale, page.label())).child(
                    if page == Page::Settings {
                        app_info::sidebar_collapsed_settings_icon(effective_sidebar_update, cx)
                    } else {
                        Icon::new(page.icon()).size(px(20.)).into_any_element()
                    },
                );
            } else {
                button = button
                    .accessibility_label(t(locale, page.label()))
                    .icon(page.icon())
                    .child(
                        div()
                            .min_w_0()
                            .whitespace_nowrap()
                            .truncate()
                            .text_size(typo.body)
                            .child(t(locale, page.label())),
                    )
                    .child(div().flex_1())
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    });
                if page == Page::Requests && self.active_requests > 0 {
                    button = button.child(
                        data_text(self.active_requests.to_string(), cx)
                            .min_w(px(24.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .px_1()
                            .py_0p5()
                            .rounded(radius::BADGE)
                            .text_size(text::CAPTION)
                            .bg(if selected {
                                cx.theme().sidebar_accent_foreground.opacity(0.22)
                            } else {
                                cx.theme().group_box
                            })
                            .text_color(if selected {
                                cx.theme().sidebar_accent_foreground
                            } else {
                                cx.theme().foreground
                            }),
                    );
                }
                if page == Page::Capture && capture_running {
                    button = button.child(
                        div()
                            .w(px(24.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(div().size(px(7.)).rounded_full().bg(cx.theme().success)),
                    );
                }
                if page == Page::RewriteRules {
                    let active_packs = self
                        .stores
                        .capture
                        .read(cx)
                        .0
                        .rule_packs
                        .iter()
                        .filter(|p| p.enabled)
                        .count();
                    if active_packs > 0 {
                        button = button.child(
                            data_text(active_packs.to_string(), cx)
                                .min_w(px(24.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .px_1()
                                .py_0p5()
                                .rounded(radius::BADGE)
                                .text_size(text::CAPTION)
                                .bg(if selected {
                                    cx.theme().sidebar_accent_foreground.opacity(0.22)
                                } else {
                                    cx.theme().group_box
                                })
                                .text_color(if selected {
                                    cx.theme().sidebar_accent_foreground
                                } else {
                                    cx.theme().foreground
                                }),
                        );
                    }
                }
                if page == Page::Settings
                    && let Some(indicator) =
                        app_info::sidebar_update_indicator(effective_sidebar_update, locale, cx)
                {
                    button = button.child(indicator);
                }
            }
            sidebar = sidebar
                .child(button.on_click(cx.listener(move |this, _, _, cx| this.navigate(page, cx))));
        }
        let status = t(
            locale,
            if state.connected {
                Text::Connected
            } else {
                Text::Disconnected
            },
        );
        sidebar = sidebar.child(
            row()
                .w_full()
                .h(px(32.))
                .border_t_1()
                .border_color(cx.theme().sidebar_border)
                .mt_1()
                .pt_2()
                .when(self.collapsed, |view| {
                    view.justify_center().child(status_dot(state.connected, cx))
                })
                .when(!self.collapsed, |view| {
                    view.px_3()
                        .gap_2()
                        .child(
                            div()
                                .w(px(16.))
                                .h(px(16.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(status_dot(state.connected, cx)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(text::COMPACT)
                                .text_color(cx.theme().muted_foreground)
                                .child(status),
                        )
                }),
        );
        row()
            .size_full()
            .items_start()
            .gap_0()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(sidebar)
            .child(
                column()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .gap_0()
                    .child(self.header.clone())
                    .child(self.content.clone()),
            )
    }
}

struct Header {
    stores: AppStores,
    main: WeakEntity<MainWindow>,
    _subscriptions: Vec<Subscription>,
}
impl Header {
    fn new(stores: AppStores, main: WeakEntity<MainWindow>, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
            cx.observe(&stores.update, |_, _, cx| cx.notify()),
            cx.observe(&stores.profiles, |_, _, cx| cx.notify()),
            cx.observe(&stores.capture, |_, _, cx| cx.notify()),
            cx.observe(&stores.bridge, |_, _, cx| cx.notify()),
        ];
        Self {
            stores,
            main,
            _subscriptions: subscriptions,
        }
    }
}
impl Render for Header {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let typo = typography(locale);
        let settings = self.stores.settings.read(cx).snapshot.clone();
        let profiles = self.stores.profiles.read(cx).0.clone();
        let profile = profiles
            .profiles
            .iter()
            .find(|p| Some(&p.id) == profiles.selected.as_ref())
            .map(|p| p.name.clone())
            .unwrap_or_else(|| t(locale, Text::NoProfile).into());
        let profile_stores = self.stores.clone();
        let profile_menu = Button::new("profile-switcher")
            .xsmall()
            .ghost()
            .h(height::TOOLBAR_PILL)
            .px_2()
            .rounded(radius::CONTROL)
            .text_size(typo.caption)
            .font_weight(FontWeight::MEDIUM)
            .max_w(px(200.))
            .overflow_hidden()
            .icon(IconName::FileSliders)
            .child(div().text_size(typo.caption).truncate().child(profile))
            .child(Icon::new(IconName::ChevronDown).xsmall())
            .disabled(settings.busy || profiles.profiles.is_empty())
            .dropdown_menu(move |menu, _, _| {
                profiles.profiles.iter().fold(menu, |menu, profile| {
                    let stores = profile_stores.clone();
                    let id = profile.id.clone();
                    let selected = profiles.selected.as_ref() == Some(&profile.id);
                    menu.item(
                        PopupMenuItem::new(profile.name.clone())
                            .checked(selected)
                            .disabled(selected)
                            .on_click(move |_, _, cx| {
                                stores.send(AppCommand::ActivateProfile { id: id.clone() }, cx)
                            }),
                    )
                })
            });
        let current_mode = settings.mode;
        let mode_disabled = !settings.connected || settings.busy;
        let theme = cx.theme();
        let active_dot_color = match current_mode {
            OutboundMode::Rule => theme.chart_1,
            OutboundMode::Global => theme.chart_4,
            OutboundMode::Direct => theme.success,
        };
        let mode_stores = self.stores.clone();
        let mode_switcher =
            toolbar_pill("outbound-mode-switcher", false, mode_disabled, locale, cx)
                .accessibility_label(t(locale, mode_short_label(current_mode)))
                .child(
                    div()
                        .size(px(6.))
                        .rounded_full()
                        .bg(if mode_disabled {
                            active_dot_color.opacity(0.45)
                        } else {
                            active_dot_color
                        })
                        .flex_none(),
                )
                .child(
                    div()
                        .text_size(typo.caption)
                        .child(t(locale, mode_short_label(current_mode))),
                )
                .child(
                    Icon::new(IconName::ChevronDown)
                        .xsmall()
                        .text_color(theme.muted_foreground),
                )
                .dropdown_menu(move |menu, _, _| {
                    [
                        OutboundMode::Rule,
                        OutboundMode::Global,
                        OutboundMode::Direct,
                    ]
                    .into_iter()
                    .fold(menu, |menu, mode| {
                        let stores = mode_stores.clone();
                        let selected = mode == current_mode;
                        menu.item(
                            PopupMenuItem::new(t(locale, mode_short_label(mode)))
                                .checked(selected)
                                .disabled(selected)
                                .on_click(move |_, _, cx| {
                                    stores.send(AppCommand::SetMode(mode), cx)
                                }),
                        )
                    })
                });
        let system_proxy = settings.system_proxy;
        let sysproxy_disabled = settings.busy || (!settings.connected && !system_proxy);
        let tun = settings.tun;
        let can_toggle_tun = settings.can_toggle_tun();
        let capture_snap = self.stores.capture.read(cx).0.clone();
        let capture_enabled = capture_snap.config.enabled;
        let capture_cfg = capture_snap.config.clone();
        let focus_mode = self.stores.focus_mode(cx);
        let focus_stores = self.stores.clone();
        let proxy_stores = self.stores.clone();
        let tun_stores = self.stores.clone();
        let capture_stores = self.stores.clone();
        let main_toggle = self.main.clone();
        DragBar::new("main-header-drag")
            .w_full()
            .h(px(44.))
            .flex_none()
            .px_3()
            .gap_1p5()
            .bg(cx.theme().background)
            .child(
                Button::new("sidebar-toggle")
                    .ghost()
                    .small()
                    .h(px(28.))
                    .rounded(radius::CONTROL)
                    .icon(IconName::PanelLeft)
                    .tooltip(if focus_mode {
                        t(locale, Text::ExpandSidebar)
                    } else {
                        t(locale, Text::FocusMode)
                    })
                    .on_click(move |_, _, cx| {
                        let _ = main_toggle.update(cx, |main, cx| {
                            let next = !main.collapsed;
                            main.collapsed = next;
                            focus_stores.set_focus_mode(next, cx);
                            cx.notify();
                        });
                    }),
            )
            .child(profile_menu)
            .child(
                Button::new("command-palette")
                    .ghost()
                    .small()
                    .h(px(28.))
                    .rounded(radius::CONTROL)
                    .icon(IconName::Search)
                    .tooltip(t(locale, Text::CommandPalette))
                    .on_click(|_, window, cx| palette::open(window, cx)),
            )
            .child(div().flex_1())
            .child(mode_switcher)
            .child(div().w(px(1.)).h(px(14.)).bg(cx.theme().border))
            .child(
                status_pill(
                    "sysproxy",
                    t(locale, Text::SystemProxy),
                    system_proxy,
                    sysproxy_disabled,
                    locale,
                    cx,
                )
                .on_click(move |_, _, cx| {
                    proxy_stores.send(AppCommand::SetSystemProxy(!system_proxy), cx)
                }),
            )
            .child(
                status_pill(
                    "tun",
                    t(locale, Text::Tun),
                    tun,
                    !can_toggle_tun,
                    locale,
                    cx,
                )
                .on_click(move |_, _, cx| tun_stores.send(AppCommand::SetTun(!tun), cx)),
            )
            .child(
                status_pill(
                    "header-capture",
                    t(locale, Text::CaptureProxy),
                    capture_enabled,
                    false,
                    locale,
                    cx,
                )
                .on_click(move |_, _, cx| {
                    let mut next = capture_cfg.clone();
                    next.enabled = !capture_enabled;
                    capture_stores.update_capture_config(next, cx);
                }),
            )
    }
}

struct PageView {
    page: Page,
    stores: AppStores,
    activity: Option<Entity<activity::ActivityView>>,
    requests: Option<Entity<RequestsView>>,
    history: Option<Entity<history::HistoryView>>,
    capture: Option<Entity<capture::CaptureView>>,
    yaml_rules: Option<Entity<yaml_rules::YamlRulesView>>,
    plugins: Option<Entity<plugins::PluginsView>>,
    toolbox: Option<Entity<toolbox::ToolboxView>>,
    connectivity: Option<Entity<egress::EgressView>>,
    rules: Option<Entity<RulesView>>,
    policy: Option<Entity<policy::PolicyView>>,
    profile_editor: Option<Entity<ProfileEditorView>>,
    network_tools: Option<Entity<NetworkTools>>,
    network_settings: Option<Entity<network_settings::NetworkSettingsView>>,
    migration: Option<Entity<migration::MigrationView>>,
    subscription: Option<SubscriptionDraft>,
    profile_inputs: Option<(Entity<InputState>, Entity<InputState>)>,
    profile_input_locale: Option<Locale>,
    module_input: Option<Entity<InputState>>,
    profile_rename: Option<(String, Entity<InputState>)>,
    _subscriptions: Vec<Subscription>,
}

struct SubscriptionDraft {
    source: String,
    origin: String,
    name: String,
}

impl PageView {
    fn new(page: Page, stores: AppStores, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = vec![cx.observe(&stores.settings, |_, _, cx| cx.notify())];
        match page {
            Page::Overview => {
                subscriptions.push(cx.observe(&stores.profiles, |_, _, cx| cx.notify()))
            }
            Page::Profiles => {
                subscriptions.push(cx.observe(&stores.profiles, |_, _, cx| cx.notify()))
            }
            Page::Settings => {
                subscriptions.push(cx.observe(&stores.update, |_, _, cx| cx.notify()))
            }
            _ => {}
        }
        Self {
            page,
            activity: (page == Page::Overview)
                .then(|| cx.new(|cx| activity::ActivityView::new(stores.clone(), cx))),
            requests: (page == Page::Requests)
                .then(|| cx.new(|cx| RequestsView::new(stores.clone(), cx))),
            history: (page == Page::History)
                .then(|| cx.new(|cx| history::HistoryView::new(stores.clone(), cx))),
            capture: (page == Page::Capture)
                .then(|| cx.new(|cx| capture::CaptureView::new(stores.clone(), false, cx))),
            yaml_rules: (page == Page::RewriteRules)
                .then(|| cx.new(|cx| yaml_rules::YamlRulesView::new(stores.clone(), cx))),
            plugins: (page == Page::Plugins)
                .then(|| cx.new(|cx| plugins::PluginsView::new(stores.clone(), cx))),
            toolbox: (page == Page::Tools)
                .then(|| cx.new(|cx| toolbox::ToolboxView::new(stores.clone(), cx))),
            connectivity: (page == Page::Connectivity)
                .then(|| cx.new(|cx| egress::EgressView::full(stores.clone(), cx))),
            rules: (page == Page::Rules).then(|| cx.new(|cx| RulesView::new(stores.clone(), cx))),
            policy: (page == Page::Policy)
                .then(|| cx.new(|cx| policy::PolicyView::new(stores.clone(), cx))),
            profile_editor: (page == Page::Profiles)
                .then(|| cx.new(|cx| ProfileEditorView::new(stores.clone(), cx))),
            network_tools: (page == Page::Logs)
                .then(|| cx.new(|cx| NetworkTools::new(stores.clone(), cx))),
            network_settings: (page == Page::Settings).then(|| {
                cx.new(|cx| network_settings::NetworkSettingsView::new(stores.clone(), cx))
            }),
            migration: (page == Page::Settings)
                .then(|| cx.new(|cx| migration::MigrationView::new(stores.clone(), cx))),
            stores,
            subscription: None,
            profile_inputs: None,
            profile_input_locale: None,
            module_input: None,
            profile_rename: None,
            _subscriptions: subscriptions,
        }
    }

    fn subscription_review(
        &self,
        draft: &SubscriptionDraft,
        state: &SettingsSnapshot,
        locale: Locale,
        cx: &mut Context<Self>,
    ) -> Div {
        card(cx)
            .gap_2()
            .p_3()
            .border_color(cx.theme().primary)
            .child(
                row().child(Icon::new(IconName::Link).small()).child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t(locale, Text::ReviewSubscription)),
                ),
            )
            .when(!draft.name.is_empty(), |card| {
                card.child(div().truncate().child(draft.name.clone()))
            })
            .child(data_text(draft.origin.clone(), cx).truncate())
            .child(muted(t(locale, Text::ReviewSubscriptionHint), cx))
            .child(
                row()
                    .child(
                        Button::new("approve-subscription-link")
                            .small()
                            .primary()
                            .label(t(locale, Text::ImportSubscription))
                            .disabled(state.mock || state.busy)
                            .on_click(cx.listener(|view, _, _, cx| {
                                if let Some(draft) = view.subscription.take() {
                                    view.stores.send(
                                        AppCommand::ImportProfile {
                                            source: draft.source,
                                            name: draft.name,
                                        },
                                        cx,
                                    );
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("dismiss-subscription-link")
                            .small()
                            .ghost()
                            .label(t(locale, Text::Cancel))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.subscription = None;
                                cx.notify();
                            })),
                    ),
            )
    }
}
impl Render for PageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let state = self.stores.settings.read(cx).snapshot.clone();
        let heading = row()
            .flex_none()
            .gap_2()
            .justify_between()
            .child(
                div()
                    .text_size(text::PAGE_TITLE)
                    .font_weight(FontWeight::BOLD)
                    .child(t(locale, self.page.label())),
            )
            .when(state.mock, |heading| {
                heading.child(
                    div()
                        .px_2p5()
                        .py_1()
                        .rounded(radius::CONTROL)
                        .bg(cx.theme().accent)
                        .text_size(text::COMPACT)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(cx.theme().accent_foreground)
                        .child(t(locale, Text::DemoNotice)),
                )
            });
        let is_workspace = matches!(
            self.page,
            Page::Capture | Page::RewriteRules | Page::Plugins | Page::Tools
        );
        let is_overview = self.page == Page::Overview;
        let mut content = column()
            .id("page-content")
            .flex_1()
            .min_w_0()
            .h_full()
            .gap(if is_workspace { px(10.) } else { px(14.) })
            .px(if is_workspace {
                px(16.)
            } else if is_overview {
                px(20.)
            } else {
                px(24.)
            })
            .py(if is_workspace || is_overview {
                px(12.)
            } else {
                px(20.)
            })
            .overflow_hidden()
            .when(!is_overview, |col| col.child(heading));
        if !state.mock && !state.connected {
            content = content.child(
                row()
                    .flex_none()
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(cx.theme().warning.opacity(0.45))
                    .bg(cx.theme().warning.opacity(0.12))
                    .child(
                        Icon::new(IconName::CircleAlert)
                            .small()
                            .text_color(cx.theme().warning),
                    )
                    .child(
                        div()
                            .text_size(crate::tokens::text::BODY)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().foreground)
                            .child(t(locale, Text::Waiting)),
                    ),
            );
        }
        if state.busy {
            content = content.child(muted(t(locale, Text::Working), cx));
        }
        if !state.core_warnings.is_empty() {
            let dismiss_stores = self.stores.clone();
            let count = state.core_warnings.len();
            let preview_lines: Vec<AnyElement> = state
                .core_warnings
                .iter()
                .take(3)
                .map(|w| {
                    let prefix = w
                        .subject_name
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .or_else(|| (!w.path.trim().is_empty()).then_some(w.path.trim()));
                    let label = if let Some(prefix) = prefix {
                        if w.message.starts_with(prefix) {
                            w.message.clone()
                        } else {
                            format!("{prefix}: {}", w.message)
                        }
                    } else {
                        w.message.clone()
                    };
                    div()
                        .text_size(text::BADGE)
                        .text_color(cx.theme().muted_foreground)
                        .truncate()
                        .child(div().text_size(text::BADGE).child(label))
                        .into_any_element()
                })
                .collect();
            content = content.child(
                row()
                    .flex_none()
                    .w_full()
                    .items_start()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(cx.theme().warning.opacity(0.45))
                    .bg(cx.theme().warning.opacity(0.10))
                    .child(
                        row()
                            .flex_1()
                            .min_w_0()
                            .items_start()
                            .gap_2()
                            .child(
                                Icon::new(IconName::CircleAlert)
                                    .small()
                                    .mt(px(2.))
                                    .text_color(cx.theme().warning),
                            )
                            .child(
                                column()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(text::COMPACT)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(cx.theme().foreground)
                                            .child(format!(
                                                "{count} {}",
                                                t(locale, Text::CoreWarningsTitle)
                                            )),
                                    )
                                    .children(preview_lines),
                            ),
                    )
                    .child(
                        Button::new("dismiss-core-warnings")
                            .xsmall()
                            .ghost()
                            .icon(IconName::CircleX)
                            .on_click(move |_, _, cx| {
                                dismiss_stores.send(AppCommand::DismissCoreWarnings, cx)
                            }),
                    ),
            );
        }
        if self.page == Page::Settings {
            content = content.overflow_y_scroll();
        }
        match self.page {
            Page::Overview => content = content.children(self.activity.clone()),
            Page::Policy => content = content.children(self.policy.clone()),
            Page::Requests => content = content.children(self.requests.clone()),
            Page::History => content = content.children(self.history.clone()),
            Page::Capture => content = content.children(self.capture.clone()),
            Page::RewriteRules => content = content.children(self.yaml_rules.clone()),
            Page::Plugins => content = content.children(self.plugins.clone()),
            Page::Tools => content = content.children(self.toolbox.clone()),
            Page::Connectivity => content = content.children(self.connectivity.clone()),
            Page::Rules => content = content.children(self.rules.clone()),
            Page::Profiles => {
                let Some(editor) = self.profile_editor.clone() else {
                    return content.into_any_element();
                };
                if let Some(draft) = &self.subscription {
                    content = content.child(self.subscription_review(draft, &state, locale, cx));
                }
                let mut list = column()
                    .id("profile-list")
                    .size_full()
                    .min_h_0()
                    .overflow_y_scroll()
                    .gap_2()
                    .pr_2();
                let (name, source) = if let Some(inputs) = &self.profile_inputs {
                    inputs.clone()
                } else {
                    let name = cx.new(|cx| InputState::new(window, cx));
                    let source = cx.new(|cx| InputState::new(window, cx));
                    self._subscriptions.push(cx.subscribe(
                        &source,
                        |_, _, event: &InputEvent, cx| {
                            if matches!(event, InputEvent::Change) {
                                cx.notify();
                            }
                        },
                    ));
                    self.profile_inputs = Some((name.clone(), source.clone()));
                    (name, source)
                };
                if self.profile_input_locale != Some(locale) {
                    name.update(cx, |input, cx| {
                        input.set_placeholder(t(locale, Text::ProfileNamePlaceholder), window, cx);
                    });
                    source.update(cx, |input, cx| {
                        input.set_placeholder(
                            t(locale, Text::ProfileSourcePlaceholder),
                            window,
                            cx,
                        );
                    });
                    self.profile_input_locale = Some(locale);
                }
                let have_source = !source.read(cx).value().trim().is_empty();
                let stores = self.stores.clone();
                let local = self.stores.clone();
                list = list.child(
                    card(cx)
                        .gap_2()
                        .p_2()
                        .child(Input::new(&source).small())
                        .child(Input::new(&name).small())
                        .child(
                            row()
                                .justify_between()
                                .child(
                                    Button::new("import")
                                        .small()
                                        .icon(IconName::Import)
                                        .label(t(locale, Text::Import))
                                        .disabled(state.mock || state.busy || !have_source)
                                        .on_click(move |_, _, cx| {
                                            stores.send(
                                                AppCommand::ImportProfile {
                                                    name: name.read(cx).value().trim().to_string(),
                                                    source: source
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string(),
                                                },
                                                cx,
                                            )
                                        }),
                                )
                                .child(
                                    Button::new("browse-profile")
                                        .small()
                                        .outline()
                                        .icon(IconName::Download)
                                        .label(t(locale, Text::ImportFile))
                                        .tooltip(t(locale, Text::BrowseFile))
                                        .accessibility_label(t(locale, Text::ImportFile))
                                        .disabled(state.mock || state.busy)
                                        .on_click(move |_, _, cx| {
                                            let path = migration::choose_path(
                                                false,
                                                Text::BrowseFile,
                                                locale,
                                                cx,
                                            );
                                            let local = local.clone();
                                            cx.spawn(async move |cx| match path.await {
                                                Ok(Some(path)) => {
                                                    let name = path
                                                        .file_stem()
                                                        .map(|name| {
                                                            name.to_string_lossy().into_owned()
                                                        })
                                                        .unwrap_or_default();
                                                    cx.update(|cx| {
                                                        local.send(
                                                            AppCommand::ImportProfile {
                                                                name,
                                                                source: path
                                                                    .to_string_lossy()
                                                                    .into_owned(),
                                                            },
                                                            cx,
                                                        )
                                                    });
                                                }
                                                Ok(None) => {}
                                                Err(error) => {
                                                    cx.update(|cx| local.report_error(error, cx))
                                                }
                                            })
                                            .detach();
                                        }),
                                ),
                        ),
                );
                let profiles = self.stores.profiles.read(cx).0.clone();
                for (index, profile) in profiles.profiles.iter().enumerate() {
                    let selected = profiles.selected.as_ref() == Some(&profile.id);
                    let stores = self.stores.clone();
                    let id = profile.id.clone();
                    let editing = editor.read(cx).editing(&profile.id);
                    let focus_editor = editor.clone();
                    let edit_id = profile.id.clone();
                    let mut profile_card = card(cx)
                        .p_3()
                        .gap_2()
                        .when(editing, |card| card.border_color(cx.theme().primary))
                        .child(
                            row()
                                .child(
                                    Button::new(("profile-edit", index))
                                        .ghost()
                                        .text_size(crate::tokens::text::SECTION)
                                        .font_weight(FontWeight::MEDIUM)
                                        .overflow_hidden()
                                        .icon(IconName::FileText)
                                        .label(profile.name.clone())
                                        .tooltip(t(locale, Text::EditProfile))
                                        .selected(editing)
                                        .min_w_0()
                                        .flex_1()
                                        .child(div().flex_1())
                                        .on_click(move |_, _, cx| {
                                            focus_editor.update(cx, |view, cx| {
                                                view.open(edit_id.clone(), cx)
                                            });
                                        }),
                                )
                                .child(
                                    Button::new(("activate", index))
                                        .small()
                                        .ghost()
                                        .icon(if selected {
                                            IconName::CircleCheck
                                        } else {
                                            IconName::Play
                                        })
                                        .tooltip(t(
                                            locale,
                                            if selected {
                                                Text::Active
                                            } else {
                                                Text::Activate
                                            },
                                        ))
                                        .accessibility_label(t(
                                            locale,
                                            if selected {
                                                Text::Active
                                            } else {
                                                Text::Activate
                                            },
                                        ))
                                        .selected(selected)
                                        .disabled(state.mock || state.busy || selected)
                                        .on_click(move |_, _, cx| {
                                            stores.send(
                                                AppCommand::ActivateProfile { id: id.clone() },
                                                cx,
                                            )
                                        }),
                                ),
                        );
                    profile_card = profile_card.child(
                        muted(profile.source.clone(), cx)
                            .text_size(crate::tokens::text::COMPACT)
                            .truncate(),
                    );
                    if let Some(usage) = &profile.subscription {
                        profile_card = profile_card.child(
                            row()
                                .child(
                                    muted(t(locale, Text::Usage), cx)
                                        .text_size(crate::tokens::text::COMPACT),
                                )
                                .child(
                                    data_text(
                                        format!(
                                            "{} / {}",
                                            bytes(usage.upload.saturating_add(usage.download)),
                                            usage.total.map_or("—".into(), bytes)
                                        ),
                                        cx,
                                    )
                                    .text_size(crate::tokens::text::BODY),
                                ),
                        );
                    }
                    let stores = self.stores.clone();
                    let export_stores = self.stores.clone();
                    let reset_stores = self.stores.clone();
                    let reset_editor = editor.clone();
                    let export_id = profile.id.clone();
                    let export_name = profile.name.clone();
                    let reset_id = profile.id.clone();
                    let reset_name = profile.name.clone();
                    let refresh_id = profile.id.clone();
                    let remove_id = profile.id.clone();
                    let rename_id = profile.id.clone();
                    let profile_name = profile.name.clone();
                    let mut actions = row()
                        .gap_1()
                        .child(
                            Button::new(("rename", index))
                                .ghost()
                                .small()
                                .icon(IconName::Pencil)
                                .tooltip(t(locale, Text::Rename))
                                .accessibility_label(t(locale, Text::Rename))
                                .disabled(state.mock || state.busy)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let input = cx.new(|cx| {
                                        InputState::new(window, cx)
                                            .default_value(profile_name.clone())
                                    });
                                    this.profile_rename = Some((rename_id.clone(), input));
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new(("export-profile", index))
                                .ghost()
                                .small()
                                .icon(IconName::Upload)
                                .tooltip(t(locale, Text::ExportProfile))
                                .accessibility_label(t(locale, Text::ExportProfile))
                                .disabled(state.busy)
                                .on_click(move |_, _, cx| {
                                    let safe: String = export_name
                                        .chars()
                                        .map(|ch| {
                                            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'
                                            {
                                                ch
                                            } else {
                                                '-'
                                            }
                                        })
                                        .collect();
                                    let suggested = format!(
                                        "{}.yaml",
                                        if safe.trim_matches('-').is_empty() {
                                            "vela-profile"
                                        } else {
                                            safe.trim_matches('-')
                                        }
                                    );
                                    let dest = cx.prompt_for_new_path(
                                        std::path::Path::new("."),
                                        Some(&suggested),
                                    );
                                    let stores = export_stores.clone();
                                    let id = export_id.clone();
                                    cx.spawn(async move |cx| {
                                        if let Ok(Ok(Some(path))) = dest.await
                                            && let Err(error) =
                                                stores.runtime.export_profile(id, path).await
                                        {
                                            cx.update(|cx| stores.report_error(error, cx));
                                        }
                                    })
                                    .detach();
                                }),
                        )
                        .child(
                            Button::new(("reset-overrides", index))
                                .ghost()
                                .small()
                                .icon(IconName::RotateCw)
                                .tooltip(t(locale, Text::ResetOverrides))
                                .accessibility_label(t(locale, Text::ResetOverrides))
                                .disabled(state.busy)
                                .on_click(move |_, window, cx| {
                                    confirm_reset_overrides(
                                        reset_id.clone(),
                                        reset_name.clone(),
                                        reset_stores.clone(),
                                        Some(reset_editor.clone()),
                                        window,
                                        cx,
                                    );
                                }),
                        );
                    if profile.refreshable {
                        let stores = stores.clone();
                        actions = actions.child(
                            Button::new(("refresh-profile", index))
                                .ghost()
                                .small()
                                .icon(IconName::RefreshCw)
                                .tooltip(t(locale, Text::Refresh))
                                .accessibility_label(t(locale, Text::Refresh))
                                .disabled(state.busy)
                                .on_click(move |_, _, cx| {
                                    stores.send(
                                        AppCommand::RefreshProfile {
                                            id: refresh_id.clone(),
                                        },
                                        cx,
                                    )
                                }),
                        );
                    }
                    if !selected && !state.mock {
                        actions = actions.child(
                            Button::new(("remove-profile", index))
                                .ghost()
                                .small()
                                .icon(IconName::Trash)
                                .tooltip(t(locale, Text::Remove))
                                .accessibility_label(t(locale, Text::Remove))
                                .disabled(state.busy)
                                .on_click(move |_, _, cx| {
                                    stores.send(
                                        AppCommand::RemoveProfile {
                                            id: remove_id.clone(),
                                        },
                                        cx,
                                    )
                                }),
                        );
                    }
                    profile_card = profile_card.child(actions);
                    if let Some((id, input)) = self
                        .profile_rename
                        .clone()
                        .filter(|(id, _)| *id == profile.id)
                    {
                        let entry = input.clone();
                        profile_card = profile_card.child(
                            row()
                                .child(div().flex_1().min_w_0().child(Input::new(&input).small()))
                                .child(
                                    Button::new(("save-profile-name", index))
                                        .small()
                                        .label(t(locale, Text::Save))
                                        .disabled(state.busy)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let name = entry.read(cx).value().to_string();
                                            this.stores.send(
                                                AppCommand::RenameProfile {
                                                    id: id.clone(),
                                                    name,
                                                },
                                                cx,
                                            );
                                            this.profile_rename = None;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new(("cancel-rename", index))
                                        .ghost()
                                        .small()
                                        .label(t(locale, Text::Cancel))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.profile_rename = None;
                                            cx.notify();
                                        })),
                                ),
                        );
                    }
                    list = list.child(profile_card);
                }

                // Concord Native Modules section (.sgmodule / Loon / QX / Stash)
                let mod_input = if let Some(input) = &self.module_input {
                    input.clone()
                } else {
                    let input = cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder(t(locale, Text::ModuleSourcePlaceholder))
                    });
                    self.module_input = Some(input.clone());
                    input
                };
                let mod_import_stores = self.stores.clone();
                let mod_file_stores = self.stores.clone();
                let mod_input_val = mod_input.clone();
                let have_mod_src = !mod_input.read(cx).value().trim().is_empty();
                let mut modules_card = card(cx)
                    .p_3()
                    .gap_2()
                    .child(
                        row()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(text::COMPACT)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t(locale, Text::RouteModules)),
                            )
                            .child(
                                data_text(state.route_modules.len().to_string(), cx)
                                    .px_1p5()
                                    .py(px(1.))
                                    .rounded(radius::BADGE)
                                    .bg(cx.theme().muted)
                                    .text_size(text::BADGE)
                                    .text_color(cx.theme().muted_foreground),
                            ),
                    )
                    .child(muted(t(locale, Text::RouteModulesHint), cx).text_size(text::BADGE))
                    .child(Input::new(&mod_input).small())
                    .child(
                        row()
                            .gap_1p5()
                            .child(
                                Button::new("import-route-module")
                                    .small()
                                    .icon(IconName::Import)
                                    .label(t(locale, Text::ImportModule))
                                    .disabled(state.busy || !have_mod_src)
                                    .on_click(move |_, _, cx| {
                                        let src = mod_input_val.read(cx).value().trim().to_string();
                                        if !src.is_empty() {
                                            mod_import_stores.send(
                                                AppCommand::ImportRouteModule {
                                                    source: src,
                                                    name: String::new(),
                                                },
                                                cx,
                                            );
                                        }
                                    }),
                            )
                            .child(
                                Button::new("browse-route-module")
                                    .small()
                                    .outline()
                                    .icon(IconName::FolderOpen)
                                    .label(t(locale, Text::ImportFile))
                                    .disabled(state.busy)
                                    .on_click(move |_, _, cx| {
                                        let path = migration::choose_path(
                                            false,
                                            Text::BrowseFile,
                                            locale,
                                            cx,
                                        );
                                        let stores = mod_file_stores.clone();
                                        cx.spawn(async move |cx| match path.await {
                                            Ok(Some(path)) => {
                                                let name = path
                                                    .file_stem()
                                                    .map(|n| n.to_string_lossy().into_owned())
                                                    .unwrap_or_default();
                                                cx.update(|cx| {
                                                    stores.send(
                                                        AppCommand::ImportRouteModule {
                                                            source: path
                                                                .to_string_lossy()
                                                                .into_owned(),
                                                            name,
                                                        },
                                                        cx,
                                                    )
                                                });
                                            }
                                            Ok(None) => {}
                                            Err(error) => {
                                                cx.update(|cx| stores.report_error(error, cx))
                                            }
                                        })
                                        .detach();
                                    }),
                            ),
                    );
                if state.route_modules.is_empty() {
                    modules_card = modules_card
                        .child(muted(t(locale, Text::NoModules), cx).text_size(text::BADGE));
                } else {
                    for (midx, module) in state.route_modules.iter().enumerate() {
                        let toggle_stores = self.stores.clone();
                        let remove_stores = self.stores.clone();
                        let toggle_id = module.id.clone();
                        let remove_id = module.id.clone();
                        let enabled = module.enabled;
                        modules_card = modules_card.child(
                            column()
                                .w_full()
                                .pt_2()
                                .gap_1()
                                .border_t_1()
                                .border_color(cx.theme().border)
                                .child(
                                    row()
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .gap_1p5()
                                        .child(
                                            row()
                                                .flex_1()
                                                .min_w_0()
                                                .items_center()
                                                .gap_1p5()
                                                .child(
                                                    div()
                                                        .px_1()
                                                        .py(px(0.5))
                                                        .rounded(radius::BADGE)
                                                        .bg(cx.theme().chart_1.opacity(0.16))
                                                        .text_size(crate::tokens::text::MICRO)
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(cx.theme().chart_1)
                                                        .flex_none()
                                                        .child(module.format.label()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(text::COMPACT)
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .child(module.name.clone()),
                                                ),
                                        )
                                        .child(
                                            Switch::new(("route-module-toggle", midx))
                                                .small()
                                                .checked(enabled)
                                                .disabled(state.busy)
                                                .on_click(move |checked, _, cx| {
                                                    toggle_stores.send(
                                                        AppCommand::ToggleRouteModule {
                                                            id: toggle_id.clone(),
                                                            enabled: *checked,
                                                        },
                                                        cx,
                                                    );
                                                }),
                                        )
                                        .child(
                                            Button::new(("route-module-remove", midx))
                                                .xsmall()
                                                .ghost()
                                                .icon(IconName::Trash)
                                                .disabled(state.busy)
                                                .on_click(move |_, _, cx| {
                                                    remove_stores.send(
                                                        AppCommand::RemoveRouteModule {
                                                            id: remove_id.clone(),
                                                        },
                                                        cx,
                                                    );
                                                }),
                                        ),
                                )
                                .when(!module.description.is_empty(), |col| {
                                    col.child(
                                        muted(module.description.clone(), cx)
                                            .text_size(text::BADGE)
                                            .truncate(),
                                    )
                                }),
                        );
                    }
                }
                list = list.child(modules_card);

                content = content.child(
                    column().gap_0().min_h_0().flex_1().child(
                        h_resizable("profiles-editor-layout")
                            .child(
                                resizable_panel()
                                    .size(px(275.))
                                    .fixed()
                                    .size_range(px(220.)..px(360.))
                                    .child(list),
                            )
                            .child(
                                resizable_panel()
                                    .size_range(px(320.)..Pixels::MAX)
                                    .child(div().pl_2().size_full().child(editor)),
                            ),
                    ),
                );
            }
            Page::Logs => {
                content = content.child(
                    column()
                        .gap_0()
                        .flex_1()
                        .min_h_0()
                        .children(self.network_tools.clone()),
                )
            }
            Page::Settings => {
                let start_stores = self.stores.clone();
                let stop_stores = self.stores.clone();
                let refresh_stores = self.stores.clone();
                let data_stores = self.stores.clone();
                let nav_stores = self.stores.clone();
                let is_zh = matches!(locale, Locale::ZhCn);
                let active_plugins = state.plugins.plugins.iter().filter(|p| p.enabled).count();
                let total_plugins = state.plugins.plugins.len();
                let pb_files = state.plugins.protobuf_loaded_files;
                let pb_msgs = state.plugins.protobuf_message_types;
                let shortcut_key = if cfg!(target_os = "macos") {
                    "⌘/"
                } else {
                    "Ctrl+/"
                };
                content = content
                    .child(
                        appearance::desktop_controls(&self.stores, &state.desktop, locale, cx)
                            .child(
                                row()
                                    .w_full()
                                    .flex_wrap()
                                    .justify_between()
                                    .items_center()
                                    .gap_3()
                                    .min_h(height::SETTING_ROW)
                                    .pt_2()
                                    .pb_0p5()
                                    .border_t_1()
                                    .border_color(cx.theme().border)
                                    .child(
                                        column()
                                            .flex_1()
                                            .min_w_0()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .text_size(text::BODY)
                                                    .text_color(cx.theme().foreground)
                                                    .child(t(locale, Text::KeyboardShortcuts)),
                                            )
                                            .child(
                                                muted(
                                                    format!(
                                                        "{} ({shortcut_key})",
                                                        t(locale, Text::KeyboardShortcutsHint)
                                                    ),
                                                    cx,
                                                )
                                                .text_size(text::CAPTION),
                                            ),
                                    )
                                    .child(
                                        Button::new("open-keyboard-shortcuts")
                                            .small()
                                            .outline()
                                            .rounded(radius::CONTROL)
                                            .icon(IconName::Keyboard)
                                            .label(format!(
                                                "{} ({shortcut_key})",
                                                t(locale, Text::ViewShortcuts)
                                            ))
                                            .on_click(|_, window, cx| open_shortcuts(window, cx)),
                                    ),
                            ),
                    )
                    .child(
                        card(cx).flex_none().w_full().p_4().child(
                            row()
                                .w_full()
                                .justify_between()
                                .items_center()
                                .gap_3()
                                .child(
                                    column()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .text_size(text::SECTION)
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(if is_zh {
                                                    "插件与 Protobuf 协议工作台"
                                                } else {
                                                    "Plugins & Protobuf Schema Workbench"
                                                }),
                                        )
                                        .child(
                                            muted(
                                                if is_zh {
                                                    format!(
                                                        "已启用 {active_plugins}/{total_plugins} 个插件 · {pb_files} 个 .proto 文件 · {pb_msgs} 个消息类型"
                                                    )
                                                } else {
                                                    format!(
                                                        "{active_plugins}/{total_plugins} plugins active · {pb_files} .proto file(s) · {pb_msgs} message type(s)"
                                                    )
                                                },
                                                cx,
                                            )
                                            .text_size(text::CAPTION),
                                        ),
                                )
                                .child(
                                    Button::new("settings-open-plugins-page")
                                        .small()
                                        .outline()
                                        .rounded(radius::CONTROL)
                                        .icon(IconName::LayoutGrid)
                                        .label(if is_zh {
                                            "打开插件管理"
                                        } else {
                                            "Open Plugins"
                                        })
                                        .on_click(move |_, _, cx| {
                                            nav_stores.navigate_to(Page::Plugins, cx);
                                        }),
                                ),
                        ),
                    )
                    .child(app_info::settings_update_card(&self.stores, locale, cx))
                    .when(cfg!(target_os = "macos"), |content| {
                        content
                            .child(appearance::proxy_guard_controls(
                                &self.stores,
                                &state,
                                locale,
                                cx,
                            ))
                            .child(appearance::login_controls(
                                &self.stores,
                                state.login_item,
                                state.mock,
                                state.busy,
                                locale,
                                cx,
                            ))
                            .child(appearance::cli_controls(&self.stores, locale, cx))
                    })
                    .children(self.network_settings.clone())
                    .child(
                        card(cx)
                            .child(
                                row()
                                    .justify_between()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(t(locale, Text::Core)),
                                    )
                                    .child(
                                        data_text(state.core_version.clone(), cx)
                                            .text_size(crate::tokens::text::BODY)
                                            .text_color(cx.theme().muted_foreground),
                                    ),
                            )
                            .when(cfg!(target_os = "macos") && state.managed_core, |card| {
                                card.child(core_channels(&self.stores, &state, locale, cx))
                                    .child(appearance::service_controls(
                                        &self.stores,
                                        &state,
                                        locale,
                                        cx,
                                    ))
                            })
                            .child(
                                row()
                                    .pt_2()
                                    .border_t_1()
                                    .border_color(cx.theme().border)
                                    .child(
                                        Button::new("start-core")
                                            .small()
                                            .label(t(locale, Text::StartCore))
                                            .disabled(state.mock || state.busy)
                                            .on_click(move |_, _, cx| {
                                                start_stores.send(AppCommand::StartCore, cx)
                                            }),
                                    )
                                    .child(
                                        Button::new("stop-core")
                                            .small()
                                            .label(t(locale, Text::StopCore))
                                            .disabled(state.mock || state.busy)
                                            .on_click(move |_, _, cx| {
                                                stop_stores.send(AppCommand::StopCore, cx)
                                            }),
                                    )
                                    .child(
                                        Button::new("refresh")
                                            .small()
                                            .ghost()
                                            .icon(IconName::RefreshCw)
                                            .label(t(locale, Text::Refresh))
                                            .disabled(state.busy)
                                            .on_click(move |_, _, cx| {
                                                refresh_stores.send(AppCommand::Refresh, cx)
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        card(cx)
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t(locale, Text::Data)),
                            )
                            .child(muted(t(locale, Text::DataHint), cx))
                            .child(
                                row().child(
                                    Button::new("settings-data-folder")
                                        .small()
                                        .ghost()
                                        .icon(IconName::FolderOpen)
                                        .label(t(locale, Text::OpenDataDirectory))
                                        .disabled(state.mock)
                                        .on_click(move |_, _, cx| {
                                            data_stores.send(AppCommand::OpenDataDirectory, cx)
                                        }),
                                ),
                            ),
                    )
                    .children(self.migration.clone());
            }
        }
        content.into_any_element()
    }
}

fn core_channels(stores: &AppStores, state: &SettingsSnapshot, locale: Locale, cx: &App) -> Div {
    let custom_core = stores.clone();
    let reset_core = stores.clone();
    let custom_name = state
        .core_preference
        .custom
        .as_ref()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned());
    let using_bundled = custom_name.is_none();
    column()
        .gap_1()
        .child(
            row()
                .flex_wrap()
                .gap_2()
                .min_h(px(34.))
                .border_t_1()
                .border_color(cx.theme().border)
                .child(
                    div()
                        .flex_1()
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(crate::tokens::text::BODY)
                        .child(t(locale, Text::BundledCore)),
                )
                .child(
                    Button::new("activate-bundled-core")
                        .small()
                        .label(t(locale, Text::UseCore))
                        .selected(using_bundled)
                        .disabled(state.busy || using_bundled)
                        .on_click(move |_, _, cx| {
                            reset_core.send(AppCommand::ResetBundledCore, cx)
                        }),
                ),
        )
        .child(
            row()
                .flex_wrap()
                .gap_2()
                .min_h(px(34.))
                .border_t_1()
                .border_color(cx.theme().border)
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(crate::tokens::text::BODY)
                        .child(t(locale, Text::CustomCore)),
                )
                .child(div().flex_1().min_w_0().children(custom_name.map(|name| {
                    data_text(name, cx)
                        .text_size(crate::tokens::text::COMPACT)
                        .truncate()
                })))
                .child(
                    Button::new("choose-core-executable")
                        .small()
                        .ghost()
                        .icon(IconName::FolderOpen)
                        .label(t(locale, Text::BrowseCore))
                        .disabled(state.busy)
                        .on_click(move |_, _, cx| {
                            let selection =
                                migration::choose_path(false, Text::BrowseCore, locale, cx);
                            let stores = custom_core.clone();
                            cx.spawn(async move |cx| match selection.await {
                                Ok(Some(path)) => {
                                    cx.update(|cx| stores.send(AppCommand::UseCustomCore(path), cx))
                                }
                                Ok(None) => {}
                                Err(error) => cx.update(|cx| stores.report_error(error, cx)),
                            })
                            .detach();
                        }),
                ),
        )
}
