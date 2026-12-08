use super::{
    RequestsView, TelemetryPanel, bytes, column, control, data_text, muted,
    network_tools::{DnsTools, Logs},
    rate, row, segment_control, segment_group, status_dot, window_options,
};
use crate::{
    i18n::{Locale, Text, t},
    stores::AppStores,
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Icon, Selectable, Sizable, TitleBar,
        button::{Button, ButtonVariants},
    },
    *,
};
use vela_domain::{AppCommand, ConnectionSnapshot, DashboardPlacement, TrafficRank};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum DashboardTab {
    #[default]
    Requests,
    Traffic,
    Dns,
    Logs,
}

impl DashboardTab {
    const ALL: [(Self, Text, IconName); 4] = [
        (Self::Requests, Text::Requests, IconName::ArrowLeftRight),
        (
            Self::Traffic,
            Text::TrafficStatistics,
            IconName::ChartSpline,
        ),
        (Self::Dns, Text::DnsTools, IconName::Globe),
        (Self::Logs, Text::Logs, IconName::SquareTerminal),
    ];
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum TrafficDimension {
    #[default]
    Process,
    Domain,
    Policy,
}

impl TrafficDimension {
    const ALL: [(Self, Text); 3] = [
        (Self::Process, Text::ByProcess),
        (Self::Domain, Text::ByDomain),
        (Self::Policy, Text::ByPolicy),
    ];

    fn ranking(self, snapshot: &ConnectionSnapshot) -> &[TrafficRank] {
        match self {
            Self::Process => &snapshot.by_process,
            Self::Domain => &snapshot.by_domain,
            Self::Policy => &snapshot.by_policy,
        }
    }
}

#[derive(Default)]
struct DashboardState {
    handle: Option<AnyWindowHandle>,
    view: Option<WeakEntity<DashboardWindow>>,
    process_to_open: Option<String>,
    bounds: Option<WindowBounds>,
    opening: bool,
    pinned: bool,
    tab: DashboardTab,
    traffic_dimension: TrafficDimension,
}
impl Global for DashboardState {}

pub fn dashboard_open(cx: &App) -> bool {
    cx.try_global::<DashboardState>()
        .and_then(|state| state.handle)
        .is_some_and(|handle| cx.windows().contains(&handle))
}

pub fn open_dashboard(cx: &mut App) {
    open_dashboard_with_process(None, cx);
}

pub fn open_process_dashboard(process: String, cx: &mut App) {
    open_dashboard_with_process(Some(process), cx);
}

fn open_dashboard_with_process(process: Option<String>, cx: &mut App) {
    if !cx.has_global::<DashboardState>() {
        let stores = cx.global::<AppStores>();
        let placement = stores.settings.read(cx).snapshot.dashboard;
        let (bounds, pinned) = placement.map_or((None, false), |placement| {
            let position = point(px(placement.origin[0]), px(placement.origin[1]));
            let rectangle = Bounds {
                origin: position,
                size: size(px(placement.size[0]), px(placement.size[1])),
            };
            let title_center = point(position.x + rectangle.size.width / 2., position.y + px(20.));
            let visible = cx
                .displays()
                .iter()
                .any(|display| display.bounds().contains(&title_center));
            (
                visible.then_some(WindowBounds::Windowed(rectangle)),
                placement.pinned,
            )
        });
        cx.set_global(DashboardState {
            bounds,
            pinned,
            ..Default::default()
        });
    }
    if let Some(process) = process {
        cx.global_mut::<DashboardState>().process_to_open = Some(process);
    }
    let state = cx.global::<DashboardState>();
    if state.opening {
        return;
    }
    let pinned = state.pinned;
    let handle = state.handle;
    cx.activate(true);
    if let Some(handle) = handle
        && cx.windows().contains(&handle)
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        select_pending_process(cx);
        return;
    }
    if handle.is_some() {
        let state = cx.global_mut::<DashboardState>();
        state.handle = None;
        state.view = None;
    }
    create_dashboard(pinned, None, cx);
}

fn select_pending_process(cx: &mut App) {
    let state = cx.global_mut::<DashboardState>();
    if let Some(view) = state.view.as_ref().and_then(WeakEntity::upgrade)
        && let Some(process) = state.process_to_open.take()
    {
        state.tab = DashboardTab::Requests;
        view.update(cx, |view, cx| {
            view.tab = DashboardTab::Requests;
            view.requests
                .update(cx, |requests, cx| requests.select_process(process, cx));
            cx.notify();
        });
    }
}

