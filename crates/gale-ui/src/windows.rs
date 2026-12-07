mod dashboard;
mod palette;
pub use dashboard::{open_dashboard, save_dashboard_placement};
pub use palette::install_shortcuts;

use crate::{
    i18n::{Locale, Text, t},
    stores::AppStores,
};
use gale_domain::*;
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable, TitleBar,
        button::{Button, ButtonVariants},
        chart::LineChart,
        input::{Input, InputState},
        theme::{Theme, ThemeMode},
    },
    *,
};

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
            Self::Policy => IconName::Layers,
            Self::Requests => IconName::Activity,
            Self::Rules => IconName::ListFilter,
            Self::Profiles => IconName::FileText,
            Self::Logs => IconName::Terminal,
            Self::Settings => IconName::Settings,
        }
    }
}

pub fn window_options(dashboard: bool, cx: &App) -> WindowOptions {
    let dimensions = if dashboard {
        size(px(980.), px(720.))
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
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().background)
}
fn muted(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}
fn mono(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .font_family(cx.theme().mono_font_family.clone())
        .child(text.into())
}
fn bytes(value: u64) -> String {
    if value >= 1_048_576 {
        format!("{:.2} MiB", value as f64 / 1_048_576.)
    } else {
        format!("{:.1} KiB", value as f64 / 1024.)
    }
}
fn connection_address(connection: &Connection) -> String {
    let host = &connection.host;
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{}", connection.port)
    } else {
        format!("{host}:{}", connection.port)
    }
}

fn inspector_field(label: Text, value: String, locale: Locale, cx: &App) -> Div {
    row()
        .flex_shrink_0()
        .text_sm()
        .child(muted(t(locale, label), cx).w(px(58.)).truncate())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(if value.is_empty() {
                    "—".into()
                } else {
                    value
                }),
        )
}
fn theme_toggle(window: &mut Window, cx: &mut App) {
    let mode = if cx.theme().mode.is_dark() {
        ThemeMode::Light
    } else {
        ThemeMode::Dark
    };
    Theme::change(mode, Some(window), cx);
}
fn locale_toggle(cx: &mut App) {
    let settings = cx.global::<AppStores>().settings.clone();
    settings.update(cx, |store, cx| {
        store.locale = store.locale.toggle();
        cx.notify();
    });
}

