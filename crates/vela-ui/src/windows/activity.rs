use super::{
    Page, Text, bytes, card, column, data_text,
    hero_map::{
        ActiveExitInfo, format_route_hops, render_mirror_waveform, render_world_map_canvas,
        resolve_active_exit, resolve_map_topology, route_accent,
    },
    muted,
    palette::NavigatePage,
    rate, row, t,
};
use crate::{stores::AppStores, tokens::text};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Icon, Sizable,
        button::{Button, ButtonVariants},
    },
    prelude::FluentBuilder as _,
    *,
};
use std::time::{Duration, Instant};
use vela_domain::AppCommand;

pub(super) struct ActivityView {
    stores: AppStores,
    onboarding_dismissed: bool,
    connected_since: Option<Instant>,
    anim_epoch: Instant,
    _subscriptions: Vec<Subscription>,
}

impl ActivityView {
    pub(super) fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
            cx.observe(&stores.profiles, |_, _, cx| cx.notify()),
            cx.observe(&stores.proxies, |_, _, cx| cx.notify()),
            cx.observe(&stores.telemetry, |_, _, cx| cx.notify()),
            cx.observe(&stores.connections, |_, _, cx| cx.notify()),
            cx.observe(&stores.traffic_history, |_, _, cx| cx.notify()),
            cx.observe(&stores.node_geo, |_, _, cx| cx.notify()),
            cx.observe(&stores.egress, |_, _, cx| cx.notify()),
            cx.observe(&stores.bridge, |_, _, cx| cx.notify()),
        ];
        let settings = stores.settings.read(cx).snapshot.clone();
        let connected_since = if settings.connected {
            if settings.mock {
                Instant::now().checked_sub(Duration::from_secs(14 * 60 + 28))
            } else {
                Some(Instant::now())
            }
        } else {
            None
        };
        Self {
            stores,
            onboarding_dismissed: false,
            connected_since,
            anim_epoch: Instant::now(),
            _subscriptions: subscriptions,
        }
    }
}

fn split_metric(formatted: &str) -> (&str, &str) {
    formatted.split_once(' ').unwrap_or((formatted, ""))
}

fn format_duration_hms(elapsed: Duration) -> String {
    let total = elapsed.as_secs();
    let hours = total / 3600;
    let mins = (total % 3600) / 60;
    let secs = total % 60;
    format!("{hours:02}:{mins:02}:{secs:02}")
}

fn render_jump_tile(
    id: &'static str,
    icon: IconName,
    accent: Hsla,
    title: &'static str,
    subtitle: String,
    target: Page,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let dark = theme.mode.is_dark();
    div()
        .id(id)
        .w_full()
        .h(px(58.))
        .px_3p5()
        .rounded(px(12.))
        .bg(theme.group_box)
        .border_1()
        .border_color(theme.border.opacity(if dark { 0.72 } else { 0.88 }))
        .cursor_pointer()
        .hover(|s| {
            s.bg(theme.list_hover)
                .border_color(theme.border.opacity(1.0))
        })
        .flex()
        .items_center()
        .justify_between()
        .gap_2p5()
        .on_click(move |_, window, cx| {
            window.dispatch_action(Box::new(NavigatePage(target)), cx);
        })
        .child(
            row()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_2p5()
                .child(
                    div()
                        .size(px(32.))
                        .flex_none()
                        .rounded(px(8.))
                        .bg(accent.opacity(if dark { 0.16 } else { 0.11 }))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new(icon).small().text_color(accent)),
                )
                .child(
                    column()
                        .flex_1()
                        .min_w_0()
                        .gap(px(1.))
                        .child(
                            div()
                                .text_size(text::COMPACT)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .whitespace_nowrap()
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(text::BADGE)
                                .text_color(theme.muted_foreground)
                                .truncate()
                                .child(subtitle),
                        ),
                ),
        )
        .child(
            div()
                .flex_none()
                .text_size(text::COMPACT)
                .text_color(theme.muted_foreground.opacity(0.75))
                .child("›"),
        )
        .into_any_element()
}