pub fn save_dashboard_placement(cx: &mut App) {
    if let Some(handle) = cx
        .try_global::<DashboardState>()
        .and_then(|state| state.handle)
    {
        let _ = handle.update(cx, |_, window, cx| remember_window(window, cx));
    }
}

fn remember_window(window: &mut Window, cx: &mut App) {
    let state = cx.global_mut::<DashboardState>();
    if state.handle != Some(window.window_handle()) {
        return;
    }
    let bounds = window.window_bounds().get_bounds();
    state.bounds = Some(WindowBounds::Windowed(bounds));
    let placement = DashboardPlacement {
        origin: [bounds.origin.x.into(), bounds.origin.y.into()],
        size: [bounds.size.width.into(), bounds.size.height.into()],
        pinned: state.pinned,
    };
    if placement.valid() {
        let stores = cx.global::<AppStores>();
        let _ = stores
            .runtime
            .send(AppCommand::RememberDashboard(placement));
    }
}

fn create_dashboard(pinned: bool, replace: Option<AnyWindowHandle>, cx: &mut App) {
    let state = cx.global_mut::<DashboardState>();
    if state.opening {
        return;
    }
    state.opening = true;
    let (bounds, tab, traffic_dimension) = (state.bounds, state.tab, state.traffic_dimension);
    let stores = cx.global::<AppStores>().clone();
    let mut options = window_options(true, cx);
    options.window_bounds = bounds.or(options.window_bounds);
    options.kind = if pinned {
        WindowKind::Floating
    } else {
        WindowKind::Normal
    };
    let title = format!("Vela {}", t(stores.locale(cx), Text::Dashboard));
    let task = gpui_kit::open_window(options, cx, move |window, cx| {
        window.set_window_title(&title);
        window.on_window_should_close(cx, |window, cx| {
            remember_window(window, cx);
            true
        });
        crate::stores::track_window_visibility(window, cx);
        cx.new(|cx| DashboardWindow::new(stores, tab, traffic_dimension, pinned, window, cx))
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            let state = cx.global_mut::<DashboardState>();
            state.opening = false;
            match result {
                Ok((handle, view)) => {
                    state.handle = Some(handle);
                    state.view = Some(view.downgrade());
                    state.pinned = pinned;
                    select_pending_process(cx);
                    if let Some(previous) = replace {
                        let _ = previous.update(cx, |_, window, _| window.remove_window());
                        save_dashboard_placement(cx);
                    }
                    cx.activate(true);
                    let _ = handle.update(cx, |_, window, _| window.activate_window());
                }
                Err(error) => {
                    let stores = cx.global::<AppStores>().clone();
                    stores.settings.update(cx, |store, cx| {
                        std::sync::Arc::make_mut(&mut store.snapshot).error =
                            Some(error.to_string());
                        cx.notify();
                    });
                }
            }
        });
    })
    .detach();
}

struct DashboardWindow {
    stores: AppStores,
    telemetry: Entity<TelemetryPanel>,
    requests: Entity<RequestsView>,
    dns: Entity<DnsTools>,
    logs: Option<Entity<Logs>>,
    status: Entity<DashboardStatus>,
    tab: DashboardTab,
    traffic_dimension: TrafficDimension,
    pinned: bool,
    _subscriptions: Vec<Subscription>,
}

