use super::{
    DragBar, RequestsView, bytes,
    capture::CaptureView,
    column, data_text, muted,
    network_tools::{DnsTools, Logs},
    rate, row, segment_group, segment_tab, status_dot,
    telemetry::TelemetryPanel,
    window_options,
};
use crate::{
    i18n::{Locale, Text, t},
    stores::AppStores,
    tokens::{height, radius},
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Selectable, Sizable,
        button::{Button, ButtonCustomVariant, ButtonVariants},
        menu::DropdownMenu,
        resizable::{h_resizable, resizable_panel},
    },
    prelude::FluentBuilder as _,
    *,
};
use std::sync::Arc;
use vela_domain::{
    AppCommand, ConnectionSnapshot, DashboardColumns, DashboardPlacement, TrafficRank,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum DashboardTab {
    #[default]
    RecentRequests,
    ActiveConnections,
    Capture,
    Traffic,
    Dns,
    Logs,
}

impl DashboardTab {
    const ALL: [(Self, Text); 6] = [
        (Self::RecentRequests, Text::RecentRequests),
        (Self::ActiveConnections, Text::Active),
        (Self::Capture, Text::CaptureMitm),
        (Self::Traffic, Text::TrafficStatistics),
        (Self::Dns, Text::DnsTools),
        (Self::Logs, Text::Logs),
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
    columns: DashboardColumns,
    tab: DashboardTab,
    traffic_dimension: TrafficDimension,
    external_launcher: Option<Arc<dyn Fn(Option<String>) -> bool + Send + Sync>>,
    external_open_check: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
}
impl Global for DashboardState {}

pub(super) fn current_dashboard_columns(cx: &App) -> Option<DashboardColumns> {
    cx.try_global::<DashboardState>()
        .map(|state| state.columns.clone().normalized())
}

pub(super) fn remember_dashboard_columns(columns: DashboardColumns, cx: &mut App) {
    let columns = columns.normalized();
    if cx.has_global::<DashboardState>() {
        cx.global_mut::<DashboardState>().columns = columns;
    }
    save_dashboard_placement(cx);
}

pub fn set_dashboard_external_hooks(
    launcher: Arc<dyn Fn(Option<String>) -> bool + Send + Sync>,
    open_check: Arc<dyn Fn() -> bool + Send + Sync>,
    cx: &mut App,
) {
    if !cx.has_global::<DashboardState>() {
        cx.set_global(DashboardState::default());
    }
    let state = cx.global_mut::<DashboardState>();
    state.external_launcher = Some(launcher);
    state.external_open_check = Some(open_check);
}

pub fn dashboard_open(cx: &App) -> bool {
    cx.try_global::<DashboardState>().is_some_and(|state| {
        state
            .handle
            .is_some_and(|handle| cx.windows().contains(&handle))
            || state
                .external_open_check
                .as_ref()
                .is_some_and(|check| check())
    })
}

pub fn open_dashboard(cx: &mut App) {
    open_dashboard_with_process(None, cx);
}

pub fn open_process_dashboard(process: String, cx: &mut App) {
    open_dashboard_with_process(Some(process), cx);
}

fn open_dashboard_with_process(process: Option<String>, cx: &mut App) {
    if let Some(launcher) = cx
        .try_global::<DashboardState>()
        .and_then(|state| state.external_launcher.clone())
        && launcher(process.clone())
    {
        return;
    }
    if !cx.has_global::<DashboardState>() {
        let stores = cx.global::<AppStores>();
        let placement = stores.settings.read(cx).snapshot.dashboard.clone();
        let (bounds, pinned, columns) = placement.map_or_else(
            || (None, false, DashboardColumns::default()),
            |placement| {
                let position = point(px(placement.origin[0]), px(placement.origin[1]));
                let rectangle = Bounds {
                    origin: position,
                    size: size(px(placement.size[0]), px(placement.size[1])),
                };
                let title_center =
                    point(position.x + rectangle.size.width / 2., position.y + px(20.));
                let visible = cx
                    .displays()
                    .iter()
                    .any(|display| display.bounds().contains(&title_center));
                (
                    visible.then_some(WindowBounds::Windowed(rectangle)),
                    placement.pinned,
                    placement.columns.normalized(),
                )
            },
        );
        cx.set_global(DashboardState {
            bounds,
            pinned,
            columns,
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
        state.tab = DashboardTab::ActiveConnections;
        view.update(cx, |view, cx| {
            view.tab = DashboardTab::ActiveConnections;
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
        columns: state.columns.clone().normalized(),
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
    capture: Option<Entity<CaptureView>>,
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
        let requests = cx.new(|cx| RequestsView::dashboard(stores.clone(), cx));
        let subscriptions = vec![
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
            cx.observe(&stores.connections, |_, _, cx| cx.notify()),
            cx.observe(&requests, |_, _, cx| cx.notify()),
            cx.observe_window_activation(window, |view, window, cx| {
                crate::stores::record_window_activation(window, cx);
                if window.is_window_active()
                    && let Some(process) = vela_runtime::take_dashboard_process_focus()
                {
                    view.tab = DashboardTab::ActiveConnections;
                    cx.global_mut::<DashboardState>().tab = DashboardTab::ActiveConnections;
                    view.requests.update(cx, |requests, cx| {
                        requests.select_process(process, cx);
                    });
                    cx.notify();
                }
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
            requests,
            capture: None,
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
                    .text_size(crate::tokens::text::COMPACT)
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
                                .text_size(crate::tokens::text::BODY)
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
                                        .whitespace_nowrap()
                                        .text_right(),
                                )
                                .child(
                                    data_text(bytes(entry.upload), cx)
                                        .w(px(105.))
                                        .whitespace_nowrap()
                                        .text_right(),
                                )
                                .child(
                                    data_text(bytes(entry.download), cx)
                                        .w(px(105.))
                                        .whitespace_nowrap()
                                        .text_right(),
                                )
                                .child(
                                    data_text(bytes(entry.total()), cx)
                                        .w(px(105.))
                                        .whitespace_nowrap()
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
            .flex_1()
            .min_w_0()
            .gap_3()
            .text_size(crate::tokens::text::COMPACT)
            .text_color(theme.muted_foreground)
            .child(div().flex_1())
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
            .child(div().h(px(12.)).w(px(1.)).bg(theme.border))
            .child(
                data_text(format!("↓ {}", rate(telemetry.traffic.download)), cx)
                    .flex_none()
                    .whitespace_nowrap()
                    .text_color(theme.chart_1),
            )
            .child(
                data_text(format!("↑ {}", rate(telemetry.traffic.upload)), cx)
                    .flex_none()
                    .whitespace_nowrap()
                    .text_color(theme.chart_2),
            )
            .child(div().h(px(12.)).w(px(1.)).bg(theme.border))
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .child(t(locale, Text::Connections)),
            )
            .child(
                data_text(telemetry.active_connections.to_string(), cx)
                    .flex_none()
                    .whitespace_nowrap()
                    .text_color(theme.foreground),
            )
    }
}

impl Render for DashboardWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let pinned = self.pinned;
        let on_requests = matches!(
            self.tab,
            DashboardTab::RecentRequests | DashboardTab::ActiveConnections
        );
        let filter_input = on_requests.then(|| {
            self.requests.update(cx, |requests, cx| {
                requests.dashboard_filter_input(locale, window, cx)
            })
        });
        let inspector_open = self.requests.read(cx).inspector_open();
        let paused = self.requests.read(cx).is_paused();
        let requests_for_sidebar = self.requests.clone();
        let sidebar_content =
            requests_for_sidebar.update(cx, |requests, cx| requests.dashboard_sidebar(locale, cx));
        let capture_entity = (self.tab == DashboardTab::Capture).then(|| {
            self.capture
                .get_or_insert_with(|| cx.new(|cx| CaptureView::new(self.stores.clone(), true, cx)))
                .clone()
        });
        let logs_entity = (self.tab == DashboardTab::Logs).then(|| {
            self.logs
                .get_or_insert_with(|| cx.new(|cx| Logs::new(self.stores.clone(), cx)))
                .clone()
        });
        let theme = cx.theme().clone();
        let mut nav_tabs = row().h_full().gap_1().items_center();
        for (index, (tab, label)) in DashboardTab::ALL.into_iter().enumerate() {
            let selected = self.tab == tab;
            let tab_variant = ButtonCustomVariant::new(cx)
                .color(theme.transparent)
                .foreground(if selected {
                    theme.foreground
                } else {
                    theme.muted_foreground
                })
                .hover_foreground(theme.foreground)
                .hover(if selected {
                    theme.transparent
                } else {
                    theme.list_hover
                })
                .active(theme.list_hover);
            nav_tabs = nav_tabs.child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .relative()
                    .child(
                        Button::new(("dashboard-tab", index))
                            .small()
                            .h(px(30.))
                            .px_2p5()
                            .rounded(px(6.))
                            .text_size(crate::tokens::text::BODY)
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .custom(tab_variant)
                            .label(t(locale, label))
                            .selected(selected)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.tab = tab;
                                cx.global_mut::<DashboardState>().tab = tab;
                                if matches!(
                                    tab,
                                    DashboardTab::RecentRequests | DashboardTab::ActiveConnections
                                ) {
                                    let recent = tab == DashboardTab::RecentRequests;
                                    view.requests
                                        .update(cx, |requests, cx| requests.set_recent(recent, cx));
                                }
                                cx.notify();
                            })),
                    )
                    .when(selected, |slot| {
                        slot.child(
                            div()
                                .absolute()
                                .left_2()
                                .right_2()
                                .bottom_0()
                                .h(px(2.))
                                .rounded_full()
                                .bg(theme.primary),
                        )
                    }),
            );
        }

        let left_sidebar = column()
            .size_full()
            .gap_0()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .child(
                DragBar::new("dashboard-sidebar-drag")
                    .w_full()
                    .h(px(46.))
                    .flex_none(),
            )
            .child(sidebar_content);

        let requests_for_columns = self.requests.clone();
        let requests_for_inspector = self.requests.clone();
        let requests_for_pause = self.requests.clone();
        let requests_for_clear = self.requests.clone();

        let top_toolbar = DragBar::new("dashboard-toolbar-drag")
            .w_full()
            .h(px(46.))
            .flex_none()
            .px_3p5()
            .gap_2()
            .border_b_1()
            .border_color(theme.title_bar_border)
            .bg(theme.title_bar)
            .child(nav_tabs)
            .child(div().flex_1().min_w(px(12.)))
            .when_some(filter_input, |bar, input| {
                bar.child(
                    div()
                        .w(px(200.))
                        .h(height::CONTROL_MD)
                        .px_2()
                        .flex()
                        .items_center()
                        .rounded(radius::PANEL)
                        .bg(theme.group_box)
                        .border_1()
                        .border_color(theme.border)
                        .child(div().flex_1().min_w_0().child(input)),
                )
            })
            .when(on_requests, |bar| {
                let columns_label = t(locale, Text::Columns);
                let inspector_label = t(locale, Text::ToggleInspector);
                bar.child(
                    Button::new("dashboard-columns-menu")
                        .small()
                        .ghost()
                        .icon(IconName::Columns3Cog)
                        .tooltip(columns_label)
                        .accessibility_label(columns_label)
                        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
                            RequestsView::columns_menu(
                                requests_for_columns.clone(),
                                locale,
                                menu,
                                cx,
                            )
                        }),
                )
                .child(
                    Button::new("dashboard-inspector-toggle")
                        .small()
                        .ghost()
                        .selected(inspector_open)
                        .icon(IconName::PanelRight)
                        .tooltip(inspector_label)
                        .accessibility_label(inspector_label)
                        .on_click(move |_, _, cx| {
                            requests_for_inspector
                                .update(cx, |requests, cx| requests.toggle_inspector(cx));
                        }),
                )
            })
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
                        cx.global_mut::<DashboardState>().bounds = Some(window.window_bounds());
                        create_dashboard(!pinned, Some(window.window_handle()), cx);
                    }),
            );

        let content = match self.tab {
            DashboardTab::RecentRequests | DashboardTab::ActiveConnections => {
                self.requests.clone().into_any_element()
            }
            DashboardTab::Capture => column()
                .size_full()
                .min_h_0()
                .p_3()
                .children(capture_entity)
                .into_any_element(),
            DashboardTab::Traffic => {
                let mut dimensions = segment_group(cx);
                for (index, (dimension, label)) in TrafficDimension::ALL.into_iter().enumerate() {
                    let selected = self.traffic_dimension == dimension;
                    dimensions = dimensions.child(
                        segment_tab(("traffic-dimension", index), t(locale, label), selected, cx)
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
            DashboardTab::Logs => column()
                .size_full()
                .min_h_0()
                .p_3()
                .children(logs_entity)
                .into_any_element(),
        };

        let bottom_bar = row()
            .w_full()
            .h(px(38.))
            .flex_none()
            .px_3()
            .gap_2()
            .border_t_1()
            .border_color(theme.status_bar_border)
            .bg(theme.status_bar)
            .when(on_requests, |bar| {
                bar.child(
                    Button::new("dashboard-clear")
                        .small()
                        .label(t(locale, Text::Clear))
                        .on_click(move |_, _, cx| {
                            requests_for_clear
                                .update(cx, |requests, cx| requests.clear_requests(cx));
                        }),
                )
                .child(
                    Button::new("dashboard-pause")
                        .small()
                        .selected(paused)
                        .label(t(locale, if paused { Text::Resume } else { Text::Pause }))
                        .on_click(move |_, _, cx| {
                            requests_for_pause.update(cx, |requests, cx| requests.toggle_pause(cx));
                        }),
                )
            })
            .child(self.status.clone());

        let right_pane = column()
            .size_full()
            .min_w_0()
            .gap_0()
            .bg(theme.colors.list)
            .text_color(theme.foreground)
            .child(top_toolbar)
            .child(column().gap_0().flex_1().min_h_0().child(content))
            .child(bottom_bar);

        let max_sidebar = (window.viewport_size().width * 0.34).clamp(px(190.), px(380.));
        div()
            .size_full()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(
                h_resizable("dashboard-split")
                    .child(
                        resizable_panel()
                            .size(px(222.))
                            .fixed()
                            .size_range(px(176.)..max_sidebar)
                            .child(left_sidebar),
                    )
                    .child(
                        resizable_panel()
                            .size_range(px(480.)..Pixels::MAX)
                            .child(right_pane),
                    ),
            )
    }
}
