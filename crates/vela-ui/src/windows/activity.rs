use super::{
    Text, bytes, column, data_text, egress::EgressView, muted, open_dashboard,
    open_process_dashboard, process_icon, rate, row, status_dot, t,
};
use crate::stores::AppStores;
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Icon, Selectable, Sizable,
        button::{Button, ButtonCustomVariant, ButtonVariants},
        chart::AreaChart,
    },
    prelude::FluentBuilder as _,
    *,
};
use vela_domain::{ConnectionProtocol, ConnectionSnapshot, OutboundMode, TrafficRank};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum LowerTab {
    #[default]
    Traffic,
    Recent,
    ExitLan,
}

impl LowerTab {
    const ALL: [(Self, Text); 3] = [
        (Self::Traffic, Text::TrafficStatistics),
        (Self::Recent, Text::RecentRequests),
        (Self::ExitLan, Text::ExitLan),
    ];
}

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
    lower_tab: LowerTab,
    rank_tab: RankTab,
    window_seconds: usize,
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
            lower_tab: LowerTab::Traffic,
            rank_tab: RankTab::Process,
            window_seconds: 60,
            _subscriptions: subscriptions,
        }
    }
}

fn split_metric(formatted: &str) -> (&str, &str) {
    formatted.split_once(' ').unwrap_or((formatted, ""))
}

fn micro_eyebrow(text: &str, cx: &App) -> Div {
    div()
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().muted_foreground)
        .child(text.to_uppercase())
}

/// Clean typographic toggle: `active` stays transparent on selected tabs so `Button::selected(true)`
/// never draws a grey rectangle behind sleek underline tabs.
fn clean_tab_button(selected: bool, cx: &App) -> ButtonCustomVariant {
    let theme = cx.theme();
    ButtonCustomVariant::new(cx)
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
        .active(if selected {
            theme.transparent
        } else {
            theme.list_hover
        })
}

fn protocol_tag(protocol: ConnectionProtocol, cx: &App) -> Div {
    let theme = cx.theme();
    let dark = theme.mode.is_dark();
    let (bg, fg, border) = match protocol {
        ConnectionProtocol::Https => (
            theme.chart_1.opacity(if dark { 0.14 } else { 0.08 }),
            theme.chart_1,
            theme.chart_1.opacity(if dark { 0.30 } else { 0.24 }),
        ),
        ConnectionProtocol::Quic | ConnectionProtocol::Dns => (
            theme.chart_2.opacity(if dark { 0.14 } else { 0.08 }),
            theme.chart_2,
            theme.chart_2.opacity(if dark { 0.30 } else { 0.24 }),
        ),
        ConnectionProtocol::Http | ConnectionProtocol::Udp | ConnectionProtocol::Tcp => (
            theme.muted.opacity(0.6),
            theme.muted_foreground,
            theme.border,
        ),
    };
    div()
        .flex_none()
        .px_1p5()
        .py(px(1.5))
        .rounded(px(4.))
        .border_1()
        .border_color(border)
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .bg(bg)
        .text_color(fg)
        .child(protocol.label())
}