impl DashboardWindow {
    fn new(
        stores: AppStores,
        tab: DashboardTab,
        traffic_dimension: TrafficDimension,
        pinned: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
            cx.observe(&stores.connections, |this, _, cx| {
                if this.tab == DashboardTab::Traffic {
                    cx.notify();
                }
            }),
            cx.observe_window_activation(window, |_, window, cx| {
                crate::stores::record_window_activation(window, cx);
            }),
            cx.observe_window_bounds(window, |_, window, cx| {
                let state = cx.global_mut::<DashboardState>();
                if !state.opening
                    && state.handle == Some(window.window_handle())
                    && let WindowBounds::Windowed(bounds) = window.window_bounds()
                {
                    state.bounds = Some(WindowBounds::Windowed(bounds));
                }
            }),
        ];
        Self {
            telemetry: cx.new(|cx| TelemetryPanel::new(stores.clone(), true, cx)),
            requests: cx.new(|cx| RequestsView::dashboard(stores.clone(), cx)),
            dns: cx.new(|cx| DnsTools::new(stores.clone(), cx)),
            logs: None,
            status: cx.new(|cx| DashboardStatus::new(stores.clone(), cx)),
            stores,
            tab,
            traffic_dimension,
            pinned,
            _subscriptions: subscriptions,
        }
    }

    fn ranking(&self, locale: Locale, cx: &App) -> AnyElement {
        let tab = self.traffic_dimension;
        let snapshot = self.stores.connections.read(cx).0.clone();
        let count = tab.ranking(&snapshot).len();
        if count == 0 {
            return muted(t(locale, Text::Empty), cx).p_2().into_any_element();
        }
        let label = TrafficDimension::ALL
            .iter()
            .find_map(|&(value, label)| (value == tab).then_some(label))
            .map_or("", |label| t(locale, label));
        column()
            .size_full()
            .id("dashboard-ranking-panel")
            .gap_0()
            .border_1()
            .border_color(cx.theme().border)
            .rounded(px(9.))
            .overflow_hidden()
            .bg(cx.theme().group_box)
            .child(
                rank_row(cx)
                    .text_size(px(13.5))
                    .font_weight(FontWeight::MEDIUM)
                    .bg(cx.theme().list_head)
                    .text_color(cx.theme().muted_foreground)
                    .child(div().flex_1().child(label))
                    .child(
                        div()
                            .w(px(76.))
                            .text_right()
                            .truncate()
                            .child(t(locale, Text::ConnectionsCount)),
                    )
                    .child(
                        div()
                            .w(px(105.))
                            .text_right()
                            .child(t(locale, Text::Upload)),
                    )
                    .child(
                        div()
                            .w(px(105.))
                            .text_right()
                            .child(t(locale, Text::Download)),
                    )
                    .child(
                        div()
                            .w(px(105.))
                            .text_right()
                            .child(t(locale, Text::TotalTraffic)),
                    ),
            )
            .child(
                uniform_list("dashboard-ranking", count, move |range, _, cx| {
                    let ranking = tab.ranking(&snapshot);
                    range
                        .filter_map(|index| ranking.get(index).map(|entry| (index, entry)))
                        .map(|(index, entry)| {
                            let name = if entry.name.is_empty() {
                                t(locale, Text::Unknown)
                            } else {
                                &entry.name
                            };
                            let bg = if index.is_multiple_of(2) {
                                cx.theme().colors.list
                            } else {
                                cx.theme().list_even
                            };
                            rank_row(cx)
                                .text_size(px(14.5))
                                .bg(bg)
                                .hover(|r| r.bg(cx.theme().list_hover))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .child(SharedString::from(name.to_owned())),
                                )
                                .child(
                                    data_text(entry.connections.to_string(), cx)
                                        .w(px(76.))
                                        .text_right(),
                                )
                                .child(data_text(bytes(entry.upload), cx).w(px(105.)).text_right())
                                .child(
                                    data_text(bytes(entry.download), cx)
                                        .w(px(105.))
                                        .text_right(),
                                )
                                .child(
                                    data_text(bytes(entry.total()), cx)
                                        .w(px(105.))
                                        .text_right()
                                        .font_weight(FontWeight::SEMIBOLD),
                                )
                        })
                        .collect()
                })
                .flex_1()
                .min_h_0()
                .w_full(),
            )
            .test_support()
            .into_any_element()
    }
}

fn rank_row(cx: &App) -> Div {
    row()
        .w_full()
        .px_3()
        .h(px(40.))
        .border_b_1()
        .border_color(cx.theme().border)
}

struct DashboardStatus {
    stores: AppStores,
    _subscriptions: Vec<Subscription>,
}

impl DashboardStatus {
    fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.telemetry, |_, _, cx| cx.notify()),
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
        ];
        Self {
            stores,
            _subscriptions: subscriptions,
        }
    }
}

