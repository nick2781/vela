use super::{
    Page, Text, bytes, card, column, data_text, egress::EgressView, muted, open_dashboard,
    open_process_dashboard, palette::NavigatePage, process_icon, rate, row, segment_group,
    segment_tab, status_dot, t,
};
use crate::{stores::AppStores, tokens::text};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
        chart::AreaChart,
    },
    prelude::FluentBuilder as _,
    *,
};
use vela_domain::{ConnectionProtocol, ConnectionSnapshot, OutboundMode, TrafficRank};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum RankTab {
    #[default]
    Process,
    Domain,
    Policy,
}

impl RankTab {
    const ALL: [(Self, Text); 3] = [
        (Self::Process, Text::ByProcess),
        (Self::Domain, Text::ByDomain),
        (Self::Policy, Text::ByPolicy),
    ];

    fn entries(self, snapshot: &ConnectionSnapshot) -> &[TrafficRank] {
        match self {
            Self::Process => &snapshot.by_process,
            Self::Domain => &snapshot.by_domain,
            Self::Policy => &snapshot.by_policy,
        }
    }
}

pub(super) struct ActivityView {
    stores: AppStores,
    egress: Entity<EgressView>,
    rank_tab: RankTab,
    window_seconds: usize,
    onboarding_dismissed: bool,
    _subscriptions: Vec<Subscription>,
}

impl ActivityView {
    pub(super) fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
            cx.observe(&stores.profiles, |_, _, cx| cx.notify()),
            cx.observe(&stores.telemetry, |_, _, cx| cx.notify()),
            cx.observe(&stores.connections, |_, _, cx| cx.notify()),
            cx.observe(&stores.rules, |_, _, cx| cx.notify()),
        ];
        let egress = cx.new(|cx| EgressView::new(stores.clone(), cx));
        Self {
            stores,
            egress,
            rank_tab: RankTab::Process,
            window_seconds: 60,
            onboarding_dismissed: false,
            _subscriptions: subscriptions,
        }
    }
}

fn split_metric(formatted: &str) -> (&str, &str) {
    formatted.split_once(' ').unwrap_or((formatted, ""))
}

fn micro_label(label: &str, cx: &App) -> Div {
    div()
        .text_size(text::CAPTION)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().muted_foreground.opacity(0.85))
        .child(label.to_uppercase())
}

fn spark_shade(color: Hsla, opacity: f32) -> Background {
    linear_gradient(
        180.,
        linear_color_stop(color.opacity(opacity), 0.),
        linear_color_stop(color.opacity(0.01), 1.),
    )
}

struct TelemetryLane<'a> {
    id: &'static str,
    title: &'a str,
    arrow: &'static str,
    current_rate: u64,
    peak_rate: u64,
    samples: Vec<(String, u64)>,
    color: Hsla,
}