pub struct MainWindow {
    stores: AppStores,
    collapsed: bool,
    page: Page,
    content: Entity<PageView>,
    header: Entity<Header>,
    _subscriptions: Vec<Subscription>,
}
impl MainWindow {
    pub fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&stores.settings, |_, _, cx| cx.notify());
        Self {
            collapsed: false,
            page: Page::Overview,
            content: cx.new(|cx| PageView::new(Page::Overview, stores.clone(), cx)),
            header: cx.new(|cx| Header::new(stores.clone(), cx)),
            stores,
            _subscriptions: vec![subscription],
        }
    }

    pub fn navigate(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        self.content = cx.new(|cx| PageView::new(page, self.stores.clone(), cx));
        cx.notify();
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
            .w(px(if self.collapsed { 56. } else { 210. }))
            .h_full()
            .flex_shrink_0()
            .p_2()
            .border_r_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar);
        sidebar = sidebar.child(
            Button::new("collapse")
                .ghost()
                .icon(IconName::PanelLeft)
                .tooltip(t(locale, Text::Collapse))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.collapsed = !this.collapsed;
                    cx.notify();
                })),
        );
        for (index, page) in Page::ALL.into_iter().enumerate() {
            let mut button = Button::new(("nav", index))
                .ghost()
                .icon(page.icon())
                .selected(self.page == page)
                .tooltip(t(locale, page.label()))
                .w_full();
            if !self.collapsed {
                button = button.label(t(locale, page.label())).justify_start();
            }
            if page == Page::Settings {
                sidebar = sidebar.child(div().flex_1());
            }
            sidebar = sidebar
                .child(button.on_click(cx.listener(move |this, _, _, cx| this.navigate(page, cx))));
        }
        let mut dashboard = Button::new("dashboard")
            .ghost()
            .icon(IconName::Gauge)
            .tooltip(t(locale, Text::Dashboard))
            .on_click(|_, _, cx| open_dashboard(cx));
        if !self.collapsed {
            dashboard = dashboard.label(t(locale, Text::Dashboard));
        }
        sidebar = sidebar.child(dashboard).child(muted(
            if state.connected {
                t(locale, Text::Connected)
            } else {
                t(locale, Text::Disconnected)
            },
            cx,
        ));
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
            cx.observe(&stores.telemetry, |_, _, cx| cx.notify()),
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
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
        let telemetry = &self.stores.telemetry.read(cx).0;
        let profiles = &self.stores.profiles.read(cx).0;
        let profile = profiles
            .profiles
            .iter()
            .find(|p| Some(&p.id) == profiles.selected.as_ref())
            .map(|p| p.name.clone())
            .unwrap_or_else(|| t(locale, Text::NoProfile).into());
        let mut modes = row().gap_1();
        for (index, (mode, label)) in [
            (OutboundMode::Direct, Text::Direct),
            (OutboundMode::Rule, Text::RuleMode),
            (OutboundMode::Global, Text::Global),
        ]
        .into_iter()
        .enumerate()
        {
            let stores = self.stores.clone();
            modes = modes.child(
                Button::new(("mode", index))
                    .ghost()
                    .small()
                    .label(t(locale, label))
                    .selected(settings.mode == mode)
                    .on_click(move |_, _, cx| stores.send(AppCommand::SetMode(mode), cx)),
            );
        }
        let system_proxy = settings.system_proxy;
        let tun = settings.tun;
        let proxy_stores = self.stores.clone();
        let tun_stores = self.stores.clone();
        TitleBar::new()
            .h(px(40.))
            .border_b_1()
            .border_color(cx.theme().border)
            .child(
                row()
                    .w_full()
                    .gap_2()
                    .pr_2()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Gale"))
                    .child(muted(profile, cx))
                    .child(div().flex_1())
                    .child(modes)
                    .child(
                        Button::new("sysproxy")
                            .ghost()
                            .small()
                            .label(t(locale, Text::SystemProxy))
                            .selected(settings.system_proxy)
                            .on_click(move |_, _, cx| {
                                proxy_stores.send(AppCommand::SetSystemProxy(!system_proxy), cx)
                            }),
                    )
                    .child(
                        Button::new("tun")
                            .ghost()
                            .small()
                            .label(t(locale, Text::Tun))
                            .selected(settings.tun)
                            .on_click(move |_, _, cx| {
                                tun_stores.send(AppCommand::SetTun(!tun), cx)
                            }),
                    )
                    .child(
                        Button::new("rates")
                            .ghost()
                            .small()
                            .label(format!(
                                "↑ {}/s  ↓ {}/s",
                                bytes(telemetry.traffic.upload),
                                bytes(telemetry.traffic.download)
                            ))
                            .font_family(cx.theme().mono_font_family.clone())
                            .tooltip(t(locale, Text::Dashboard))
                            .on_click(|_, _, cx| open_dashboard(cx)),
                    )
                    .child(
                        Button::new("command-palette")
                            .ghost()
                            .small()
                            .icon(IconName::Search)
                            .tooltip(t(locale, Text::CommandPalette))
                            .on_click(|_, window, cx| palette::open(window, cx)),
                    )
                    .child(
                        Button::new("theme")
                            .ghost()
                            .small()
                            .icon(IconName::SunMoon)
                            .tooltip(t(locale, Text::Theme))
                            .on_click(|_, window, cx| theme_toggle(window, cx)),
                    )
                    .child(
                        Button::new("language")
                            .ghost()
                            .small()
                            .icon(IconName::Languages)
                            .tooltip(t(locale, Text::Language))
                            .on_click(|_, _, cx| locale_toggle(cx)),
                    ),
            )
    }
}

