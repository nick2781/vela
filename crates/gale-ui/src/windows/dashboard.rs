use super::{
    RequestsView, TelemetryPanel, bytes, column, control, mono, muted, row, status_dot,
    window_options, workspace,
};
use crate::{
    i18n::{Locale, Text, t},
    stores::AppStores,
};
use gale_domain::{AppCommand, ConnectionSnapshot, DashboardPlacement, TrafficRank};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Icon, Selectable, Sizable, TitleBar,
        button::{Button, ButtonVariants},
    },
    *,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum DashboardTab {
    #[default]
    Live,
    Process,
    Domain,
    Policy,
}

impl DashboardTab {
    const ALL: [(Self, Text); 4] = [
        (Self::Live, Text::LiveRequests),
        (Self::Process, Text::ByProcess),
        (Self::Domain, Text::ByDomain),
        (Self::Policy, Text::ByPolicy),
    ];

    fn ranking(self, snapshot: &ConnectionSnapshot) -> &[TrafficRank] {
        match self {
            Self::Live => &[],
            Self::Process => &snapshot.by_process,
            Self::Domain => &snapshot.by_domain,
            Self::Policy => &snapshot.by_policy,
        }
    }
}

#[derive(Default)]
struct DashboardState {
    handle: Option<AnyWindowHandle>,
    bounds: Option<WindowBounds>,
    opening: bool,
    pinned: bool,
    tab: DashboardTab,
}
impl Global for DashboardState {}

pub fn open_dashboard(cx: &mut App) {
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
    let state = cx.global::<DashboardState>();
    if state.opening {
        return;
    }
    let pinned = state.pinned;
    if let Some(handle) = state.handle
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    create_dashboard(pinned, None, cx);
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
    let (bounds, tab) = (state.bounds, state.tab);
    let stores = cx.global::<AppStores>().clone();
    let mut options = window_options(true, cx);
    options.window_bounds = bounds.or(options.window_bounds);
    options.kind = if pinned {
        WindowKind::Floating
    } else {
        WindowKind::Normal
    };
    let task = gpui_kit::open_window(options, cx, move |window, cx| {
        window.set_window_title("Gale Dashboard");
        window.on_window_should_close(cx, |window, cx| {
            remember_window(window, cx);
            true
        });
        crate::stores::track_window_visibility(window, cx);
        cx.new(|cx| DashboardWindow::new(stores, tab, pinned, window, cx))
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            let state = cx.global_mut::<DashboardState>();
            state.opening = false;
            match result {
                Ok((handle, _)) => {
                    state.handle = Some(handle);
                    state.pinned = pinned;
                    if let Some(previous) = replace {
                        let _ = previous.update(cx, |_, window, _| window.remove_window());
                        save_dashboard_placement(cx);
                    }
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
    tab: DashboardTab,
    pinned: bool,
    _subscriptions: Vec<Subscription>,
}

impl DashboardWindow {
    fn new(
        stores: AppStores,
        tab: DashboardTab,
        pinned: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
            cx.observe(&stores.connections, |this, _, cx| {
                if this.tab != DashboardTab::Live {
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
            requests: cx.new(|cx| RequestsView::new(stores.clone(), cx)),
            stores,
            tab,
            pinned,
            _subscriptions: subscriptions,
        }
    }

    fn ranking(&self, locale: Locale, cx: &App) -> AnyElement {
        let tab = self.tab;
        let snapshot = self.stores.connections.read(cx).0.clone();
        let count = tab.ranking(&snapshot).len();
        if count == 0 {
            return muted(t(locale, Text::Empty), cx).p_2().into_any_element();
        }
        let label = DashboardTab::ALL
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
            .bg(cx.theme().background)
            .child(
                rank_row(cx)
                    .text_size(px(11.))
                    .bg(cx.theme().list_head)
                    .text_color(cx.theme().muted_foreground)
                    .child(div().flex_1().child(label))
                    .child(
                        div()
                            .w(px(92.))
                            .text_right()
                            .child(t(locale, Text::Connections)),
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
                        .filter_map(|index| ranking.get(index))
                        .map(|entry| {
                            let name = if entry.name.is_empty() {
                                t(locale, Text::Unknown)
                            } else {
                                &entry.name
                            };
                            rank_row(cx)
                                .text_size(px(11.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .child(SharedString::from(name.to_owned())),
                                )
                                .child(
                                    mono(entry.connections.to_string(), cx)
                                        .w(px(92.))
                                        .text_right(),
                                )
                                .child(mono(bytes(entry.upload), cx).w(px(105.)).text_right())
                                .child(mono(bytes(entry.download), cx).w(px(105.)).text_right())
                                .child(
                                    mono(bytes(entry.total()), cx)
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
        .h(px(31.))
        .border_b_1()
        .border_color(cx.theme().border)
}

impl Render for DashboardWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let state = &self.stores.settings.read(cx).snapshot;
        let pinned = self.pinned;
        let mut tabs = row()
            .gap_0()
            .p(px(2.))
            .bg(cx.theme().muted)
            .rounded(px(7.))
            .border_1()
            .border_color(cx.theme().border);
        for (index, (tab, label)) in DashboardTab::ALL.into_iter().enumerate() {
            tabs = tabs.child(
                Button::new(("dashboard-tab", index))
                    .small()
                    .custom(control(cx, self.tab == tab, cx.theme().accent_foreground))
                    .label(t(locale, label))
                    .selected(self.tab == tab)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.tab = tab;
                        cx.global_mut::<DashboardState>().tab = tab;
                        cx.notify();
                    })),
            );
        }
        let activity = if self.tab == DashboardTab::Live {
            self.requests.clone().into_any_element()
        } else {
            self.ranking(locale, cx)
        };
        column()
            .size_full()
            .gap_0()
            .bg(workspace(cx))
            .text_color(cx.theme().foreground)
            .child(
                TitleBar::new()
                    .h(px(46.))
                    .border_b_1()
                    .border_color(cx.theme().border)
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
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t(locale, Text::Dashboard)),
                            )
                            .child(div().flex_1())
                            .child(status_dot(state.connected, cx))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(cx.theme().muted_foreground)
                                    .child(t(
                                        locale,
                                        if state.mock {
                                            Text::DemoNotice
                                        } else if state.connected {
                                            Text::Connected
                                        } else {
                                            Text::Disconnected
                                        },
                                    )),
                            )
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
            .child(
                column()
                    .flex_1()
                    .min_h_0()
                    .p_3()
                    .gap_2()
                    .child(div().flex_shrink_0().child(self.telemetry.clone()))
                    .child(row().child(tabs))
                    .child(column().gap_0().flex_1().min_h_0().child(activity)),
            )
    }
}
