mod app_info;
mod appearance;
mod dashboard;
mod egress;
mod hosts;
mod migration;
mod network_settings;
mod network_tools;
mod palette;
mod policy;
mod profile_editor;
mod requests;
mod rule_management;
mod telemetry;
pub use app_info::{RestartForAppUpdate, open_about, open_update_check};
pub use appearance::install_appearance;
pub(crate) use appearance::{apply_theme, apply_theme_preference};
pub use dashboard::{
    dashboard_open, open_dashboard, open_process_dashboard, save_dashboard_placement,
};
pub use palette::install_shortcuts;

use crate::{
    i18n::{Locale, Text, t},
    stores::AppStores,
};
use appearance::{
    control, icon_badge, segment_control, segment_group, sidebar_control, status_dot,
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable, TitleBar, WindowExt,
        button::{Button, ButtonCustomVariant, ButtonVariants},
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        resizable::{h_resizable, resizable_panel},
        switch::Switch,
    },
    prelude::FluentBuilder as _,
    *,
};
use network_tools::NetworkTools;
use profile_editor::ProfileEditorView;
use requests::{OverviewActivity, RequestsView};
use rule_management::RulesView;
use std::sync::{Arc, LazyLock};
use telemetry::{TelemetryPanel, rate};
use vela_domain::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Overview,
    Policy,
    Requests,
    Rules,
    Profiles,
    Logs,
    Settings,
}
impl Page {
    pub const ALL: [Self; 7] = [
        Self::Overview,
        Self::Policy,
        Self::Requests,
        Self::Rules,
        Self::Profiles,
        Self::Logs,
        Self::Settings,
    ];
    fn label(self) -> Text {
        match self {
            Self::Overview => Text::Overview,
            Self::Policy => Text::Policy,
            Self::Requests => Text::Requests,
            Self::Rules => Text::Rules,
            Self::Profiles => Text::Profiles,
            Self::Logs => Text::LogsTools,
            Self::Settings => Text::Settings,
        }
    }
    fn icon(self) -> IconName {
        match self {
            Self::Overview => IconName::LayoutDashboard,
            Self::Policy => IconName::Waypoints,
            Self::Requests => IconName::ArrowLeftRight,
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
        size(px(1180.), px(760.))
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
        titlebar: Some(TitleBar::title_bar_options()),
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
        .rounded(px(12.))
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().group_box)
        .shadow_sm()
}
fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}
fn error_text(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_sm()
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
    static FIGURES: LazyLock<FontFeatures> =
        LazyLock::new(|| FontFeatures(Arc::new(vec![("tnum".into(), 1), ("zero".into(), 0)])));
    FIGURES.clone()
}
fn data_text(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .font_family(cx.theme().font_family.clone())
        .font_features(tabular_figures())
        .child(text.into())
}

fn outbound_mode_label(mode: OutboundMode) -> Text {
    match mode {
        OutboundMode::Direct => Text::DirectConnection,
        OutboundMode::Rule => Text::RuleBasedProxy,
        OutboundMode::Global => Text::GlobalProxy,
    }
}

