use super::{
    Text, bytes, card, column, data_text, egress::EgressView, muted, open_process_dashboard,
    process_icon, rate, row, segment_control, segment_group, status_dot, t,
};
use crate::stores::AppStores;
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Icon, Selectable, Sizable,
        button::{Button, ButtonVariants},
        chart::AreaChart,
    },
    prelude::FluentBuilder as _,
    *,
};
use vela_domain::{ConnectionSnapshot, OutboundMode, TrafficRank};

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
            _subscriptions: subscriptions,
        }
    }
}

fn split_metric(formatted: &str) -> (&str, &str) {
    formatted.split_once(' ').unwrap_or((formatted, ""))
}

fn micro_label(text: &str, cx: &App) -> Div {
    div()
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().muted_foreground)
        .child(text.to_uppercase())
}

fn spark_shade(color: Hsla, opacity: f32) -> Background {
    linear_gradient(
        180.,
        linear_color_stop(color.opacity(opacity), 0.),
        linear_color_stop(color.opacity(0.01), 1.),
    )
}

fn sparkline_card(
    id: &'static str,
    title: &str,
    current_rate: u64,
    peak_rate: u64,
    samples: Vec<(String, u64)>,
    color: Hsla,
    cx: &App,
) -> Div {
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
        .fill(spark_shade(color, 0.28))
        .linear()
        .y_domain(0., ceiling as f64)
        .y_padding(0., 0.)
        .x_axis(false)
        .y_axis(false)
        .grid(false)
        .appear(false);

    card(cx)
        .flex_1()
        .min_w_0()
        .h(px(164.))
        .p_4()
        .gap_1()
        .justify_between()
        .child(
            column()
                .gap_1()
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .child(micro_label(title, cx))
                        .child(
                            data_text(rate(peak_rate), cx)
                                .text_size(px(11.5))
                                .text_color(cx.theme().muted_foreground),
                        ),
                )
                .child(
                    row()
                        .items_baseline()
                        .gap_1()
                        .child(
                            data_text(number.to_owned(), cx)
                                .text_size(px(28.))
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(
                            data_text(unit.to_owned(), cx)
                                .text_size(px(13.5))
                                .text_color(cx.theme().muted_foreground),
                        ),
                ),
        )
        .child(div().w_full().h(px(54.)).child(chart))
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
        let mode_label = t(
            locale,
            match settings.mode {
                OutboundMode::Direct => Text::DirectConnection,
                OutboundMode::Rule => Text::RuleBasedProxy,
                OutboundMode::Global => Text::GlobalProxy,
            },
        );
        let core_value = if settings.connected {
            let port = if settings.mixed_port > 0 {
                format!(" :{}", settings.mixed_port)
            } else {
                String::new()
            };
            format!("{}{port}", settings.core_version)
        } else {
            t(locale, Text::Disconnected).to_owned()
        };

        let summary_item = |label: &str, value: String| {
            column()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(micro_label(label, cx))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(value),
                )
        };
        let summary_strip = row()
            .w_full()
            .gap_4()
            .pb_1()
            .child(summary_item("NETWORK", network_name))
            .child(summary_item(t(locale, Text::Profile), profile_name))
            .child(summary_item(
                t(locale, Text::OutboundMode),
                mode_label.to_owned(),
            ))
            .child(summary_item(t(locale, Text::CoreStatus), core_value));

        let history = &telemetry.history[telemetry.history.len().saturating_sub(60)..];
        let upload_samples: Vec<_> = history
            .iter()
            .enumerate()
            .map(|(i, s)| (i.to_string(), s.upload))
            .collect();
        let download_samples: Vec<_> = history
            .iter()
            .enumerate()
            .map(|(i, s)| (i.to_string(), s.download))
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

        let sub_stat = |value: String, label: &str| {
            column()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    data_text(value, cx)
                        .text_size(px(17.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme.muted_foreground)
                        .truncate()
                        .child(label.to_owned()),
                )
        };

        let connections_card = card(cx)
            .w(relative(0.46))
            .min_w(px(280.))
            .h(px(164.))
            .p_4()
            .justify_between()
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .items_start()
                    .child(
                        column()
                            .gap_1()
                            .child(micro_label(t(locale, Text::Connections), cx))
                            .child(
                                row()
                                    .items_baseline()
                                    .gap_2p5()
                                    .child(
                                        data_text(telemetry.active_connections.to_string(), cx)
                                            .text_size(px(30.))
                                            .font_weight(FontWeight::SEMIBOLD),
                                    )
                                    .child(
                                        data_text(bytes(telemetry.memory), cx)
                                            .text_size(px(13.))
                                            .text_color(theme.muted_foreground),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .p_2()
                            .rounded_full()
                            .bg(if settings.connected {
                                theme.success.opacity(0.16)
                            } else {
                                theme.muted
                            })
                            .child(status_dot(settings.connected, cx)),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap_3()
                    .pt_2()
                    .child(sub_stat(
                        connections.by_process.len().to_string(),
                        t(locale, Text::Process),
                    ))
                    .child(div().w(px(1.)).h(px(28.)).bg(theme.border))
                    .child(sub_stat(
                        connections.by_domain.len().to_string(),
                        t(locale, Text::Domain),
                    ))
                    .child(div().w(px(1.)).h(px(28.)).bg(theme.border))
                    .child(sub_stat(rules_count.to_string(), t(locale, Text::Rules))),
            );

        let top_row = row()
            .w_full()
            .items_stretch()
            .gap_3p5()
            .child(connections_card)
            .child(sparkline_card(
                "activity-upload-spark",
                t(locale, Text::Upload),
                telemetry.traffic.upload,
                upload_peak,
                upload_samples,
                theme.chart_2,
                cx,
            ))
            .child(sparkline_card(
                "activity-download-spark",
                t(locale, Text::Download),
                telemetry.traffic.download,
                download_peak,
                download_samples,
                theme.chart_1,
                cx,
            ));

        let total_bytes = telemetry
            .upload_total
            .saturating_add(telemetry.download_total);
        let total_formatted = bytes(total_bytes);
        let (total_num, total_unit) = split_metric(&total_formatted);
        let upload_ratio = if total_bytes > 0 {
            (telemetry.upload_total as f32 / total_bytes as f32).clamp(0.04, 0.96)
        } else {
            0.5
        };
        let total_traffic_card = card(cx)
            .w_full()
            .p_4()
            .gap_3()
            .child(
                column()
                    .gap_1()
                    .child(micro_label(t(locale, Text::TotalTraffic), cx))
                    .child(
                        row()
                            .items_baseline()
                            .gap_1()
                            .child(
                                data_text(total_num.to_owned(), cx)
                                    .text_size(px(28.))
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                data_text(total_unit.to_owned(), cx)
                                    .text_size(px(14.))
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
                            .justify_between()
                            .child(
                                column()
                                    .gap_0()
                                    .child(micro_label(t(locale, Text::Upload), cx))
                                    .child(
                                        data_text(bytes(telemetry.upload_total), cx)
                                            .text_size(px(15.))
                                            .font_weight(FontWeight::SEMIBOLD),
                                    ),
                            )
                            .child(
                                column()
                                    .items_end()
                                    .gap_0()
                                    .child(micro_label(t(locale, Text::Download), cx))
                                    .child(
                                        data_text(bytes(telemetry.download_total), cx)
                                            .text_size(px(15.))
                                            .font_weight(FontWeight::SEMIBOLD),
                                    ),
                            ),
                    )
                    .child(
                        row()
                            .w_full()
                            .h(px(14.))
                            .gap_1()
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(upload_ratio))
                                    .rounded(px(4.))
                                    .bg(theme.chart_2),
                            )
                            .child(div().h_full().flex_1().rounded(px(4.)).bg(theme.chart_1)),
                    ),
            );

        let mut rank_tabs = segment_group(cx).w_full();
        for (index, (tab, label)) in RankTab::ALL.into_iter().enumerate() {
            let selected = self.rank_tab == tab;
            rank_tabs = rank_tabs.child(
                Button::new(("activity-rank-tab", index))
                    .small()
                    .flex_1()
                    .label(t(locale, label))
                    .selected(selected)
                    .custom(segment_control(cx, selected))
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
                                        .gap_2()
                                        .child(match self.rank_tab {
                                            RankTab::Process => {
                                                process_icon(&entry.name, "", px(20.), cx)
                                            }
                                            RankTab::Domain => Icon::new(IconName::Globe)
                                                .xsmall()
                                                .text_color(theme.muted_foreground)
                                                .into_any_element(),
                                            RankTab::Policy => Icon::new(IconName::Waypoints)
                                                .xsmall()
                                                .text_color(theme.muted_foreground)
                                                .into_any_element(),
                                        })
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
                                        .text_size(px(13.5))
                                        .text_color(theme.muted_foreground),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(3.))
                                .rounded_full()
                                .bg(theme.muted)
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(ratio))
                                        .rounded_full()
                                        .bg(theme.chart_1.opacity(0.75)),
                                ),
                        ),
                );
            }
        }

        let ranking_card = card(cx)
            .flex_1()
            .min_w_0()
            .p_4()
            .gap_3()
            .child(micro_label(t(locale, Text::TrafficStatistics), cx))
            .child(rank_tabs)
            .child(rank_list);

        let bottom_row = row()
            .w_full()
            .items_start()
            .gap_3p5()
            .child(
                column()
                    .w(relative(0.46))
                    .min_w(px(280.))
                    .gap_3p5()
                    .child(total_traffic_card)
                    .child(self.egress.clone()),
            )
            .child(ranking_card);

        column()
            .w_full()
            .gap_3p5()
            .child(summary_strip)
            .child(top_row)
            .child(bottom_row)
    }
}
