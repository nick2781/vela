use super::{
    Text, bytes, card, column, data_text, muted, process_icon, row, segment_group, segment_tab, t,
};
use crate::stores::AppStores;
use gpui_kit::{
    assets::IconName,
    component::{ActiveTheme, Icon, Sizable},
    *,
};
use vela_domain::TrafficRank;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum HistoryWindow {
    Today,
    #[default]
    SevenDays,
}

pub(super) struct HistoryView {
    stores: AppStores,
    window: HistoryWindow,
    _subscriptions: Vec<Subscription>,
}

impl HistoryView {
    pub(super) fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.traffic_history, |_, _, cx| cx.notify()),
            cx.observe(&stores.stability, |_, _, cx| cx.notify()),
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
        ];
        Self {
            stores,
            window: HistoryWindow::SevenDays,
            _subscriptions: subscriptions,
        }
    }
}

impl Render for HistoryView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let theme = cx.theme().clone();
        let history = self.stores.traffic_history.read(cx).0.clone();
        let stability = self.stores.stability.read(cx).0.clone();

        let days_count = match self.window {
            HistoryWindow::Today => 1,
            HistoryWindow::SevenDays => 7,
        };
        let (up_total, down_total, conns_total) = history.window_totals(days_count);
        let top_processes = history.window_top_processes(days_count);
        let top_domains = history.window_top_domains(days_count);

        let mut window_tabs = segment_group(cx);
        for (idx, (win, label)) in [
            (HistoryWindow::Today, Text::Today),
            (HistoryWindow::SevenDays, Text::Last7Days),
        ]
        .into_iter()
        .enumerate()
        {
            let selected = self.window == win;
            window_tabs = window_tabs.child(
                segment_tab(("history-window", idx), t(locale, label), selected, cx).on_click(
                    cx.listener(move |view, _, _, cx| {
                        view.window = win;
                        cx.notify();
                    }),
                ),
            );
        }

        // Daily bar breakdown card
        let max_day = history
            .days
            .iter()
            .take(days_count)
            .map(|d| d.total())
            .max()
            .unwrap_or(1)
            .max(1);
        let mut daily_rows = column().w_full().gap_2();
        if history.days.is_empty() {
            daily_rows = daily_rows.child(muted(t(locale, Text::Empty), cx));
        } else {
            for day in history.days.iter().take(days_count) {
                let ratio = (day.total() as f32 / max_day as f32).clamp(0.03, 1.0);
                let dl_share = if day.total() > 0 {
                    (day.download as f32 / day.total() as f32).clamp(0.1, 0.9)
                } else {
                    0.5
                };
                daily_rows = daily_rows.child(
                    row()
                        .w_full()
                        .gap_3()
                        .child(
                            data_text(day.date.clone(), cx)
                                .w(px(96.))
                                .flex_none()
                                .whitespace_nowrap()
                                .text_size(crate::tokens::text::COMPACT)
                                .text_color(theme.muted_foreground),
                        )
                        .child(
                            div()
                                .flex_1()
                                .h(px(10.))
                                .rounded_full()
                                .bg(theme.muted)
                                .overflow_hidden()
                                .child(
                                    row()
                                        .h_full()
                                        .w(relative(ratio))
                                        .gap_0()
                                        .child(
                                            div().h_full().w(relative(dl_share)).bg(theme.chart_1),
                                        )
                                        .child(div().h_full().flex_1().bg(theme.chart_2)),
                                ),
                        )
                        .child(
                            data_text(bytes(day.total()), cx)
                                .w(px(92.))
                                .text_right()
                                .flex_none()
                                .whitespace_nowrap()
                                .text_size(crate::tokens::text::COMPACT)
                                .font_weight(FontWeight::MEDIUM),
                        ),
                );
            }
        }

        let summary_card = card(cx)
            .p_4()
            .gap_3()
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .gap_2()
                    .child(
                        row()
                            .gap_3()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(crate::tokens::text::SECTION)
                                    .child(t(locale, Text::DailyBreakdown)),
                            )
                            .child(
                                data_text(
                                    format!(
                                        "{}  ·  ↓ {}  ↑ {}  ·  {} {}",
                                        bytes(up_total.saturating_add(down_total)),
                                        bytes(down_total),
                                        bytes(up_total),
                                        conns_total,
                                        t(locale, Text::ConnectionsCount),
                                    ),
                                    cx,
                                )
                                .text_size(crate::tokens::text::COMPACT)
                                .text_color(theme.muted_foreground)
                                .whitespace_nowrap(),
                            ),
                    )
                    .child(window_tabs),
            )
            .child(daily_rows);

        // Top Processes & Top Domains side by side
        let render_rank_card = |title: &str, items: &[TrafficRank], is_process: bool| {
            let max_item = items
                .iter()
                .map(TrafficRank::total)
                .max()
                .unwrap_or(1)
                .max(1);
            let mut list = column().gap_2();
            if items.is_empty() {
                list = list.child(muted(t(locale, Text::Empty), cx));
            } else {
                for entry in items.iter().take(6) {
                    let ratio = (entry.total() as f32 / max_item as f32).clamp(0.04, 1.0);
                    list = list.child(
                        column()
                            .gap_1()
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
                                            .child(
                                                div()
                                                    .w(px(20.))
                                                    .h(px(20.))
                                                    .flex_none()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(if is_process {
                                                        process_icon(&entry.name, "", px(18.), cx)
                                                    } else {
                                                        Icon::new(IconName::Globe)
                                                            .small()
                                                            .text_color(theme.muted_foreground)
                                                            .into_any_element()
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(crate::tokens::text::COMPACT)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .child(entry.name.clone()),
                                            ),
                                    )
                                    .child(
                                        data_text(bytes(entry.total()), cx)
                                            .flex_none()
                                            .whitespace_nowrap()
                                            .text_size(crate::tokens::text::COMPACT)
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
                                    .child(div().h_full().w(relative(ratio)).rounded_full().bg(
                                        if is_process {
                                            theme.chart_3
                                        } else {
                                            theme.chart_1
                                        },
                                    )),
                            ),
                    );
                }
            }
            card(cx)
                .flex_1()
                .min_w(px(260.))
                .p_4()
                .gap_3()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(crate::tokens::text::SECTION)
                        .child(title.to_owned()),
                )
                .child(list)
        };

        // Node Stability card
        let stability_grid = if stability.nodes.is_empty() {
            div()
                .w_full()
                .child(muted(t(locale, Text::NoStabilityData), cx))
        } else {
            let mut grid = div().w_full().grid().grid_cols(4).gap_2p5();
            for node in &stability.nodes {
                let pct_color = if node.success_pct >= 95 {
                    theme.success
                } else if node.success_pct >= 75 {
                    theme.warning
                } else {
                    theme.danger
                };
                let avg_label = node
                    .avg_ms
                    .map_or_else(|| "—".into(), |ms| format!("{ms} ms"));
                let jitter_label = node
                    .jitter_ms
                    .map_or_else(|| "—".into(), |ms| format!("±{ms} ms"));
                grid = grid.child(
                    column()
                        .w_full()
                        .h_full()
                        .min_w_0()
                        .p_3()
                        .gap_1p5()
                        .rounded(px(8.))
                        .bg(theme.muted)
                        .child(
                            row()
                                .w_full()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(crate::tokens::text::BODY)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .truncate()
                                        .child(node.name.clone()),
                                )
                                .child(
                                    data_text(format!("{}%", node.success_pct), cx)
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .text_size(crate::tokens::text::CAPTION)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pct_color),
                                ),
                        )
                        .child(
                            data_text(format!("avg {avg_label} · jitter {jitter_label}"), cx)
                                .text_size(crate::tokens::text::CAPTION)
                                .text_color(theme.muted_foreground)
                                .truncate(),
                        ),
                );
            }
            grid
        };
        let stability_card = card(cx)
            .p_4()
            .gap_3()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(crate::tokens::text::SECTION)
                    .child(t(locale, Text::NodeStabilityTitle)),
            )
            .child(stability_grid);

        column()
            .id("history-observability-scroll")
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .gap_3p5()
            .pr_1()
            .child(summary_card)
            .child(
                row()
                    .w_full()
                    .items_stretch()
                    .gap_3()
                    .child(render_rank_card(
                        t(locale, Text::ByProcess),
                        &top_processes,
                        true,
                    ))
                    .child(render_rank_card(
                        t(locale, Text::ByDomain),
                        &top_domains,
                        false,
                    )),
            )
            .child(stability_card)
    }
}