fn metric_cell(label: &str, value: String, caption: String, cx: &App) -> Div {
    let theme = cx.theme();
    column()
        .flex_1()
        .min_w(px(128.))
        .gap_1()
        .child(micro_eyebrow(label, cx))
        .child(
            data_text(value, cx)
                .text_size(px(19.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .truncate(),
        )
        .child(
            data_text(caption, cx)
                .text_size(px(12.5))
                .text_color(theme.muted_foreground)
                .truncate(),
        )
}

impl Render for ActivityView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let theme = cx.theme().clone();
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
        let mode_label = match settings.mode {
            OutboundMode::Direct => t(locale, Text::Direct),
            OutboundMode::Rule => t(locale, Text::RuleMode),
            OutboundMode::Global => t(locale, Text::Global),
        };
        let core_meta = if settings.connected {
            let port = if settings.mixed_port > 0 {
                format!(":{}", settings.mixed_port)
            } else {
                String::new()
            };
            format!(
                "{} {port} · {}",
                settings.core_version,
                bytes(telemetry.memory)
            )
        } else {
            t(locale, Text::Disconnected).to_owned()
        };

        let sample_count = self.window_seconds;
        let history = &telemetry.history[telemetry.history.len().saturating_sub(sample_count)..];
        let samples: Vec<_> = history
            .iter()
            .enumerate()
            .map(|(i, s)| (i.to_string(), s.download, s.upload))
            .collect();
        let download_peak = history
            .iter()
            .map(|s| s.download)
            .max()
            .unwrap_or(0)
            .max(telemetry.traffic.download);
        let upload_peak = history
            .iter()
            .map(|s| s.upload)
            .max()
            .unwrap_or(0)
            .max(telemetry.traffic.upload);
        let ceiling = download_peak
            .max(upload_peak)
            .checked_next_power_of_two()
            .unwrap_or(u64::MAX)
            .max(1024);

        let dl_formatted = rate(telemetry.traffic.download);
        let (dl_num, dl_unit) = split_metric(&dl_formatted);
        let ul_formatted = rate(telemetry.traffic.upload);

        // Sleek minimal time-window switcher
        let mut window_tabs = row().gap_2();
        for (seconds, label) in [(60, Text::OneMinute), (300, Text::FiveMinutes)] {
            let selected = self.window_seconds == seconds;
            window_tabs = window_tabs.child(
                div()
                    .relative()
                    .pb_0p5()
                    .child(
                        Button::new(("activity-window", seconds))
                            .xsmall()
                            .h(px(22.))
                            .px_1()
                            .rounded(px(4.))
                            .text_size(px(12.))
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .label(t(locale, label))
                            .selected(selected)
                            .custom(clean_tab_button(selected, cx))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.window_seconds = seconds;
                                cx.notify();
                            })),
                    )
                    .when(selected, |slot| {
                        slot.child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .h(px(1.5))
                                .rounded_full()
                                .bg(theme.primary),
                        )
                    }),
            );
        }

        // 1. SINGLE PRIMARY FOCAL POINT: Borderless Modern Tech Telemetry Stage
        // Zero gradients: crisp electric cyan stroke + whisper-flat 5% solid mist, emerald upload trace.
        let waveform = AreaChart::new(samples)
            .id("activity-hero-waveform")
            .x(|point| point.0.clone())
            .y(|point| point.1 as f64)
            .stroke(theme.chart_1)
            .fill(
                theme
                    .chart_1
                    .opacity(if theme.mode.is_dark() { 0.075 } else { 0.055 }),
            )
            .linear()
            .y(|point| point.2 as f64)
            .stroke(theme.chart_2)
            .fill(theme.transparent)
            .linear()
            .y_domain(0., ceiling as f64)
            .y_padding(0., 0.)
            .x_axis(false)
            .y_axis(false)
            .grid(false)
            .appear(false);

        let right_spec = column()
            .w(px(236.))
            .flex_none()
            .pl_5()
            .gap_2()
            .border_l_1()
            .border_color(theme.border)
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .pb_1p5()
                    .border_b_1()
                    .border_color(theme.table_row_border)
                    .child(micro_eyebrow(t(locale, Text::Upload), cx))
                    .child(
                        row()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.chart_2)
                                    .child("↑"),
                            )
                            .child(
                                data_text(ul_formatted, cx)
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.foreground),
                            ),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .pb_1p5()
                    .border_b_1()
                    .border_color(theme.table_row_border)
                    .child(micro_eyebrow("Peak", cx))
                    .child(
                        data_text(rate(download_peak), cx)
                            .text_size(px(13.))
                            .text_color(theme.foreground),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .child(micro_eyebrow("Window", cx))
                    .child(window_tabs),
            );

        let hero_stage = column()
            .w_full()
            .gap_4()
            .pt_1()
            .pb_5()
            .border_b_1()
            .border_color(theme.border)
            .child(
                row()
                    .w_full()
                    .items_end()
                    .justify_between()
                    .gap_4()
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .child(
                                row()
                                    .min_w_0()
                                    .gap_2()
                                    .child(status_dot(settings.connected, cx))
                                    .child(micro_eyebrow(t(locale, Text::Throughput), cx))
                                    .child(
                                        data_text(core_meta, cx)
                                            .text_size(px(12.))
                                            .text_color(theme.muted_foreground)
                                            .truncate(),
                                    ),
                            )
                            .child(
                                row()
                                    .items_baseline()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(22.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.chart_1)
                                            .child("↓"),
                                    )
                                    .child(
                                        data_text(dl_num.to_owned(), cx)
                                            .text_size(px(52.))
                                            .line_height(px(56.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.foreground),
                                    )
                                    .child(
                                        data_text(dl_unit.to_owned(), cx)
                                            .text_size(px(18.))
                                            .font_weight(FontWeight::NORMAL)
                                            .text_color(theme.muted_foreground),
                                    ),
                            ),
                    )
                    .child(right_spec),
            )
            .child(div().w_full().h(px(116.)).child(waveform));

        // 2. Open 4-Column Telemetry Strip (1px hairlines, zero cards)
        let total_bytes = telemetry
            .upload_total
            .saturating_add(telemetry.download_total);
        let v_rule = || div().w(px(1.)).h(px(40.)).bg(theme.border).flex_none();

        let metadata_strip = row()
            .w_full()
            .py_4()
            .gap_5()
            .border_b_1()
            .border_color(theme.border)
            .child(
                metric_cell(
                    t(locale, Text::Connections),
                    telemetry.active_connections.to_string(),
                    format!(
                        "{} {} · {} {}",
                        connections.by_process.len(),
                        t(locale, Text::Process),
                        connections.by_domain.len(),
                        t(locale, Text::Domain),
                    ),
                    cx,
                )
                .id("activity-open-dashboard-top")
                .cursor_pointer()
                .hover(|s| s.opacity(0.75))
                .on_click(|_, _, cx| open_dashboard(cx)),
            )
            .child(v_rule())
            .child(metric_cell(
                t(locale, Text::TotalTraffic),
                bytes(total_bytes),
                format!(
                    "↓ {}  ↑ {}",
                    bytes(telemetry.download_total),
                    bytes(telemetry.upload_total),
                ),
                cx,
            ))
            .child(v_rule())
            .child(metric_cell(
                t(locale, Text::Profile),
                profile_name,
                mode_label.to_owned(),
                cx,
            ))
            .child(v_rule())
            .child(metric_cell(
                t(locale, Text::Network),
                network_name,
                format!("{rules_count} {}", t(locale, Text::Rules)),
                cx,
            ));

        // 3. Lower Unified View (sleek flush underline tabs, zero grey pill behind active tab)
        let mut lower_tabs = row().h(px(40.)).gap_4().items_center();
        for (index, (tab, label)) in LowerTab::ALL.into_iter().enumerate() {
            let selected = self.lower_tab == tab;
            lower_tabs = lower_tabs.child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .relative()
                    .child(
                        Button::new(("activity-lower-tab", index))
                            .small()
                            .h(px(36.))
                            .px_0p5()
                            .rounded(px(4.))
                            .text_size(px(14.))
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .label(t(locale, label))
                            .selected(selected)
                            .custom(clean_tab_button(selected, cx))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.lower_tab = tab;
                                cx.notify();
                            })),
                    )
                    .when(selected, |slot| {
                        slot.child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .h(px(2.))
                                .rounded_full()
                                .bg(theme.primary),
                        )
                    }),
            );
        }

        let lower_right_control: AnyElement = match self.lower_tab {
            LowerTab::Traffic => {
                let mut rank_filters = row().gap_2p5();
                for (index, (tab, label)) in RankTab::ALL.into_iter().enumerate() {
                    let selected = self.rank_tab == tab;
                    rank_filters = rank_filters.child(
                        Button::new(("activity-rank-tab", index))
                            .xsmall()
                            .h(px(26.))
                            .px_1p5()
                            .rounded(px(4.))
                            .text_size(px(12.5))
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .label(t(locale, label))
                            .selected(selected)
                            .custom(clean_tab_button(selected, cx))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.rank_tab = tab;
                                cx.notify();
                            })),
                    );
                }
                rank_filters.into_any_element()
            }
            LowerTab::Recent => Button::new("activity-live-more")
                .xsmall()
                .ghost()
                .text_size(px(12.5))
                .label(t(locale, Text::Dashboard))
                .child(Icon::new(IconName::ArrowUpRight).xsmall())
                .on_click(|_, _, cx| open_dashboard(cx))
                .into_any_element(),
            LowerTab::ExitLan => div().into_any_element(),
        };

        let lower_header = row()
            .w_full()
            .justify_between()
            .items_center()
            .border_b_1()
            .border_color(theme.border)
            .child(lower_tabs)
            .child(lower_right_control);

        let lower_body: AnyElement = match self.lower_tab {
            LowerTab::Traffic => {
                let entries = self.rank_tab.entries(&connections);
                let max_total = entries
                    .iter()
                    .map(TrafficRank::total)
                    .max()
                    .unwrap_or(1)
                    .max(1);
                let mut list = column().w_full().gap_0();
                if entries.is_empty() {
                    list = list.child(muted(t(locale, Text::Empty), cx).py_5());
                } else {
                    for (index, entry) in entries.iter().take(8).enumerate() {
                        let name = if entry.name.is_empty() {
                            t(locale, Text::Unknown).to_owned()
                        } else {
                            entry.name.clone()
                        };
                        let ratio = (entry.total() as f32 / max_total as f32).clamp(0.02, 1.0);
                        let clickable = self.rank_tab == RankTab::Process && !entry.name.is_empty();
                        let process_name = entry.name.clone();
                        let bar_color = if index == 0 {
                            theme.chart_1
                        } else {
                            theme.muted_foreground.opacity(0.45)
                        };
                        list = list.child(
                            column()
                                .id(("activity-rank-row", index))
                                .w_full()
                                .gap_1p5()
                                .py_2p5()
                                .px_1()
                                .border_b_1()
                                .border_color(theme.table_row_border)
                                .hover(|s| s.bg(theme.list_hover))
                                .when(clickable, |item| {
                                    item.cursor_pointer().on_click(move |_, _, cx| {
                                        open_process_dashboard(process_name.clone(), cx);
                                    })
                                })
                                .child(
                                    row()
                                        .w_full()
                                        .justify_between()
                                        .gap_3()
                                        .child(
                                            row()
                                                .flex_1()
                                                .min_w_0()
                                                .gap_2p5()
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
                                                })
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_size(px(14.))
                                                        .font_weight(if index == 0 {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        })
                                                        .child(name),
                                                ),
                                        )
                                        .child(
                                            row()
                                                .gap_3()
                                                .flex_none()
                                                .child(
                                                    data_text(
                                                        format!("↓ {}", bytes(entry.download)),
                                                        cx,
                                                    )
                                                    .text_size(px(12.5))
                                                    .text_color(theme.muted_foreground),
                                                )
                                                .child(
                                                    data_text(bytes(entry.total()), cx)
                                                        .w(px(76.))
                                                        .text_right()
                                                        .text_size(px(13.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(theme.foreground),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(2.5))
                                        .rounded_full()
                                        .bg(theme.table_row_border)
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .h_full()
                                                .w(relative(ratio))
                                                .rounded_full()
                                                .bg(bar_color),
                                        ),
                                ),
                        );
                    }
                }
                list.into_any_element()
            }
            LowerTab::Recent => {
                let mut rows = column().w_full().gap_0();
                let preview_items: Vec<_> = connections
                    .recent
                    .iter()
                    .filter_map(|row_ref| row_ref.get(&connections))
                    .take(8)
                    .collect();
                if preview_items.is_empty() {
                    rows = rows.child(muted(t(locale, Text::NoRequests), cx).py_5());
                } else {
                    for (idx, conn) in preview_items.into_iter().enumerate() {
                        let proc_name = conn.process.clone();
                        let clickable = !proc_name.is_empty();
                        rows = rows.child(
                            row()
                                .id(("activity-live-row", idx))
                                .w_full()
                                .h(px(38.))
                                .px_1()
                                .gap_2p5()
                                .border_b_1()
                                .border_color(theme.table_row_border)
                                .hover(|s| s.bg(theme.list_hover))
                                .when(clickable, |item| {
                                    item.cursor_pointer().on_click(move |_, _, cx| {
                                        open_process_dashboard(proc_name.clone(), cx);
                                    })
                                })
                                .child(process_icon(&conn.process, &conn.process_path, px(19.), cx))
                                .child(protocol_tag(conn.protocol(), cx))
                                .child(
                                    data_text(conn.address(), cx)
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(13.5)),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .max_w(px(120.))
                                        .truncate()
                                        .text_size(px(12.5))
                                        .text_color(theme.muted_foreground)
                                        .child(conn.chains.first().cloned().unwrap_or_default()),
                                ),
                        );
                    }
                }
                rows.into_any_element()
            }
            LowerTab::ExitLan => div()
                .w_full()
                .pt_4()
                .child(self.egress.clone())
                .into_any_element(),
        };

        column()
            .w_full()
            .gap_0()
            .child(hero_stage)
            .child(metadata_strip)
            .child(
                column()
                    .w_full()
                    .pt_4()
                    .gap_1()
                    .child(lower_header)
                    .child(lower_body),
            )
    }
}