fn toolbar_pill(id: &'static str, enabled: bool, disabled: bool, cx: &App) -> Button {
    let theme = cx.theme();
    let tokens = &theme.tokens;
    let (base, hover, pressed, border, foreground) = if enabled {
        (
            &tokens.button_success,
            &tokens.button_success_hover,
            &tokens.button_success_active,
            theme.success.opacity(0.85),
            theme.button_success_foreground,
        )
    } else {
        (
            &tokens.button_secondary,
            &tokens.button_secondary_hover,
            &tokens.button_secondary_active,
            theme.input,
            theme.button_secondary_foreground,
        )
    };
    let mut btn = Button::new(id)
        .small()
        .rounded(px(14.))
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
    cx: &App,
) -> Button {
    let (icon, color) = if enabled {
        (IconName::CircleCheck, cx.theme().success)
    } else {
        (IconName::Circle, cx.theme().muted_foreground)
    };
    let icon_color = if disabled { color.opacity(0.7) } else { color };
    toolbar_pill(id, enabled, disabled, cx)
        .accessibility_label(label)
        .toggled(enabled)
        .child(Icon::new(icon).xsmall().text_color(icon_color))
        .child(label)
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
    pages: [Option<Entity<PageView>>; 7],
    content: Entity<PageView>,
    header: Entity<Header>,
    active_requests: usize,
    _subscriptions: Vec<Subscription>,
}
impl MainWindow {
    pub fn new(stores: AppStores, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe_window_activation(window, |_, window, cx| {
                crate::stores::record_window_activation(window, cx);
            }),
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
            cx.observe(&stores.update, |_, _, cx| cx.notify()),
            cx.observe(&stores.telemetry, |view, telemetry, cx| {
                let count = telemetry.read(cx).0.active_connections;
                if view.active_requests != count {
                    view.active_requests = count;
                    cx.notify();
                }
            }),
        ];
        let overview = cx.new(|cx| PageView::new(Page::Overview, stores.clone(), cx));
        let mut pages: [Option<Entity<PageView>>; 7] = Default::default();
        pages[Page::Overview as usize] = Some(overview.clone());
        Self {
            collapsed: false,
            page: Page::Overview,
            pages,
            content: overview,
            header: cx.new(|cx| Header::new(stores.clone(), cx)),
            active_requests: stores.telemetry.read(cx).0.active_connections,
            stores,
            _subscriptions: subscriptions,
        }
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
        self.page = page;
        self.content = self.page_entity(page, cx);
        cx.notify();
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
            .w(px(if self.collapsed { 60. } else { 224. }))
            .h_full()
            .flex_shrink_0()
            .gap_1p5()
            .px_3()
            .py_3p5()
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .bg(cx.theme().sidebar);
        for (index, page) in Page::ALL.into_iter().enumerate() {
            let selected = self.page == page;
            let mut button = Button::new(("nav", index))
                .custom(sidebar_control(cx, selected))
                .h(px(36.))
                .w_full()
                .rounded(px(8.))
                .icon(page.icon())
                .selected(selected)
                .tooltip(t(locale, page.label()));
            if !self.collapsed {
                button = button
                    .label(t(locale, page.label()))
                    .child(div().flex_1())
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    });
                if page == Page::Requests && self.active_requests > 0 {
                    button = button.child(
                        data_text(self.active_requests.to_string(), cx)
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(5.))
                            .text_size(px(12.))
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
                if page == Page::Settings && self.stores.update.read(cx).0.is_ready() {
                    button =
                        button.child(div().size(px(8.)).rounded(px(4.)).bg(cx.theme().primary));
                }
            }
            if page == Page::Settings {
                sidebar = sidebar.child(div().flex_1());
            }
            sidebar = sidebar
                .child(button.on_click(cx.listener(move |this, _, _, cx| this.navigate(page, cx))));
        }
        let mut dashboard = Button::new("dashboard")
            .custom(sidebar_control(cx, false))
            .h(px(36.))
            .rounded(px(8.))
            .icon(IconName::Gauge)
            .w_full()
            .tooltip(t(locale, Text::Dashboard))
            .on_click(|_, _, cx| open_dashboard(cx));
        if !self.collapsed {
            dashboard = dashboard
                .label(t(locale, Text::Dashboard))
                .child(div().flex_1());
        }
        let status = t(
            locale,
            if state.connected {
                Text::Connected
            } else {
                Text::Disconnected
            },
        );
        sidebar = sidebar.child(dashboard).child(
            row()
                .border_t_1()
                .border_color(cx.theme().sidebar_border)
                .mt_1()
                .pt_2p5()
                .when(!self.collapsed, |view| {
                    view.pl_1().child(status_dot(state.connected, cx)).child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(cx.theme().muted_foreground)
                            .child(status),
                    )
                })
                .child(
                    Button::new("collapse")
                        .small()
                        .ghost()
                        .icon(IconName::PanelLeft)
                        .tooltip(t(locale, Text::Collapse))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.collapsed = !this.collapsed;
                            cx.notify();
                        })),
                ),
        );
        column()
            .size_full()
            .gap_0()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.header.clone())
            .child(
                row()
                    .items_start()
                    .gap_0()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(sidebar)
                    .child(self.content.clone()),
            )
    }
}

