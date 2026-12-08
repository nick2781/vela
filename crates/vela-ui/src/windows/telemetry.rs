use super::{Locale, Text, bytes, card, column, control, data_text, row, t};
use crate::stores::AppStores;
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Icon, Selectable, Sizable,
        button::{Button, ButtonVariants},
        chart::AreaChart,
    },
    *,
};

pub(super) fn rate(value: u64) -> String {
    format!("{}/s", bytes(value))
}

pub(super) struct TelemetryPanel {
    stores: AppStores,
    compact: bool,
    seconds: usize,
    _subscriptions: Vec<Subscription>,
}

impl TelemetryPanel {
    pub(super) fn new(stores: AppStores, compact: bool, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.telemetry, |_, _, cx| cx.notify()),
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
        ];
        Self {
            stores,
            compact,
            seconds: 300,
            _subscriptions: subscriptions,
        }
    }
}

fn metric(value: &str, label: Text, icon: IconName, color: Hsla, locale: Locale, cx: &App) -> Div {
    let (number, unit) = value.split_once(' ').unwrap_or((value, ""));
    column()
        .gap_1()
        .flex_1()
        .min_w_0()
        .px_3()
        .py_2()
        .child(
            row()
                .gap_1p5()
                .text_size(px(11.))
                .text_color(cx.theme().muted_foreground)
                .child(Icon::new(icon).xsmall().text_color(color))
                .child(div().min_w_0().truncate().child(t(locale, label))),
        )
        .child(
            row()
                .items_baseline()
                .gap_1()
                .min_w_0()
                .child(
                    data_text(number.to_owned(), cx)
                        .text_size(px(23.))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(
                    data_text(unit.to_owned(), cx)
                        .text_size(px(10.))
                        .text_color(cx.theme().muted_foreground),
                ),
        )
}

fn shade(color: Hsla, opacity: f32) -> Background {
    linear_gradient(
        180.,
        linear_color_stop(color.opacity(opacity), 0.),
        linear_color_stop(color.opacity(0.01), 1.),
    )
}

fn time_ago(seconds: usize, locale: Locale) -> String {
    if seconds == 0 {
        return t(locale, Text::Now).into();
    }
    let minutes = seconds / 60;
    let seconds = seconds % 60;
    if minutes == 0 {
        format!("−{seconds}s")
    } else {
        format!("−{minutes}:{seconds:02}")
    }
}

impl Render for TelemetryPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let data = &self.stores.telemetry.read(cx).0;
        let download = cx.theme().chart_1;
        let upload = cx.theme().chart_2;
        let secondary = cx.theme().muted_foreground;
        let mut metrics = row()
            .w_full()
            .gap_0()
            .py_0p5()
            .bg(cx.theme().muted)
            .rounded(px(7.));
        for (index, (value, label, icon, color)) in [
            (
                rate(data.traffic.download),
                Text::Download,
                IconName::ArrowDown,
                download,
            ),
            (
                rate(data.traffic.upload),
                Text::Upload,
                IconName::ArrowUp,
                upload,
            ),
            (
                data.active_connections.to_string(),
                Text::Connections,
                IconName::Activity,
                secondary,
            ),
            (bytes(data.memory), Text::Memory, IconName::Cpu, secondary),
        ]
        .into_iter()
        .enumerate()
        {
            if index > 0 {
                metrics = metrics.child(div().w(px(1.)).h(px(34.)).bg(cx.theme().border));
            }
            metrics = metrics.child(metric(&value, label, icon, color, locale, cx));
        }

        let history = &data.history[data.history.len().saturating_sub(self.seconds)..];
        let points: Vec<_> = history
            .iter()
            .enumerate()
            .map(|(index, sample)| {
                (
                    time_ago(history.len() - index - 1, locale),
                    sample.download,
                    sample.upload,
                )
            })
            .collect();
        let ceiling = points
            .iter()
            .map(|(_, down, up)| (*down).max(*up))
            .max()
            .unwrap_or(0)
            .checked_next_power_of_two()
            .unwrap_or(u64::MAX)
            .max(1024);
        let chart = AreaChart::new(points)
            .id("traffic-chart")
            .x(|point| point.0.clone())
            .y(|point| point.1 as f64)
            .stroke(download)
            .fill(shade(download, 0.23))
            .linear()
            .name(t(locale, Text::Download))
            .y(|point| point.2 as f64)
            .stroke(upload)
            .fill(shade(upload, 0.13))
            .linear()
            .name(t(locale, Text::Upload))
            .y_domain(0., ceiling as f64)
            .y_padding(0., 0.)
            .y_axis(true)
            .y_tick_count(5)
            .y_tick_format(|value| rate(value as u64))
            .x_tick_count(5)
            .grid_columns(5)
            .grid_dashed(false)
            .tooltip_value(|_, _, value| rate(value as u64).into())
            .accessibility_label(t(locale, Text::Throughput))
            .appear(false);

        let mut ranges = row().gap_0().p(px(2.)).rounded(px(6.)).bg(cx.theme().muted);
        for (seconds, label) in [(60, Text::OneMinute), (300, Text::FiveMinutes)] {
            let selected = seconds == self.seconds;
            ranges = ranges.child(
                Button::new(("traffic-range", seconds))
                    .small()
                    .custom(control(cx, selected, cx.theme().accent_foreground))
                    .selected(selected)
                    .label(t(locale, label))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.seconds = seconds;
                        cx.notify();
                    })),
            );
        }
        let totals = row()
            .gap_3()
            .child(
                div()
                    .text_size(px(10.))
                    .text_color(secondary)
                    .child(t(locale, Text::TotalTraffic)),
            )
            .child(
                data_text(format!("↓ {}", bytes(data.download_total)), cx)
                    .text_size(px(11.))
                    .text_color(download),
            )
            .child(
                data_text(format!("↑ {}", bytes(data.upload_total)), cx)
                    .text_size(px(11.))
                    .text_color(upload),
            );

        card(cx)
            .p_3()
            .gap_2()
            .flex_shrink_0()
            .child(
                row()
                    .gap_3()
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t(locale, Text::Throughput)),
                    )
                    .child(div().flex_1())
                    .child(totals)
                    .child(ranges),
            )
            .child(metrics)
            .child(
                div()
                    .w_full()
                    .h(px(if self.compact { 132. } else { 188. }))
                    .child(chart),
            )
    }
}