impl Render for DashboardStatus {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let state = &self.stores.settings.read(cx).snapshot;
        let telemetry = &self.stores.telemetry.read(cx).0;
        let theme = cx.theme();
        row()
            .h(px(36.))
            .flex_none()
            .px_3p5()
            .gap_3()
            .border_t_1()
            .border_color(theme.status_bar_border)
            .bg(theme.status_bar)
            .text_size(px(13.5))
            .text_color(theme.muted_foreground)
            .child(status_dot(state.connected, cx))
            .child(div().min_w_0().truncate().child(t(
                locale,
                if state.mock {
                    Text::DemoNotice
                } else if state.connected {
                    Text::Connected
                } else {
                    Text::Disconnected
                },
            )))
            .child(div().flex_1())
            .child(
                data_text(format!("↓ {}", rate(telemetry.traffic.download)), cx)
                    .text_color(theme.chart_1),
            )
            .child(
                data_text(format!("↑ {}", rate(telemetry.traffic.upload)), cx)
                    .text_color(theme.chart_2),
            )
            .child(div().h(px(12.)).w(px(1.)).bg(theme.border))
            .child(t(locale, Text::Connections))
            .child(
                data_text(telemetry.active_connections.to_string(), cx)
                    .text_color(theme.foreground),
            )
    }
}

impl Render for DashboardWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let pinned = self.pinned;
        let mut tabs = row()
            .h(px(46.))
            .flex_none()
            .gap_2()
            .px_3p5()
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().title_bar);
        for (index, (tab, label, icon)) in DashboardTab::ALL.into_iter().enumerate() {
            let selected = self.tab == tab;
            tabs = tabs.child(
                Button::new(("dashboard-tab", index))
                    .icon(icon)
                    .text_size(px(14.))
                    .custom(control(cx, selected, cx.theme().accent_foreground))
                    .label(t(locale, label))
                    .selected(selected)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.tab = tab;
                        cx.global_mut::<DashboardState>().tab = tab;
                        cx.notify();
                    })),
            );
        }
        let content = match self.tab {
            DashboardTab::Requests => self.requests.clone().into_any_element(),
            DashboardTab::Traffic => {
                let mut dimensions = segment_group(cx);
                for (index, (dimension, label)) in TrafficDimension::ALL.into_iter().enumerate() {
                    let selected = self.traffic_dimension == dimension;
                    dimensions = dimensions.child(
                        Button::new(("traffic-dimension", index))
                            .small()
                            .label(t(locale, label))
                            .selected(selected)
                            .custom(segment_control(cx, selected))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.traffic_dimension = dimension;
                                cx.global_mut::<DashboardState>().traffic_dimension = dimension;
                                cx.notify();
                            })),
                    );
                }
                column()
                    .size_full()
                    .min_h_0()
                    .p_3()
                    .gap_2()
                    .child(div().flex_none().child(self.telemetry.clone()))
                    .child(row().flex_none().child(dimensions))
                    .child(div().min_h_0().flex_1().child(self.ranking(locale, cx)))
                    .into_any_element()
            }
            DashboardTab::Dns => column()
                .size_full()
                .min_h_0()
                .p_3()
                .child(self.dns.clone())
                .into_any_element(),
            DashboardTab::Logs => {
                let logs = self
                    .logs
                    .get_or_insert_with(|| cx.new(|cx| Logs::new(self.stores.clone(), cx)));
                column()
                    .size_full()
                    .min_h_0()
                    .p_3()
                    .child(logs.clone())
                    .into_any_element()
            }
        };
        column()
            .size_full()
            .gap_0()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                TitleBar::new()
                    .h(px(40.))
                    .border_b_1()
                    .border_color(cx.theme().title_bar_border)
                    .child(
                        row()
                            .w_full()
                            .gap_2()
                            .pr_2()
                            .child(
                                Icon::new(IconName::Gauge)
                                    .small()
                                    .text_color(cx.theme().chart_1),
                            )
                            .child(
                                div()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t(locale, Text::Dashboard)),
                            )
                            .child(div().flex_1())
                            .child(
                                Button::new("dashboard-pin")
                                    .small()
                                    .ghost()
                                    .selected(pinned)
                                    .icon(if pinned {
                                        IconName::PinOff
                                    } else {
                                        IconName::Pin
                                    })
                                    .tooltip(t(
                                        locale,
                                        if pinned {
                                            Text::UnpinDashboard
                                        } else {
                                            Text::PinDashboard
                                        },
                                    ))
                                    .on_click(move |_, window, cx| {
                                        cx.global_mut::<DashboardState>().bounds =
                                            Some(window.window_bounds());
                                        create_dashboard(!pinned, Some(window.window_handle()), cx);
                                    }),
                            ),
                    ),
            )
            .child(tabs)
            .child(column().gap_0().flex_1().min_h_0().child(content))
            .child(self.status.clone())
    }
}