struct Header {
    stores: AppStores,
    _subscriptions: Vec<Subscription>,
}
impl Header {
    fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
            cx.observe(&stores.update, |_, _, cx| cx.notify()),
            cx.observe(&stores.profiles, |_, _, cx| cx.notify()),
        ];
        Self {
            stores,
            _subscriptions: subscriptions,
        }
    }
}
impl Render for Header {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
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
            .small()
            .ghost()
            .max_w(px(180.))
            .overflow_hidden()
            .icon(IconName::FileSliders)
            .label(profile)
            .child(Icon::new(IconName::ChevronDown).small())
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
        let mode_stores = self.stores.clone();
        let current_mode = settings.mode;
        let mode_disabled = !settings.connected || settings.busy;
        let mode_dot_color = match current_mode {
            OutboundMode::Direct => cx.theme().success,
            OutboundMode::Rule => cx.theme().primary,
            OutboundMode::Global => cx.theme().chart_3,
        };
        let outbound_menu = toolbar_pill("outbound-mode", false, mode_disabled, cx)
            .child(
                div()
                    .size(px(7.))
                    .rounded_full()
                    .bg(if mode_disabled {
                        mode_dot_color.opacity(0.65)
                    } else {
                        mode_dot_color
                    })
                    .flex_none(),
            )
            .label(t(locale, outbound_mode_label(current_mode)))
            .child(Icon::new(IconName::ChevronDown).xsmall())
            .dropdown_menu(move |menu, _, _| {
                [
                    OutboundMode::Direct,
                    OutboundMode::Rule,
                    OutboundMode::Global,
                ]
                .into_iter()
                .fold(menu, |menu, mode| {
                    let stores = mode_stores.clone();
                    menu.item(
                        PopupMenuItem::new(t(locale, outbound_mode_label(mode)))
                            .checked(mode == current_mode)
                            .on_click(move |_, _, cx| stores.send(AppCommand::SetMode(mode), cx)),
                    )
                })
            });
        let system_proxy = settings.system_proxy;
        let sysproxy_disabled = settings.busy || (!settings.connected && !system_proxy);
        let tun = settings.tun;
        let can_toggle_tun = settings.can_toggle_tun();
        let proxy_stores = self.stores.clone();
        let tun_stores = self.stores.clone();
        TitleBar::new()
            .h(px(44.))
            .border_b_1()
            .border_color(cx.theme().title_bar_border)
            .child(
                row()
                    .w_full()
                    .gap_2()
                    .pr_2()
                    .child(
                        div()
                            .pr_2()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .child("Vela"),
                    )
                    .child(profile_menu)
                    .child(
                        Button::new("command-palette")
                            .ghost()
                            .small()
                            .icon(IconName::Search)
                            .tooltip(t(locale, Text::CommandPalette))
                            .on_click(|_, window, cx| palette::open(window, cx)),
                    )
                    .child(div().flex_1())
                    .child(outbound_menu)
                    .child(
                        status_pill(
                            "sysproxy",
                            t(locale, Text::SystemProxy),
                            system_proxy,
                            sysproxy_disabled,
                            cx,
                        )
                        .on_click(move |_, _, cx| {
                            proxy_stores.send(AppCommand::SetSystemProxy(!system_proxy), cx)
                        }),
                    )
                    .child(
                        status_pill("tun", t(locale, Text::Tun), tun, !can_toggle_tun, cx)
                            .on_click(move |_, _, cx| {
                                tun_stores.send(AppCommand::SetTun(!tun), cx)
                            }),
                    ),
            )
    }
}