fn telemetry_lane(lane: TelemetryLane<'_>, cx: &App) -> Div {
    let TelemetryLane {
        id,
        title,
        arrow,
        current_rate,
        peak_rate,
        samples,
        color,
    } = lane;
    let formatted = rate(current_rate);
    let (number, unit) = split_metric(&formatted);
    let ceiling = peak_rate
        .checked_next_power_of_two()
        .unwrap_or(u64::MAX)
        .max(1024);
    let chart = AreaChart::new(samples)
        .id(id)
        .x(|point| point.0.clone())
        .y(|point| point.1 as f64)
        .stroke(color)
        .fill(spark_shade(color, 0.32))
        .linear()
        .name(title)
        .y_domain(0., ceiling as f64)
        .y_padding(0., 0.)
        .x_axis(false)
        .y_axis(false)
        .grid(true)
        .tooltip_value(|_, _, value| rate(value as u64).into())
        .appear(false);

    column()
        .flex_1()
        .min_w_0()
        .gap_2()
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .gap_2()
                .child(
                    row()
                        .min_w_0()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .w(px(16.))
                                .h(px(16.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(div().size(px(7.)).rounded_full().bg(color)),
                        )
                        .child(micro_label(title, cx)),
                )
                .child(
                    data_text(format!("peak {}", rate(peak_rate)), cx)
                        .flex_none()
                        .whitespace_nowrap()
                        .text_size(text::CAPTION)
                        .text_color(cx.theme().muted_foreground),
                ),
        )
        .child(
            row()
                .items_baseline()
                .gap_2()
                .child(
                    div()
                        .w(px(16.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color)
                        .child(arrow),
                )
                .child(
                    row()
                        .items_baseline()
                        .gap_1()
                        .child(
                            data_text(number.to_owned(), cx)
                                .whitespace_nowrap()
                                .text_size(text::METRIC)
                                .font_weight(FontWeight::BOLD),
                        )
                        .child(
                            data_text(unit.to_owned(), cx)
                                .whitespace_nowrap()
                                .text_size(text::BODY)
                                .text_color(cx.theme().muted_foreground),
                        ),
                ),
        )
        .child(div().w_full().h(px(64.)).child(chart))
}

fn protocol_chip(protocol: ConnectionProtocol, cx: &App) -> Div {
    let theme = cx.theme();
    let dark = theme.mode.is_dark();
    let (bg, fg) = match protocol {
        ConnectionProtocol::Https => (
            theme.chart_4.opacity(if dark { 0.22 } else { 0.14 }),
            theme.chart_4,
        ),
        ConnectionProtocol::Http => (
            theme.chart_1.opacity(if dark { 0.22 } else { 0.14 }),
            theme.chart_1,
        ),
        ConnectionProtocol::Quic => (
            theme.chart_3.opacity(if dark { 0.22 } else { 0.14 }),
            theme.chart_3,
        ),
        ConnectionProtocol::Dns => (
            theme.success.opacity(if dark { 0.22 } else { 0.14 }),
            theme.success,
        ),
        ConnectionProtocol::Udp => (
            theme.chart_5.opacity(if dark { 0.22 } else { 0.14 }),
            theme.chart_5,
        ),
        ConnectionProtocol::Tcp => (theme.muted, theme.muted_foreground),
    };
    div()
        .w(px(48.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .py(px(1.5))
        .rounded(px(4.))
        .whitespace_nowrap()
        .text_size(text::BADGE)
        .font_weight(FontWeight::SEMIBOLD)
        .bg(bg)
        .text_color(fg)
        .child(protocol.label())
}

impl Render for ActivityView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let theme = cx.theme();
        let settings = self.stores.settings.read(cx).snapshot.clone();
        let profiles = self.stores.profiles.read(cx).0.clone();
        let telemetry = self.stores.telemetry.read(cx).0.clone();
        let connections = self.stores.connections.read(cx).0.clone();
        let rules_count = self.stores.rules.read(cx).0.rules.len();

        let network_name = settings
            .network_env
            .ssid
            .clone()
            .or_else(|| settings.network_env.service.clone())
            .unwrap_or_else(|| "Wi-Fi".into());
        let profile_name = profiles
            .selected
            .as_ref()
            .and_then(|id| profiles.profiles.iter().find(|profile| &profile.id == id))
            .map_or_else(|| t(locale, Text::Direct).to_owned(), |p| p.name.clone());
        let (mode_label, mode_color) = match settings.mode {
            OutboundMode::Direct => (t(locale, Text::Direct), theme.chart_3),
            OutboundMode::Rule => (t(locale, Text::RuleMode), theme.chart_1),
            OutboundMode::Global => (t(locale, Text::Global), theme.chart_2),
        };
        let core_value = if settings.connected {
            let port = if settings.mixed_port > 0 {
                format!(" :{}", settings.mixed_port)
            } else {
                String::new()
            };
            format!(
                "{}{port} · {}",
                settings.core_version,
                bytes(telemetry.memory)
            )
        } else {
            t(locale, Text::Disconnected).to_owned()
        };

        let sample_count = self.window_seconds;
        let history = &telemetry.history[telemetry.history.len().saturating_sub(sample_count)..];
        let format_offset = |index: usize| {
            let ago = history.len().saturating_sub(index + 1);
            if ago == 0 {
                t(locale, Text::Now).to_owned()
            } else if ago < 60 {
                format!("−{ago}s")
            } else {
                format!("−{}:{:02}", ago / 60, ago % 60)
            }
        };
        let upload_samples: Vec<_> = history
            .iter()
            .enumerate()
            .map(|(i, s)| (format_offset(i), s.upload))
            .collect();
        let download_samples: Vec<_> = history
            .iter()
            .enumerate()
            .map(|(i, s)| (format_offset(i), s.download))
            .collect();
        let upload_peak = history
            .iter()
            .map(|s| s.upload)
            .max()
            .unwrap_or(0)
            .max(telemetry.traffic.upload);
        let download_peak = history
            .iter()
            .map(|s| s.download)
            .max()
            .unwrap_or(0)
            .max(telemetry.traffic.download);

        // 1. Top Full-Width Hero Telemetry Card
        let mut window_tabs = segment_group(cx);
        for (seconds, label) in [(60, Text::OneMinute), (300, Text::FiveMinutes)] {
            let selected = self.window_seconds == seconds;
            window_tabs = window_tabs.child(
                segment_tab(("activity-window", seconds), t(locale, label), selected, cx).on_click(
                    cx.listener(move |view, _, _, cx| {
                        view.window_seconds = seconds;
                        cx.notify();
                    }),
                ),
            );
        }

        let hero_card = card(cx)
            .w_full()
            .p_4()
            .gap_3p5()
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .gap_3()
                    .child(
                        row()
                            .min_w_0()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .w(px(16.))
                                    .h(px(16.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(status_dot(settings.connected, cx)),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t(locale, Text::Throughput)),
                            )
                            .child(
                                data_text(core_value, cx)
                                    .text_size(px(13.5))
                                    .text_color(theme.muted_foreground)
                                    .truncate(),
                            ),
                    )
                    .child(window_tabs),
            )
            .child(
                row()
                    .w_full()
                    .items_stretch()
                    .gap_4()
                    .child(telemetry_lane(
                        TelemetryLane {
                            id: "activity-download-spark",
                            title: t(locale, Text::Download),
                            arrow: "↓",
                            current_rate: telemetry.traffic.download,
                            peak_rate: download_peak,
                            samples: download_samples,
                            color: theme.chart_1,
                        },
                        cx,
                    ))
                    .child(div().w(px(1.)).bg(theme.border))
                    .child(telemetry_lane(
                        TelemetryLane {
                            id: "activity-upload-spark",
                            title: t(locale, Text::Upload),
                            arrow: "↑",
                            current_rate: telemetry.traffic.upload,
                            peak_rate: upload_peak,
                            samples: upload_samples,
                            color: theme.chart_2,
                        },
                        cx,
                    )),
            );

        // 2. Middle 3-Column Compact Summary Strip
        let total_bytes = telemetry
            .upload_total
            .saturating_add(telemetry.download_total);
        let total_formatted = bytes(total_bytes);
        let (total_num, total_unit) = split_metric(&total_formatted);
        let download_ratio = if total_bytes > 0 {
            (telemetry.download_total as f32 / total_bytes as f32).clamp(0.06, 0.94)
        } else {
            0.5
        };

        let total_card = card(cx)
            .w_full()
            .h_full()
            .min_w_0()
            .p_3p5()
            .gap_2p5()
            .justify_between()
            .child(
                column()
                    .gap_1()
                    .child(
                        row()
                            .w_full()
                            .h(px(22.))
                            .items_center()
                            .child(micro_label(t(locale, Text::TotalTraffic), cx)),
                    )
                    .child(
                        row()
                            .items_baseline()
                            .gap_1()
                            .child(
                                data_text(total_num.to_owned(), cx)
                                    .whitespace_nowrap()
                                    .text_size(px(24.))
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                data_text(total_unit.to_owned(), cx)
                                    .whitespace_nowrap()
                                    .text_size(px(13.))
                                    .text_color(theme.muted_foreground),
                            ),
                    ),
            )
            .child(
                column()
                    .gap_1p5()
                    .child(
                        row()
                            .w_full()
                            .h(px(6.))
                            .gap_1()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(download_ratio))
                                    .rounded_full()
                                    .bg(theme.chart_1),
                            )
                            .child(div().h_full().flex_1().rounded_full().bg(theme.chart_2)),
                    )
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .text_size(px(13.))
                            .child(
                                row()
                                    .gap_1()
                                    .items_baseline()
                                    .child(div().text_color(theme.chart_1).child("↓"))
                                    .child(
                                        data_text(bytes(telemetry.download_total), cx)
                                            .whitespace_nowrap()
                                            .text_color(theme.muted_foreground),
                                    ),
                            )
                            .child(
                                row()
                                    .gap_1()
                                    .items_baseline()
                                    .child(div().text_color(theme.chart_2).child("↑"))
                                    .child(
                                        data_text(bytes(telemetry.upload_total), cx)
                                            .whitespace_nowrap()
                                            .text_color(theme.muted_foreground),
                                    ),
                            ),
                    ),
            );

        let mini_stat = |value: String, label: &str| {
            row()
                .flex_none()
                .gap_1()
                .items_baseline()
                .child(
                    data_text(value, cx)
                        .whitespace_nowrap()
                        .text_size(px(14.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground),
                )
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_size(px(13.))
                        .text_color(theme.muted_foreground)
                        .child(label.to_owned()),
                )
        };

        let sessions_card = card(cx)
            .w_full()
            .h_full()
            .min_w_0()
            .p_3p5()
            .gap_2p5()
            .justify_between()
            .child(
                column()
                    .gap_1()
                    .child(
                        row()
                            .w_full()
                            .h(px(22.))
                            .justify_between()
                            .items_center()
                            .child(micro_label(t(locale, Text::Connections), cx))
                            .child(
                                Button::new("activity-open-dashboard-top")
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::ArrowUpRight)
                                    .tooltip(t(locale, Text::Dashboard))
                                    .on_click(|_, _, cx| open_dashboard(cx)),
                            ),
                    )
                    .child(
                        data_text(telemetry.active_connections.to_string(), cx)
                            .whitespace_nowrap()
                            .text_size(px(24.))
                            .font_weight(FontWeight::SEMIBOLD),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap_3()
                    .flex_wrap()
                    .child(mini_stat(
                        connections.by_process.len().to_string(),
                        t(locale, Text::Process),
                    ))
                    .child(mini_stat(
                        connections.by_domain.len().to_string(),
                        t(locale, Text::Domain),
                    ))
                    .child(mini_stat(rules_count.to_string(), t(locale, Text::Rules))),
            );

        let env_card = card(cx)
            .w_full()
            .h_full()
            .min_w_0()
            .p_3p5()
            .gap_2p5()
            .justify_between()
            .child(
                column()
                    .gap_1()
                    .child(
                        row()
                            .w_full()
                            .h(px(22.))
                            .justify_between()
                            .items_center()
                            .child(micro_label(t(locale, Text::Profile), cx))
                            .child(
                                div()
                                    .flex_none()
                                    .px_2()
                                    .py(px(1.5))
                                    .rounded_full()
                                    .whitespace_nowrap()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .bg(mode_color.opacity(if theme.mode.is_dark() {
                                        0.22
                                    } else {
                                        0.14
                                    }))
                                    .text_color(mode_color)
                                    .child(mode_label),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(profile_name),
                    ),
            )
            .child(
                row()
                    .gap_1p5()
                    .items_center()
                    .min_w_0()
                    .child(
                        div()
                            .w(px(16.))
                            .h(px(16.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(IconName::Wifi)
                                    .small()
                                    .text_color(theme.muted_foreground),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(13.5))
                            .text_color(theme.muted_foreground)
                            .truncate()
                            .child(network_name),
                    ),
            );

        let mid_row = div()
            .w_full()
            .grid()
            .grid_cols(3)
            .gap_3()
            .child(total_card)
            .child(sessions_card)
            .child(env_card);

        // 3. Bottom Two-Column Analyzer Split
        let mut rank_tabs = segment_group(cx).w_full();
        for (index, (tab, label)) in RankTab::ALL.into_iter().enumerate() {
            let selected = self.rank_tab == tab;
            rank_tabs = rank_tabs.child(
                segment_tab(("activity-rank-tab", index), t(locale, label), selected, cx)
                    .flex_1()
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.rank_tab = tab;
                        cx.notify();
                    })),
            );
        }

        let entries = self.rank_tab.entries(&connections);
        let max_total = entries
            .iter()
            .map(TrafficRank::total)
            .max()
            .unwrap_or(1)
            .max(1);
        let mut rank_list = column().w_full().gap_2p5().pt_1();
        if entries.is_empty() {
            rank_list = rank_list.child(muted(t(locale, Text::Empty), cx).py_3());
        } else {
            for (index, entry) in entries.iter().take(7).enumerate() {
                let name = if entry.name.is_empty() {
                    t(locale, Text::Unknown).to_owned()
                } else {
                    entry.name.clone()
                };
                let ratio = (entry.total() as f32 / max_total as f32).clamp(0.03, 1.0);
                let clickable = self.rank_tab == RankTab::Process && !entry.name.is_empty();
                let process_name = entry.name.clone();
                let bar_color = match self.rank_tab {
                    RankTab::Process => theme.chart_3,
                    RankTab::Domain => theme.chart_1,
                    RankTab::Policy => theme.chart_2,
                };
                rank_list = rank_list.child(
                    column()
                        .id(("activity-rank-row", index))
                        .w_full()
                        .gap_1()
                        .when(clickable, |item| {
                            item.cursor_pointer().on_click(move |_, _, cx| {
                                open_process_dashboard(process_name.clone(), cx);
                            })
                        })
                        .child(
                            row()
                                .w_full()
                                .justify_between()
                                .gap_2()
                                .child(
                                    row()
                                        .flex_1()
                                        .min_w_0()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .w(px(20.))
                                                .h(px(20.))
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(match self.rank_tab {
                                                    RankTab::Process => {
                                                        process_icon(&entry.name, "", px(20.), cx)
                                                    }
                                                    RankTab::Domain => Icon::new(IconName::Globe)
                                                        .small()
                                                        .text_color(theme.muted_foreground)
                                                        .into_any_element(),
                                                    RankTab::Policy => {
                                                        Icon::new(IconName::Waypoints)
                                                            .small()
                                                            .text_color(theme.muted_foreground)
                                                            .into_any_element()
                                                    }
                                                }),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(14.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(name),
                                        ),
                                )
                                .child(
                                    data_text(bytes(entry.total()), cx)
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .text_right()
                                        .text_size(px(13.5))
                                        .text_color(theme.muted_foreground),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(4.))
                                .rounded_full()
                                .bg(theme.muted)
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(ratio))
                                        .rounded_full()
                                        .bg(bar_color.opacity(0.82)),
                                ),
                        ),
                );
            }
        }

        let ranking_card = card(cx)
            .flex_1()
            .min_w(px(280.))
            .p_4()
            .gap_3()
            .child(micro_label(t(locale, Text::TrafficStatistics), cx))
            .child(rank_tabs)
            .child(rank_list);

        // Live Requests Feed card
        let mut live_rows = column().w_full().gap_1p5();
        let preview_items: Vec<_> = connections
            .recent
            .iter()
            .filter_map(|row_ref| row_ref.get(&connections))
            .take(5)
            .collect();
        if preview_items.is_empty() {
            live_rows = live_rows.child(muted(t(locale, Text::NoRequests), cx).py_2());
        } else {
            for (idx, conn) in preview_items.into_iter().enumerate() {
                let proc_name = conn.process.clone();
                let clickable = !proc_name.is_empty();
                live_rows = live_rows.child(
                    row()
                        .id(("activity-live-row", idx))
                        .w_full()
                        .h(px(34.))
                        .px_2()
                        .gap_2()
                        .rounded(px(6.))
                        .hover(|s| s.bg(theme.list_hover))
                        .when(clickable, |item| {
                            item.cursor_pointer().on_click(move |_, _, cx| {
                                open_process_dashboard(proc_name.clone(), cx);
                            })
                        })
                        .child(
                            div()
                                .w(px(20.))
                                .h(px(20.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(process_icon(
                                    &conn.process,
                                    &conn.process_path,
                                    px(18.),
                                    cx,
                                )),
                        )
                        .child(protocol_chip(conn.protocol(), cx))
                        .child(
                            data_text(conn.address(), cx)
                                .flex_1()
                                .min_w_0()
                                .whitespace_nowrap()
                                .truncate()
                                .text_size(px(14.)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .max_w(px(96.))
                                .whitespace_nowrap()
                                .text_right()
                                .truncate()
                                .text_size(px(13.))
                                .text_color(theme.muted_foreground)
                                .child(conn.chains.first().cloned().unwrap_or_default()),
                        ),
                );
            }
        }

        let live_feed_card = card(cx)
            .w_full()
            .p_4()
            .gap_2p5()
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .child(micro_label(t(locale, Text::RecentRequests), cx))
                    .child(
                        Button::new("activity-live-more")
                            .small()
                            .ghost()
                            .text_size(px(13.))
                            .label(t(locale, Text::Dashboard))
                            .child(Icon::new(IconName::ArrowUpRight).xsmall())
                            .on_click(|_, _, cx| open_dashboard(cx)),
                    ),
            )
            .child(live_rows);

        let bottom_row = row()
            .w_full()
            .items_start()
            .gap_3p5()
            .child(ranking_card)
            .child(
                column()
                    .flex_1()
                    .min_w(px(280.))
                    .gap_3p5()
                    .child(live_feed_card)
                    .child(self.egress.clone()),
            );

        let show_onboarding =
            !self.onboarding_dismissed && profiles.profiles.is_empty() && !settings.mock;
        let onboarding_card = show_onboarding.then(|| {
            let cap_stores = self.stores.clone();
            let cap_cfg = self.stores.capture.read(cx).0.config.clone();
            card(cx)
                .w_full()
                .p_4()
                .gap_2p5()
                .border_color(theme.primary.opacity(0.35))
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(t(locale, Text::OnboardingTitle)),
                        )
                        .child(
                            Button::new("dismiss-onboarding")
                                .xsmall()
                                .ghost()
                                .icon(IconName::CircleX)
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.onboarding_dismissed = true;
                                    cx.notify();
                                })),
                        ),
                )
                .child(muted(t(locale, Text::OnboardingHint), cx))
                .child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .pt_1()
                        .child(
                            Button::new("onboarding-start-capture")
                                .small()
                                .primary()
                                .icon(IconName::Bug)
                                .label(t(locale, Text::OnboardingCaptureAction))
                                .on_click(move |_, window, cx| {
                                    let mut next = cap_cfg.clone();
                                    next.enabled = true;
                                    next.mitm_enabled = true;
                                    next.takeover_system_proxy = true;
                                    cap_stores.update_capture_config(next, cx);
                                    window
                                        .dispatch_action(Box::new(NavigatePage(Page::Capture)), cx);
                                }),
                        )
                        .child(
                            Button::new("onboarding-import-profile")
                                .small()
                                .outline()
                                .icon(IconName::FileText)
                                .label(t(locale, Text::OnboardingProfileAction))
                                .on_click(|_, window, cx| {
                                    window.dispatch_action(
                                        Box::new(NavigatePage(Page::Profiles)),
                                        cx,
                                    );
                                }),
                        ),
                )
        });

        column()
            .w_full()
            .gap_3p5()
            .when_some(onboarding_card, |col, card_el| col.child(card_el))
            .child(hero_card)
            .child(mid_row)
            .child(bottom_row)
    }
}