impl Render for ActivityView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let is_zh = matches!(locale, crate::i18n::Locale::ZhCn);
        let theme = cx.theme();
        let dark = theme.mode.is_dark();
        let settings = self.stores.settings.read(cx).snapshot.clone();
        let profiles = self.stores.profiles.read(cx).0.clone();
        let proxies = self.stores.proxies.read(cx).0.clone();
        let telemetry = self.stores.telemetry.read(cx).0.clone();
        let connections = self.stores.connections.read(cx).0.clone();
        let traffic_history = self.stores.traffic_history.read(cx).0.clone();
        let node_geo = self.stores.node_geo.read(cx).0.clone();
        let egress_result = self.stores.egress.read(cx).result.clone();
        let focus_mode = self.stores.focus_mode(cx);

        if settings.connected {
            if self.connected_since.is_none() {
                self.connected_since = Some(Instant::now());
            }
        } else {
            self.connected_since = None;
        }
        let uptime_text = self
            .connected_since
            .map(|since| format_duration_hms(since.elapsed()))
            .unwrap_or_else(|| "00:00:00".into());

        let exit: ActiveExitInfo = resolve_active_exit(
            settings.mode,
            &proxies,
            egress_result.as_deref(),
            &node_geo,
            locale,
        );
        let topology = resolve_map_topology(
            settings.mode,
            &proxies,
            &connections,
            &node_geo,
            &exit,
            locale,
        );

        let session_total = telemetry
            .upload_total
            .saturating_add(telemetry.download_total);
        let today_total = traffic_history
            .today()
            .map(|day| day.upload.saturating_add(day.download))
            .filter(|&sum| sum > session_total)
            .unwrap_or(session_total);

        let protected = settings.connected && (settings.system_proxy || settings.tun);
        let status_accent = if protected {
            theme.chart_1
        } else if settings.connected {
            theme.success
        } else {
            theme.muted_foreground
        };
        let status_label = if protected {
            t(locale, Text::ProtectedStatus)
        } else if settings.connected {
            t(locale, Text::EngineStandby)
        } else {
            t(locale, Text::Disconnected)
        };
        let toggle_action_label = if !settings.connected {
            t(locale, Text::ConnectAction)
        } else if protected {
            t(locale, Text::DisconnectAction)
        } else {
            t(locale, Text::ConnectAction)
        };

        // ─── 1. Panoramic World Map Topology Stage ─────────────────────────────
        let stage_bg = if dark {
            linear_gradient(
                180.,
                linear_color_stop(theme.group_box.opacity(0.88), 0.),
                linear_color_stop(theme.background.opacity(0.95), 1.),
            )
        } else {
            linear_gradient(
                180.,
                linear_color_stop(theme.group_box, 0.),
                linear_color_stop(theme.secondary.opacity(0.65), 1.),
            )
        };

        let today_formatted = bytes(today_total);
        let (today_num, today_unit) = split_metric(&today_formatted);

        let status_toggle_stores = self.stores.clone();
        let connected = settings.connected;
        let system_proxy = settings.system_proxy;
        let tun = settings.tun;
        let status_pill_bar = row()
            .h(px(34.))
            .px_3p5()
            .gap_2p5()
            .items_center()
            .rounded_full()
            .bg(if dark {
                theme.background.opacity(0.86)
            } else {
                theme.group_box.opacity(0.96)
            })
            .border_1()
            .border_color(if protected {
                status_accent.opacity(if dark { 0.40 } else { 0.35 })
            } else {
                theme.border
            })
            .shadow_xs()
            .child(
                Icon::new(if protected {
                    IconName::ShieldCheck
                } else {
                    IconName::Shield
                })
                .small()
                .text_color(status_accent),
            )
            .child(
                div()
                    .text_size(text::COMPACT)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.foreground)
                    .whitespace_nowrap()
                    .child(status_label),
            )
            .child(
                data_text(uptime_text, cx)
                    .text_size(text::COMPACT)
                    .text_color(theme.muted_foreground)
                    .whitespace_nowrap(),
            )
            .child(div().w(px(1.)).h(px(12.)).bg(theme.border))
            .child(
                div()
                    .id("hero-status-toggle")
                    .cursor_pointer()
                    .px_1()
                    .rounded(px(4.))
                    .text_size(text::COMPACT)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if protected {
                        theme.muted_foreground
                    } else {
                        theme.chart_1
                    })
                    .hover(|s| s.text_color(theme.foreground))
                    .whitespace_nowrap()
                    .child(toggle_action_label)
                    .on_click(move |_, _, cx| {
                        if !connected {
                            status_toggle_stores.send(AppCommand::StartCore, cx);
                        } else if protected {
                            if system_proxy {
                                status_toggle_stores.send(AppCommand::SetSystemProxy(false), cx);
                            }
                            if tun {
                                status_toggle_stores.send(AppCommand::SetTun(false), cx);
                            }
                        } else {
                            status_toggle_stores.send(AppCommand::SetSystemProxy(true), cx);
                        }
                    }),
            );

        let show_route_legend =
            protected && !topology.is_direct_only && !topology.routes.is_empty();

        let route_legend = show_route_legend.then(|| {
            let legend_rows: Vec<AnyElement> = topology
                .routes
                .iter()
                .take(3)
                .enumerate()
                .map(|(idx, route)| {
                    let accent = route_accent(route.color_idx, protected, cx);
                    let path_text =
                        format_route_hops(topology.mode, &topology.origin_label, &route.hops);
                    div()
                        .id(("hero-route-legend", idx))
                        .cursor_pointer()
                        .rounded(px(5.))
                        .px_1p5()
                        .py(px(2.))
                        .hover(|s| s.bg(theme.list_hover.opacity(0.65)))
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(NavigatePage(Page::Policy)), cx);
                        })
                        .child(
                            row()
                                .items_center()
                                .gap_2()
                                .child(div().size(px(6.)).flex_none().rounded_full().bg(accent))
                                .child(
                                    div()
                                        .text_size(text::BADGE)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.foreground)
                                        .min_w(px(72.))
                                        .max_w(px(136.))
                                        .flex_none()
                                        .truncate()
                                        .child(route.policy.clone()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(text::BADGE)
                                        .text_color(theme.muted_foreground)
                                        .whitespace_nowrap()
                                        .child(path_text),
                                )
                                .when(route.connections > 0, |r| {
                                    r.child(
                                        data_text(route.connections.to_string(), cx)
                                            .ml_2()
                                            .flex_none()
                                            .text_size(text::BADGE)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(accent),
                                    )
                                }),
                        )
                        .into_any_element()
                })
                .collect();

            div()
                .absolute()
                .left_3()
                .bottom_3()
                .px_2()
                .py_1p5()
                .rounded(px(9.))
                .bg(if dark {
                    theme.background.opacity(0.80)
                } else {
                    theme.group_box.opacity(0.92)
                })
                .border_1()
                .border_color(theme.border.opacity(if dark { 0.70 } else { 0.85 }))
                .shadow_xs()
                .child(column().gap(px(2.)).children(legend_rows))
        });

        let role_color_key = protected.then(|| {
            let direct_dot = div()
                .size(px(6.5))
                .flex_none()
                .rounded_full()
                .bg(theme.success);
            let rule_dot = div()
                .size(px(6.5))
                .flex_none()
                .rounded_full()
                .bg(theme.chart_1);
            let relay_ring = div()
                .size(px(7.5))
                .flex_none()
                .rounded_full()
                .border_1()
                .border_color(theme.chart_4);
            let mut key_row = row().items_center().gap_3();
            match settings.mode {
                vela_domain::OutboundMode::Direct => {
                    key_row = key_row.child(
                        row().items_center().gap_1p5().child(direct_dot).child(
                            div()
                                .text_size(text::BADGE)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .whitespace_nowrap()
                                .child(if is_zh {
                                    "直连 · 全部流量直连"
                                } else {
                                    "Direct · All traffic direct"
                                }),
                        ),
                    );
                }
                vela_domain::OutboundMode::Global => {
                    key_row = key_row.child(
                        row().items_center().gap_1p5().child(rule_dot).child(
                            div()
                                .text_size(text::BADGE)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .whitespace_nowrap()
                                .child(if is_zh {
                                    "全局出口 · 不区分直连与规则"
                                } else {
                                    "Global · Single exit (no Direct/Rule split)"
                                }),
                        ),
                    );
                }
                vela_domain::OutboundMode::Rule => {
                    key_row = key_row
                        .child(
                            row().items_center().gap_1p5().child(direct_dot).child(
                                div()
                                    .text_size(text::BADGE)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.muted_foreground)
                                    .whitespace_nowrap()
                                    .child(if is_zh { "直连起点" } else { "Direct" }),
                            ),
                        )
                        .child(
                            row().items_center().gap_1p5().child(rule_dot).child(
                                div()
                                    .text_size(text::BADGE)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.muted_foreground)
                                    .whitespace_nowrap()
                                    .child(if is_zh { "规则出口" } else { "Rule Exit" }),
                            ),
                        )
                        .child(
                            row().items_center().gap_1p5().child(relay_ring).child(
                                div()
                                    .text_size(text::BADGE)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.muted_foreground)
                                    .whitespace_nowrap()
                                    .child(if is_zh { "链式中转" } else { "Relay" }),
                            ),
                        );
                }
            }
            div()
                .absolute()
                .left_3()
                .top_3()
                .px_2p5()
                .py(px(3.))
                .rounded_full()
                .bg(if dark {
                    theme.background.opacity(0.78)
                } else {
                    theme.group_box.opacity(0.92)
                })
                .border_1()
                .border_color(theme.border.opacity(if dark { 0.70 } else { 0.85 }))
                .child(key_row)
        });

        let hero_stage = div()
            .relative()
            .w_full()
            .flex_1()
            .min_h(px(260.))
            .rounded(px(14.))
            .border_1()
            .border_color(theme.border.opacity(if dark { 0.72 } else { 0.88 }))
            .bg(stage_bg)
            .overflow_hidden()
            .child(render_world_map_canvas(
                &topology,
                protected,
                show_route_legend,
                settings.mock,
                locale,
                self.anim_epoch,
                cx,
            ))
            .when_some(role_color_key, |stage, key| stage.child(key))
            .when(settings.mock, |stage| {
                stage.child(
                    div()
                        .absolute()
                        .top_3()
                        .right_3()
                        .px_2p5()
                        .py(px(2.))
                        .rounded_full()
                        .bg(if dark {
                            theme.background.opacity(0.76)
                        } else {
                            theme.group_box.opacity(0.88)
                        })
                        .border_1()
                        .border_color(theme.border.opacity(0.75))
                        .text_size(text::BADGE)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.muted_foreground)
                        .child(t(locale, Text::DemoNotice)),
                )
            })
            .when_some(route_legend, |stage, legend| stage.child(legend))
            // Hero status pill: bottom-right when route legend is visible (zero overlap at any
            // width), or centered at bottom when standby/direct.
            .child(
                div()
                    .absolute()
                    .bottom_3()
                    .when(show_route_legend, |d| d.right_3())
                    .when(!show_route_legend, |d| {
                        d.left_0().right_0().flex().justify_center()
                    })
                    .child(status_pill_bar),
            );

        // ─── 2. Mirror-Bar Live Throughput & Today Traffic Strip ───────────────
        let down_fmt = rate(telemetry.traffic.download);
        let (down_num, down_unit) = split_metric(&down_fmt);
        let up_fmt = rate(telemetry.traffic.upload);
        let (up_num, up_unit) = split_metric(&up_fmt);
        let wave_samples: Vec<(u64, u64)> = telemetry
            .history
            .iter()
            .rev()
            .take(64)
            .rev()
            .map(|s| (s.download, s.upload))
            .collect();

        let throughput_strip = card(cx)
            .w_full()
            .flex_none()
            .h(px(64.))
            .rounded(px(12.))
            .px_4()
            .py_2()
            .justify_center()
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap_5()
                    .child(
                        row()
                            .flex_none()
                            .items_center()
                            .gap_5()
                            .child(
                                column()
                                    .gap(px(1.))
                                    .min_w(px(108.))
                                    .child(
                                        row()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_size(text::BADGE)
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme.chart_1)
                                                    .child("↓"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(text::BADGE)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme.chart_1)
                                                    .child("DOWNLOAD"),
                                            ),
                                    )
                                    .child(
                                        row()
                                            .items_baseline()
                                            .gap_1()
                                            .child(
                                                data_text(down_num.to_owned(), cx)
                                                    .text_size(px(17.))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme.foreground),
                                            )
                                            .child(
                                                data_text(down_unit.to_owned(), cx)
                                                    .text_size(text::CAPTION)
                                                    .text_color(theme.muted_foreground),
                                            ),
                                    ),
                            )
                            .child(
                                column()
                                    .gap(px(1.))
                                    .min_w(px(104.))
                                    .child(
                                        row()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_size(text::BADGE)
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme.chart_2)
                                                    .child("↑"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(text::BADGE)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme.chart_2)
                                                    .child("UPLOAD"),
                                            ),
                                    )
                                    .child(
                                        row()
                                            .items_baseline()
                                            .gap_1()
                                            .child(
                                                data_text(up_num.to_owned(), cx)
                                                    .text_size(px(17.))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme.foreground),
                                            )
                                            .child(
                                                data_text(up_unit.to_owned(), cx)
                                                    .text_size(text::CAPTION)
                                                    .text_color(theme.muted_foreground),
                                            ),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(40.))
                            .child(render_mirror_waveform(wave_samples, cx)),
                    )
                    .child(div().w(px(1.)).h(px(28.)).bg(theme.border.opacity(0.75)))
                    .child(
                        div()
                            .id("strip-kpi-today")
                            .flex_none()
                            .cursor_pointer()
                            .rounded(px(8.))
                            .px_2()
                            .py_1()
                            .hover(|s| s.bg(theme.list_hover.opacity(0.7)))
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(NavigatePage(Page::History)), cx);
                            })
                            .child(
                                column()
                                    .items_end()
                                    .gap(px(1.))
                                    .child(
                                        div()
                                            .text_size(text::BADGE)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.muted_foreground.opacity(0.88))
                                            .whitespace_nowrap()
                                            .child(t(locale, Text::TodayTraffic)),
                                    )
                                    .child(
                                        row()
                                            .items_baseline()
                                            .gap_1()
                                            .child(
                                                data_text(today_num.to_owned(), cx)
                                                    .text_size(px(17.))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme.foreground),
                                            )
                                            .child(
                                                data_text(today_unit.to_owned(), cx)
                                                    .text_size(text::CAPTION)
                                                    .text_color(theme.muted_foreground),
                                            )
                                            .child(
                                                div()
                                                    .text_size(text::CAPTION)
                                                    .text_color(theme.muted_foreground.opacity(0.8))
                                                    .child("›"),
                                            ),
                                    ),
                            ),
                    ),
            );

        // ─── 3. Compact Quick-Jump Strip (hidden in collapsed Focus Mode) ──────
        let quick_jumps = (!focus_mode).then(|| {
            let group_count = proxies.groups.len();
            let policy_sub = match (&exit.leaf_node, exit.delay_ms) {
                (Some(node), Some(ms)) => format!("{node} · {ms} ms"),
                (Some(node), None) => node.clone(),
                (None, _) => {
                    if is_zh {
                        format!("{group_count} 个策略组")
                    } else {
                        format!("{group_count} groups")
                    }
                }
            };

            let active_count = telemetry.active_connections;
            let conn_sub = if is_zh {
                format!("{active_count} 条活跃连接")
            } else {
                format!("{active_count} active")
            };

            let probe_sub = egress_result
                .as_deref()
                .and_then(|res| res.as_ref().ok())
                .and_then(|rep| rep.address.as_ref().ok())
                .map(|addr| {
                    if !addr.location.trim().is_empty() {
                        format!("{} · {}", addr.location, addr.ip)
                    } else {
                        addr.ip.to_string()
                    }
                })
                .or_else(|| {
                    protected
                        .then(|| topology.routes.first().and_then(|r| r.hops.last()))
                        .flatten()
                        .map(|hop| format!("{} · {}", hop.label, hop.ip))
                })
                .unwrap_or_else(|| {
                    if is_zh {
                        "出口 IP 与连通性".into()
                    } else {
                        "Exit IP & services".into()
                    }
                });

            let selected_profile = profiles
                .selected
                .as_ref()
                .and_then(|id| profiles.profiles.iter().find(|p| &p.id == id));
            let profile_sub = match selected_profile {
                Some(p) => {
                    if let Some(usage) = p
                        .subscription
                        .as_ref()
                        .filter(|u| u.total.is_some_and(|total| total > 0))
                    {
                        let rem = usage
                            .total
                            .unwrap_or(0)
                            .saturating_sub(usage.upload.saturating_add(usage.download));
                        format!("{} {}", bytes(rem), t(locale, Text::RemainingQuota))
                    } else {
                        p.name.clone()
                    }
                }
                None => t(locale, Text::NoProfile).to_owned(),
            };

            div()
                .flex_none()
                .grid()
                .grid_cols(4)
                .w_full()
                .gap_3()
                .child(render_jump_tile(
                    "jump-policies",
                    IconName::Waypoints,
                    theme.chart_1,
                    t(locale, Text::Policy),
                    policy_sub,
                    Page::Policy,
                    cx,
                ))
                .child(render_jump_tile(
                    "jump-connections",
                    IconName::ArrowLeftRight,
                    theme.chart_3,
                    t(locale, Text::Requests),
                    conn_sub,
                    Page::Requests,
                    cx,
                ))
                .child(render_jump_tile(
                    "jump-probe",
                    IconName::Radar,
                    theme.chart_2,
                    t(locale, Text::Connectivity),
                    probe_sub,
                    Page::Connectivity,
                    cx,
                ))
                .child(render_jump_tile(
                    "jump-profiles",
                    IconName::FileText,
                    theme.chart_4,
                    t(locale, Text::Profiles),
                    profile_sub,
                    Page::Profiles,
                    cx,
                ))
        });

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
            .size_full()
            .min_h_0()
            .gap_3()
            .when_some(onboarding_card, |col, card_el| col.child(card_el))
            .child(hero_stage)
            .child(throughput_strip)
            .when_some(quick_jumps, |col, strip| col.child(strip))
    }
}