struct TelemetryPanel {
    stores: AppStores,
    compact: bool,
    _subscriptions: Vec<Subscription>,
}
impl TelemetryPanel {
    fn new(stores: AppStores, compact: bool, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.telemetry, |_, _, cx| cx.notify()),
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
        ];
        Self {
            stores,
            compact,
            _subscriptions: subscriptions,
        }
    }
}
impl Render for TelemetryPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let data = &self.stores.telemetry.read(cx).0;
        let download_color = cx.theme().info;
        let upload_color = cx.theme().success;
        let mut metrics = row().w_full().gap_3();
        for (label, value, icon) in [
            (
                Text::Upload,
                format!("{}/s", bytes(data.traffic.upload)),
                IconName::ArrowUp,
            ),
            (
                Text::Download,
                format!("{}/s", bytes(data.traffic.download)),
                IconName::ArrowDown,
            ),
            (
                Text::Connections,
                data.active_connections.to_string(),
                IconName::Activity,
            ),
            (Text::Memory, bytes(data.memory), IconName::Cpu),
        ] {
            metrics = metrics.child(
                card(cx)
                    .p(if self.compact { px(10.) } else { px(16.) })
                    .flex_1()
                    .gap_2()
                    .child(
                        row()
                            .child(Icon::new(icon).small())
                            .child(muted(t(locale, label), cx)),
                    )
                    .child(mono(value, cx).text_xl()),
            );
        }
        let points: Vec<_> = data
            .history
            .iter()
            .enumerate()
            .map(|(index, sample)| {
                (
                    index.to_string(),
                    sample.upload as f64 / 1024.,
                    sample.download as f64 / 1024.,
                )
            })
            .collect();
        let maximum = points
            .iter()
            .map(|(_, up, down)| up.max(*down))
            .fold(1.0, f64::max);
        let download = LineChart::new(points.clone())
            .id("download-chart")
            .x(|p| p.0.clone())
            .y(|p| p.2)
            .stroke(download_color)
            .x_axis(false)
            .y_axis(false)
            .y_domain(0.0, maximum)
            .interactive(false)
            .appear(false)
            .accessibility_label(t(locale, Text::Download));
        let upload = LineChart::new(points)
            .id("upload-chart")
            .x(|p| p.0.clone())
            .y(|p| p.1)
            .stroke(upload_color)
            .x_axis(false)
            .y_axis(false)
            .y_domain(0.0, maximum)
            .grid(false)
            .interactive(false)
            .appear(false)
            .accessibility_label(t(locale, Text::Upload));
        column().w_full().child(metrics).child(
            card(cx)
                .child(
                    row()
                        .justify_between()
                        .child(t(locale, Text::Throughput))
                        .child(
                            row()
                                .gap_3()
                                .child(
                                    mono(format!("↑ {}", bytes(data.upload_total)), cx)
                                        .text_color(upload_color)
                                        .text_sm(),
                                )
                                .child(
                                    mono(format!("↓ {}", bytes(data.download_total)), cx)
                                        .text_color(download_color)
                                        .text_sm(),
                                ),
                        ),
                )
                .child(
                    div()
                        .relative()
                        .h(px(if self.compact { 124. } else { 218. }))
                        .w_full()
                        .child(div().absolute().inset_0().child(download))
                        .child(div().absolute().inset_0().child(upload)),
                ),
        )
    }
}

struct PageView {
    page: Page,
    stores: AppStores,
    telemetry: Option<Entity<TelemetryPanel>>,
    selected_request: Option<String>,
    show_history: bool,
    profile_inputs: Option<(Entity<InputState>, Entity<InputState>)>,
    profile_rename: Option<(String, Entity<InputState>)>,
    dashboard_requests: bool,
    _subscriptions: Vec<Subscription>,
}
impl PageView {
    fn new(page: Page, stores: AppStores, cx: &mut Context<Self>) -> Self {
        let mut subscriptions = vec![cx.observe(&stores.settings, |_, _, cx| cx.notify())];
        match page {
            Page::Policy => subscriptions.push(cx.observe(&stores.proxies, |_, _, cx| cx.notify())),
            Page::Requests => {
                subscriptions.push(cx.observe(&stores.connections, |_, _, cx| cx.notify()))
            }
            Page::Rules => subscriptions.push(cx.observe(&stores.rules, |_, _, cx| cx.notify())),
            Page::Profiles => {
                subscriptions.push(cx.observe(&stores.profiles, |_, _, cx| cx.notify()))
            }
            Page::Logs => subscriptions.push(cx.observe(&stores.logs, |_, _, cx| cx.notify())),
            _ => {}
        }
        Self {
            page,
            telemetry: (page == Page::Overview)
                .then(|| cx.new(|cx| TelemetryPanel::new(stores.clone(), false, cx))),
            stores,
            selected_request: None,
            show_history: false,
            profile_inputs: None,
            profile_rename: None,
            dashboard_requests: false,
            _subscriptions: subscriptions,
        }
    }