struct PageView {
    page: Page,
    stores: AppStores,
    telemetry: Option<Entity<TelemetryPanel>>,
    egress: Option<Entity<egress::EgressView>>,
    recent: Option<Entity<OverviewActivity>>,
    requests: Option<Entity<RequestsView>>,
    rules: Option<Entity<RulesView>>,
    policy: Option<Entity<policy::PolicyView>>,
    profile_editor: Option<Entity<ProfileEditorView>>,
    network_tools: Option<Entity<NetworkTools>>,
    network_settings: Option<Entity<network_settings::NetworkSettingsView>>,
    migration: Option<Entity<migration::MigrationView>>,
    subscription: Option<SubscriptionDraft>,
    profile_inputs: Option<(Entity<InputState>, Entity<InputState>)>,
    profile_input_locale: Option<Locale>,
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
            _ => {}
        }
        Self {
            page,
            telemetry: (page == Page::Overview)
                .then(|| cx.new(|cx| TelemetryPanel::new(stores.clone(), false, cx))),
            egress: (page == Page::Overview)
                .then(|| cx.new(|cx| egress::EgressView::new(stores.clone(), cx))),
            recent: (page == Page::Overview)
                .then(|| cx.new(|cx| OverviewActivity::new(stores.clone(), cx))),
            requests: (page == Page::Requests)
                .then(|| cx.new(|cx| RequestsView::new(stores.clone(), cx))),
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

    fn overview_details(&self, state: &SettingsSnapshot, locale: Locale, cx: &App) -> Div {
        let profiles = &self.stores.profiles.read(cx).0;
        let profile = profiles
            .profiles
            .iter()
            .find(|profile| Some(&profile.id) == profiles.selected.as_ref());
        let mode = outbound_mode_label(state.mode);
        let open_profiles = Button::new("overview-profiles")
            .small()
            .ghost()
            .icon(IconName::ArrowUpRight)
            .tooltip(t(locale, Text::Profiles))
            .on_click(|_, window, cx| {
                window.dispatch_action(Box::new(palette::NavigatePage(Page::Profiles)), cx)
            });
        let caption = |label| {
            div()
                .text_size(px(12.5))
                .text_color(cx.theme().muted_foreground)
                .child(t(locale, label))
        };
        let version = if state.core_version.is_empty() {
            "—"
        } else {
            &state.core_version
        };
        let mut profile_card = card(cx).flex_1().min_w_0().p_4().gap_3().child(
            row()
                .gap_3()
                .child(icon_badge(IconName::FileSliders, cx.theme().primary))
                .child(
                    column()
                        .gap_0p5()
                        .flex_1()
                        .min_w_0()
                        .child(caption(Text::Selected))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(16.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(
                                    profile
                                        .map_or(t(locale, Text::NoProfile), |profile| &profile.name)
                                        .to_owned(),
                                ),
                        ),
                )
                .child(open_profiles),
        );
        if let Some(usage) = profile.and_then(|profile| profile.subscription.as_ref()) {
            let used = usage.upload.saturating_add(usage.download);
            profile_card = profile_card.child(
                row().child(caption(Text::Usage)).child(
                    data_text(
                        format!(
                            "{} / {}",
                            bytes(used),
                            usage.total.map_or("—".into(), bytes)
                        ),
                        cx,
                    )
                    .text_size(px(13.)),
                ),
            );
            if let Some(total) = usage.total.filter(|&total| total > 0) {
                profile_card = profile_card.child(
                    div()
                        .h(px(5.))
                        .w_full()
                        .rounded_full()
                        .bg(cx.theme().muted)
                        .child(
                            div()
                                .h_full()
                                .rounded_full()
                                .w(relative((used as f32 / total as f32).min(1.)))
                                .bg(cx.theme().primary),
                        ),
                );
            }
        }
        row()
            .items_stretch()
            .gap_4()
            .flex_shrink_0()
            .child(profile_card)
            .child(
                card(cx)
                    .flex_1()
                    .min_w_0()
                    .p_4()
                    .gap_3()
                    .child(
                        row()
                            .gap_3()
                            .child(icon_badge(
                                IconName::Server,
                                if state.connected {
                                    cx.theme().success
                                } else {
                                    cx.theme().muted_foreground
                                },
                            ))
                            .child(
                                column()
                                    .gap_0p5()
                                    .flex_1()
                                    .min_w_0()
                                    .child(caption(Text::CoreStatus))
                                    .child(
                                        data_text(version.to_owned(), cx)
                                            .truncate()
                                            .text_size(px(16.))
                                            .font_weight(FontWeight::SEMIBOLD),
                                    ),
                            )
                            .child(status_dot(state.connected, cx)),
                    )
                    .child(
                        row()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                row()
                                    .gap_1p5()
                                    .px_2p5()
                                    .py_1()
                                    .rounded(px(6.))
                                    .bg(cx.theme().muted)
                                    .child(caption(Text::OutboundMode))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(t(locale, mode)),
                                    ),
                            )
                            .child(
                                row()
                                    .gap_1p5()
                                    .px_2p5()
                                    .py_1()
                                    .rounded(px(6.))
                                    .bg(cx.theme().muted)
                                    .child(caption(Text::MixedPort))
                                    .child(
                                        data_text(
                                            if state.mixed_port > 0 && state.connected {
                                                state.mixed_port.to_string()
                                            } else {
                                                "—".into()
                                            },
                                            cx,
                                        )
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM),
                                    ),
                            )
                            .when_some(state.active_automation_rule.as_ref(), |r, rule| {
                                r.child(
                                    div()
                                        .px_2p5()
                                        .py_1()
                                        .rounded(px(6.))
                                        .bg(cx.theme().accent)
                                        .text_color(cx.theme().accent_foreground)
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(format!(
                                            "{}: {rule}",
                                            t(locale, Text::MatchedRuleActive)
                                        )),
                                )
                            }),
                    ),
            )
    }

    fn network_access(&self, state: &SettingsSnapshot, locale: Locale, cx: &App) -> Div {
        let system_proxy = self.stores.clone();
        let enhanced = self.stores.clone();
        let control_card = |icon, label, detail, active: bool, toggle| {
            let accent = if active {
                cx.theme().success
            } else {
                cx.theme().primary
            };
            card(cx)
                .flex_1()
                .min_w_0()
                .gap_1p5()
                .px_3()
                .py_2p5()
                .when(active, |card| {
                    card.border_color(cx.theme().success.opacity(0.75))
                })
                .child(
                    row()
                        .min_w_0()
                        .gap_2()
                        .child(icon_badge(icon, accent))
                        .child(
                            column()
                                .gap_0()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(t(locale, label)),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_size(px(13.))
                                        .text_color(cx.theme().muted_foreground)
                                        .child(t(locale, detail)),
                                ),
                        )
                        .child(toggle),
                )
        };
        column()
            .gap_2()
            .flex_none()
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().muted_foreground)
                    .child(t(locale, Text::NetworkAccess)),
            )
            .child(
                row()
                    .items_stretch()
                    .gap_4()
                    .child(control_card(
                        IconName::Globe,
                        Text::SystemProxy,
                        Text::SystemProxyHint,
                        state.system_proxy,
                        Switch::new("activity-system-proxy")
                            .small()
                            .accessibility_label(t(locale, Text::SystemProxy))
                            .checked(state.system_proxy)
                            .disabled(state.busy || (!state.connected && !state.system_proxy))
                            .on_change(move |enabled, _, cx| {
                                system_proxy.send(AppCommand::SetSystemProxy(*enabled), cx)
                            }),
                    ))
                    .child(control_card(
                        if state.tun {
                            IconName::ShieldCheck
                        } else {
                            IconName::Shield
                        },
                        Text::Tun,
                        if state.managed_tun_available && !state.tun {
                            Text::EnhancedAuthorization
                        } else if state.managed_core && !state.mock && !state.managed_tun_available
                        {
                            Text::EnhancedNeedsService
                        } else {
                            Text::EnhancedHint
                        },
                        state.tun,
                        Switch::new("activity-enhanced-mode")
                            .small()
                            .accessibility_label(t(locale, Text::Tun))
                            .checked(state.tun)
                            .disabled(!state.can_toggle_tun())
                            .on_change(move |enabled, _, cx| {
                                enhanced.send(AppCommand::SetTun(*enabled), cx)
                            }),
                    )),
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
                    .text_size(px(24.))
                    .font_weight(FontWeight::BOLD)
                    .child(t(locale, self.page.label())),
            )
            .when(state.mock, |heading| {
                heading.child(
                    div()
                        .px_2p5()
                        .py_1()
                        .rounded(px(6.))
                        .bg(cx.theme().accent)
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(cx.theme().accent_foreground)
                        .child(t(locale, Text::DemoNotice)),
                )
            });
        let mut content = column()
            .id("page-content")
            .flex_1()
            .min_w_0()
            .h_full()
            .gap_4()
            .px_6()
            .py_5()
            .overflow_hidden()
            .child(heading);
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
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cx.theme().foreground)
                            .child(t(locale, Text::Waiting)),
                    ),
            );
        }
        if let Some(error) = &state.error {
            content = content.child(
                row()
                    .flex_none()
                    .px_3()
                    .py_2()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(cx.theme().danger.opacity(0.45))
                    .bg(cx.theme().danger.opacity(0.12))
                    .child(
                        Icon::new(IconName::CircleX)
                            .small()
                            .text_color(cx.theme().danger),
                    )
                    .child(error_text(
                        format!("{}: {error}", t(locale, Text::Error)),
                        cx,
                    )),
            );
        }
        if state.busy {
            content = content.child(muted(t(locale, Text::Working), cx));
        }
        if matches!(self.page, Page::Overview | Page::Settings) {
            content = content.overflow_y_scroll();
        }
        match self.page {
            Page::Overview => {
                content = content
                    .child(self.network_access(&state, locale, cx))
                    .child(self.overview_details(&state, locale, cx))
                    .children(self.telemetry.clone())
                    .children(self.egress.clone())
                    .children(self.recent.clone())
            }
            Page::Policy => content = content.children(self.policy.clone()),
            Page::Requests => content = content.children(self.requests.clone()),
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
                                        .ghost()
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
                        .p_2()
                        .gap_2()
                        .when(editing, |card| card.border_color(cx.theme().primary))
                        .child(
                            row()
                                .child(
                                    Button::new(("profile-edit", index))
                                        .ghost()
                                        .small()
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
                                        .xsmall()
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
                    profile_card = profile_card.child(muted(profile.source.clone(), cx).truncate());
                    if let Some(usage) = &profile.subscription {
                        profile_card = profile_card.child(
                            row()
                                .child(muted(t(locale, Text::Usage), cx))
                                .child(data_text(
                                    format!(
                                        "{} / {}",
                                        bytes(usage.upload.saturating_add(usage.download)),
                                        usage.total.map_or("—".into(), bytes)
                                    ),
                                    cx,
                                )),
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
                                .xsmall()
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
                                .xsmall()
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
                                .xsmall()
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
                                .xsmall()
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
                                .xsmall()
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
                content = content.child(
                    column().gap_0().min_h_0().flex_1().child(
                        h_resizable("profiles-editor-layout")
                            .child(
                                resizable_panel()
                                    .size(px(255.))
                                    .fixed()
                                    .size_range(px(205.)..px(350.))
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
                content = content
                    .child(appearance::desktop_controls(
                        &self.stores,
                        &state.desktop,
                        locale,
                        cx,
                    ))
                    .child(
                        card(cx).child(
                            row()
                                .justify_between()
                                .child(
                                    data_text(app_info::version_label(locale), cx)
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground),
                                )
                                .child(
                                    Button::new("check-app-updates")
                                        .small()
                                        .label(t(locale, Text::CheckForUpdates))
                                        .on_click(|_, window, cx| open_update_check(window, cx)),
                                ),
                        ),
                    )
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
                                            .text_sm()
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
    let custom_name = state
        .core_preference
        .custom
        .as_ref()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned());
    column()
        .gap_1()
        .children(
            [
                (CoreChannel::Release, Text::CoreRelease),
                (CoreChannel::Alpha, Text::CoreAlpha),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (channel, label))| {
                let download = stores.clone();
                let activate = stores.clone();
                let selected = state.core_preference.channel == channel && custom_name.is_none();
                let downloaded = state.core_preference.installed(channel).is_some();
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
                            .text_sm()
                            .child(t(locale, label)),
                    )
                    .child(
                        Button::new(("download-core", index))
                            .small()
                            .ghost()
                            .icon(IconName::Download)
                            .label(t(locale, Text::DownloadCore))
                            .disabled(state.busy)
                            .on_click(move |_, _, cx| {
                                download.send(AppCommand::DownloadCore(channel), cx)
                            }),
                    )
                    .child(
                        Button::new(("activate-core", index))
                            .small()
                            .label(t(
                                locale,
                                if downloaded {
                                    Text::UseUpdatedCore
                                } else {
                                    Text::UseCore
                                },
                            ))
                            .selected(selected)
                            .disabled(state.busy)
                            .on_click(move |_, _, cx| {
                                activate.send(AppCommand::SelectCore(channel), cx)
                            }),
                    )
            }),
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
                        .text_sm()
                        .child(t(locale, Text::CustomCore)),
                )
                .child(div().flex_1().min_w_0().children(
                    custom_name.map(|name| data_text(name, cx).text_size(px(13.)).truncate()),
                ))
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