    fn requests(&self, locale: Locale, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = self.stores.connections.read(cx).0.clone();
        let entries = if self.show_history {
            &snapshot.history
        } else {
            &snapshot.active
        };
        let count = entries.len();
        let selection = self.selected_request.clone();
        let view = cx.entity().downgrade();
        let history = self.show_history;
        let selected = entries
            .iter()
            .find(|c| Some(&c.id) == selection.as_ref())
            .cloned();
        let stores = self.stores.clone();
        let mut inspector = card(cx)
            .id("request-inspector")
            .w(px(240.))
            .h_full()
            .flex_shrink_0()
            .overflow_y_scroll()
            .p_3()
            .gap_2()
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t(locale, Text::Inspector)),
            );
        if let Some(c) = selected {
            let address = connection_address(&c);
            let rule = if c.rule_payload.is_empty() {
                c.rule
            } else {
                format!("{} · {}", c.rule, c.rule_payload)
            };
            inspector = inspector
                .child(
                    mono(address.clone(), cx)
                        .text_sm()
                        .truncate()
                        .flex_shrink_0(),
                )
                .child(inspector_field(Text::Process, c.process, locale, cx))
                .child(inspector_field(Text::Rules, rule, locale, cx))
                .child(inspector_field(
                    Text::Chain,
                    c.chains.join(" → "),
                    locale,
                    cx,
                ))
                .child(
                    mono(
                        format!("↑ {}  ↓ {}", bytes(c.upload), bytes(c.download)),
                        cx,
                    )
                    .text_sm()
                    .flex_shrink_0(),
                )
                .child(
                    row()
                        .flex_shrink_0()
                        .child(
                            Button::new("copy-address")
                                .ghost()
                                .small()
                                .icon(IconName::Copy)
                                .tooltip(t(locale, Text::CopyAddress))
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        address.clone(),
                                    ))
                                }),
                        )
                        .child(
                            Button::new("disconnect")
                                .small()
                                .disabled(history)
                                .label(t(locale, Text::Disconnect))
                                .on_click(move |_, _, cx| {
                                    stores.send(AppCommand::Disconnect { id: c.id.clone() }, cx)
                                }),
                        ),
                );
        } else {
            inspector = inspector.child(muted(t(locale, Text::SelectRequest), cx));
        }
        let command_stores = self.stores.clone();
        column()
            .size_full()
            .child(
                row()
                    .child(
                        Button::new("active")
                            .small()
                            .ghost()
                            .label(t(locale, Text::Active))
                            .selected(!history)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_history = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("history")
                            .small()
                            .ghost()
                            .label(t(locale, Text::History))
                            .selected(history)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_history = true;
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("disconnect-all")
                            .small()
                            .label(t(locale, Text::DisconnectAll))
                            .on_click(move |_, _, cx| {
                                command_stores.send(AppCommand::DisconnectAll, cx)
                            }),
                    ),
            )
            .child(
                row()
                    .items_start()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        column()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .child(
                                row()
                                    .text_sm()
                                    .px_2()
                                    .child(div().flex_1().min_w_0().child(t(locale, Text::Host)))
                                    .child(div().w(px(100.)).child(t(locale, Text::Process)))
                                    .child(
                                        div()
                                            .w(px(90.))
                                            .text_right()
                                            .child(t(locale, Text::Download)),
                                    ),
                            )
                            .child(
                                uniform_list("requests", count, move |range, _, cx| {
                                    let entries = if history {
                                        &snapshot.history
                                    } else {
                                        &snapshot.active
                                    };
                                    range
                                        .filter_map(|index| entries.get(index))
                                        .map(|c| {
                                            let id = c.id.clone();
                                            let entity = view.clone();
                                            row()
                                                .id(SharedString::from(c.id.clone()))
                                                .h(px(38.))
                                                .w_full()
                                                .px_2()
                                                .text_sm()
                                                .bg(if selection.as_ref() == Some(&c.id) {
                                                    cx.theme().accent
                                                } else {
                                                    cx.theme().background
                                                })
                                                .border_b_1()
                                                .border_color(cx.theme().border)
                                                .cursor_pointer()
                                                .child(
                                                    mono(connection_address(c), cx)
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate(),
                                                )
                                                .child(
                                                    muted(c.process.clone(), cx)
                                                        .w(px(100.))
                                                        .truncate(),
                                                )
                                                .child(
                                                    mono(bytes(c.download), cx)
                                                        .w(px(90.))
                                                        .text_right(),
                                                )
                                                .on_click(move |_, _, cx| {
                                                    let _ = entity.update(cx, |this, cx| {
                                                        this.selected_request = Some(id.clone());
                                                        cx.notify();
                                                    });
                                                })
                                                .test_support()
                                        })
                                        .collect::<Vec<_>>()
                                })
                                .flex_1()
                                .min_h_0()
                                .w_full(),
                            ),
                    )
                    .child(inspector),
            )
            .into_any_element()
    }
}
impl Render for PageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        if self.dashboard_requests {
            return self.requests(locale, cx);
        }
        let state = self.stores.settings.read(cx).snapshot.clone();
        let mut content = column()
            .id("page-content")
            .flex_1()
            .min_w_0()
            .h_full()
            .p_5()
            .overflow_hidden()
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t(locale, self.page.label())),
            );
        if state.mock {
            content = content.child(muted(t(locale, Text::DemoNotice), cx));
        } else if !state.connected {
            content = content.child(muted(t(locale, Text::Waiting), cx));
        }
        if let Some(error) = &state.error {
            content = content.child(muted(format!("{}: {error}", t(locale, Text::Error)), cx));
        }
        if state.busy {
            content = content.child(muted(t(locale, Text::Working), cx));
        }
        if !matches!(self.page, Page::Requests | Page::Rules | Page::Logs) {
            content = content.overflow_y_scroll();
        }
        match self.page {
            Page::Overview => {
                content = content.children(self.telemetry.clone());
                let mut panels = row().items_start().gap_3();
                for (label, hint, icon) in [
                    (Text::Egress, Text::EgressHint, IconName::Globe),
                    (Text::Lan, Text::LanHint, IconName::Network),
                    (Text::Wifi, Text::WifiHint, IconName::Wifi),
                ] {
                    panels = panels.child(
                        card(cx)
                            .flex_1()
                            .child(row().child(Icon::new(icon).small()).child(t(locale, label)))
                            .child(muted(t(locale, hint), cx))
                            .child(muted(t(locale, Text::Planned), cx)),
                    );
                }
                content = content.child(panels);
            }
            Page::Policy => {
                let stores = self.stores.clone();
                content = content.child(
                    row()
                        .child(muted(t(locale, Text::PolicyHint), cx))
                        .child(div().flex_1())
                        .child(
                            Button::new("test-all")
                                .small()
                                .label(t(locale, Text::TestAll))
                                .disabled(state.busy)
                                .on_click(move |_, _, cx| {
                                    stores.send(AppCommand::TestAllDelays, cx)
                                }),
                        ),
                );
                for (index, group) in self.stores.proxies.read(cx).0.groups.iter().enumerate() {
                    let mut nodes = row().flex_wrap();
                    for (i, node) in group.nodes.iter().enumerate() {
                        let stores = self.stores.clone();
                        let g = group.name.clone();
                        let name = node.name.clone();
                        let delay_stores = self.stores.clone();
                        let delay_name = name.clone();
                        nodes = nodes.child(
                            column()
                                .w(px(180.))
                                .gap_1()
                                .child(
                                    Button::new(("node", index * 1000 + i))
                                        .label(node.name.clone())
                                        .w_full()
                                        .selected(group.selected == node.name)
                                        .on_click(move |_, _, cx| {
                                            stores.send(
                                                AppCommand::SelectProxy {
                                                    group: g.clone(),
                                                    node: name.clone(),
                                                },
                                                cx,
                                            )
                                        }),
                                )
                                .child(
                                    row()
                                        .child(muted(node.protocol.clone(), cx))
                                        .child(div().flex_1())
                                        .child(
                                            mono(
                                                node.delay_ms
                                                    .map_or("—".into(), |d| format!("{d} ms")),
                                                cx,
                                            )
                                            .text_sm(),
                                        ),
                                )
                                .child(
                                    Button::new(("delay", index * 1000 + i))
                                        .ghost()
                                        .small()
                                        .label(t(locale, Text::TestDelay))
                                        .on_click(move |_, _, cx| {
                                            delay_stores.send(
                                                AppCommand::TestDelay {
                                                    name: delay_name.clone(),
                                                },
                                                cx,
                                            )
                                        }),
                                ),
                        );
                    }
                    content = content.child(
                        card(cx)
                            .child(
                                row()
                                    .child(group.name.clone())
                                    .child(muted(group.kind.clone(), cx)),
                            )
                            .child(nodes),
                    );
                }
            }
            Page::Requests => content = content.child(self.requests(locale, cx)),
            Page::Rules => {
                let data = self.stores.rules.read(cx).0.clone();
                content = content.child(muted(t(locale, Text::RulesHint), cx)).child(
                    uniform_list("rules", data.rules.len(), move |range, _, cx| {
                        range
                            .filter_map(|i| data.rules.get(i))
                            .map(|r| {
                                row()
                                    .h(px(36.))
                                    .text_sm()
                                    .border_b_1()
                                    .border_color(cx.theme().border)
                                    .child(mono(r.kind.clone(), cx).w(px(180.)))
                                    .child(mono(r.payload.clone(), cx).flex_1())
                                    .child(r.policy.clone())
                            })
                            .collect::<Vec<_>>()
                    })
                    .size_full(),
                );
            }
            Page::Profiles => {
                content = content.child(muted(t(locale, Text::ProfilesHint), cx));
                let (name, source) = self
                    .profile_inputs
                    .get_or_insert_with(|| {
                        (
                            cx.new(|cx| InputState::new(window, cx)),
                            cx.new(|cx| InputState::new(window, cx)),
                        )
                    })
                    .clone();
                let stores = self.stores.clone();
                content = content.child(
                    card(cx)
                        .child(
                            row()
                                .child(
                                    column()
                                        .w(px(160.))
                                        .gap_1()
                                        .child(muted(t(locale, Text::Name), cx))
                                        .child(Input::new(&name)),
                                )
                                .child(
                                    column()
                                        .flex_1()
                                        .gap_1()
                                        .child(muted(t(locale, Text::Source), cx))
                                        .child(Input::new(&source)),
                                ),
                        )
                        .child(
                            Button::new("import")
                                .small()
                                .label(t(locale, Text::Import))
                                .disabled(state.mock || state.busy)
                                .on_click(move |_, _, cx| {
                                    stores.send(
                                        AppCommand::ImportProfile {
                                            name: name.read(cx).value().to_string(),
                                            source: source.read(cx).value().to_string(),
                                        },
                                        cx,
                                    )
                                }),
                        ),
                );
                let profiles = self.stores.profiles.read(cx).0.clone();
                for (index, profile) in profiles.profiles.iter().enumerate() {
                    let selected = profiles.selected.as_ref() == Some(&profile.id);
                    let stores = self.stores.clone();
                    let id = profile.id.clone();
                    let mut profile_card = card(cx).child(
                        row()
                            .child(profile.name.clone())
                            .child(muted(profile.source.clone(), cx))
                            .child(div().flex_1())
                            .child(
                                Button::new(("activate", index))
                                    .small()
                                    .label(t(
                                        locale,
                                        if selected {
                                            Text::Selected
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
                    if let Some(usage) = &profile.subscription {
                        profile_card = profile_card.child(
                            row().child(muted(t(locale, Text::Usage), cx)).child(mono(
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
                    let refresh_id = profile.id.clone();
                    let remove_id = profile.id.clone();
                    let rename_id = profile.id.clone();
                    let profile_name = profile.name.clone();
                    let mut actions = row().child(
                        Button::new(("rename", index))
                            .ghost()
                            .small()
                            .label(t(locale, Text::Rename))
                            .disabled(state.mock || state.busy)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let input = cx.new(|cx| {
                                    InputState::new(window, cx).default_value(profile_name.clone())
                                });
                                this.profile_rename = Some((rename_id.clone(), input));
                                cx.notify();
                            })),
                    );
                    if profile.refreshable {
                        let stores = stores.clone();
                        actions = actions.child(
                            Button::new(("refresh-profile", index))
                                .ghost()
                                .small()
                                .label(t(locale, Text::Refresh))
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
                                .label(t(locale, Text::Remove))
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
                                .child(div().flex_1().child(Input::new(&input)))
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
                    content = content.child(profile_card);
                }
                content = content.child(
                    card(cx)
                        .child(t(locale, Text::EditorHint))
                        .child(muted(t(locale, Text::Planned), cx)),
                );
            }
            Page::Logs => {
                let data = self.stores.logs.read(cx).0.clone();
                let stores = self.stores.clone();
                content = content
                    .child(
                        row()
                            .child(muted(t(locale, Text::LogsHint), cx))
                            .child(div().flex_1())
                            .child(
                                Button::new("clear")
                                    .small()
                                    .label(t(locale, Text::Clear))
                                    .on_click(move |_, _, cx| {
                                        stores.send(AppCommand::ClearLogs, cx)
                                    }),
                            ),
                    )
                    .child(
                        uniform_list("logs", data.entries.len(), move |range, _, cx| {
                            range
                                .filter_map(|i| data.entries.get(i))
                                .map(|e| {
                                    row()
                                        .h(px(28.))
                                        .text_sm()
                                        .child(
                                            mono(format!("{:06}  {}", e.sequence, e.level), cx)
                                                .w(px(140.)),
                                        )
                                        .child(mono(e.message.clone(), cx))
                                })
                                .collect::<Vec<_>>()
                        })
                        .size_full(),
                    );
            }
            Page::Settings => {
                let start_stores = self.stores.clone();
                let stop_stores = self.stores.clone();
                let refresh_stores = self.stores.clone();
                content = content
                    .child(
                        card(cx).child(t(locale, Text::Appearance)).child(
                            row()
                                .child(
                                    Button::new("theme")
                                        .small()
                                        .icon(IconName::SunMoon)
                                        .label(t(locale, Text::Theme))
                                        .on_click(|_, window, cx| theme_toggle(window, cx)),
                                )
                                .child(
                                    Button::new("locale")
                                        .small()
                                        .icon(IconName::Languages)
                                        .label(t(locale, Text::Language))
                                        .on_click(|_, _, cx| locale_toggle(cx)),
                                ),
                        ),
                    )
                    .child(
                        card(cx)
                            .child(t(locale, Text::Core))
                            .child(muted(t(locale, Text::SidecarHint), cx))
                            .child(mono(state.core_version.clone(), cx)),
                    )
                    .child(
                        row()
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
                                    .label(t(locale, Text::Refresh))
                                    .disabled(state.busy)
                                    .on_click(move |_, _, cx| {
                                        refresh_stores.send(AppCommand::Refresh, cx)
                                    }),
                            ),
                    )
                    .child(
                        card(cx)
                            .child(t(locale, Text::Data))
                            .child(muted(t(locale, Text::DataHint), cx)),
                    );
            }
        }
        content.into_any_element()
    }
}
