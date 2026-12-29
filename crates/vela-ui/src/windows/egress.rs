use super::{
    Locale, Text, card, column, data_text, error_text, muted, palette::OpenConnectivityTool, row,
    segment_group, segment_tab, t,
};
use crate::{stores::AppStores, tokens::text};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::FluentBuilder as _,
    *,
};
use vela_domain::{
    AppCommand, EgressReport, EndpointProbeLeg, EndpointProbeReport, ExitAddress, LanProxy,
    ServiceCategory, ServiceCheck, ServiceStatus, VelaError,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum CategoryFilter {
    #[default]
    All,
    Ai,
    Streaming,
    Developer,
}

impl CategoryFilter {
    const ALL: [(Self, Text); 4] = [
        (Self::All, Text::AllServices),
        (Self::Ai, Text::CategoryAi),
        (Self::Streaming, Text::CategoryStreaming),
        (Self::Developer, Text::CategoryDeveloper),
    ];

    fn matches(self, category: ServiceCategory) -> bool {
        match self {
            Self::All => true,
            Self::Ai => category == ServiceCategory::Ai,
            Self::Streaming => category == ServiceCategory::Streaming,
            Self::Developer => category == ServiceCategory::Developer,
        }
    }
}

pub(super) struct EgressView {
    stores: AppStores,
    full_mode: bool,
    category: CategoryFilter,
    selected_proxy: Option<String>,
    probe_input: Option<Entity<InputState>>,
    probe_locale: Option<Locale>,
    _subscriptions: Vec<Subscription>,
}

impl EgressView {
    pub(super) fn full(stores: AppStores, cx: &mut Context<Self>) -> Self {
        Self::with_mode(stores, true, cx)
    }

    fn with_mode(stores: AppStores, full_mode: bool, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
            cx.observe(&stores.egress, |_, _, cx| cx.notify()),
            cx.observe(&stores.proxies, |_, _, cx| cx.notify()),
        ];
        Self {
            stores,
            full_mode,
            category: CategoryFilter::All,
            selected_proxy: None,
            probe_input: None,
            probe_locale: None,
            _subscriptions: subscriptions,
        }
    }

    fn ensure_probe_input(
        &mut self,
        locale: Locale,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let input = if let Some(existing) = &self.probe_input {
            existing.clone()
        } else {
            let input = cx.new(|cx| InputState::new(window, cx));
            self._subscriptions.push(cx.subscribe(
                &input,
                |view, state, event: &InputEvent, cx| match event {
                    InputEvent::PressEnter { .. } => {
                        let target = state.read(cx).value().trim().to_owned();
                        if !target.is_empty() {
                            view.stores.run_endpoint_probe(target, cx);
                        }
                    }
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ));
            self.probe_input = Some(input.clone());
            input
        };
        if self.probe_locale != Some(locale) {
            input.update(cx, |state, cx| {
                state.set_placeholder(t(locale, Text::CustomEndpointPlaceholder), window, cx);
            });
            self.probe_locale = Some(locale);
        }
        input
    }

    fn render_compact(&mut self, cx: &mut Context<Self>) -> Div {
        let locale = self.stores.locale(cx);
        let state = self.stores.settings.read(cx).snapshot.clone();
        let egress = self.stores.egress.read(cx);
        let pending = egress.pending;
        let result = egress.result.clone();
        let sharing = state.lan_proxy.is_some();
        let stores_lan = self.stores.clone();
        let stores_check = self.stores.clone();

        let mut panel = card(cx).p_4().gap_3().flex_none().child(
            row()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(crate::tokens::text::SECTION)
                        .truncate()
                        .child(t(locale, Text::Egress)),
                )
                .child(
                    row()
                        .flex_none()
                        .gap_1p5()
                        .child(
                            Button::new("lan-share")
                                .small()
                                .ghost()
                                .icon(IconName::QrCode)
                                .label(t(
                                    locale,
                                    if sharing {
                                        Text::LanStop
                                    } else {
                                        Text::LanStart
                                    },
                                ))
                                .disabled(state.busy || !state.connected)
                                .on_click(move |_, _, cx| {
                                    stores_lan.send(AppCommand::SetLanSharing(!sharing), cx)
                                }),
                        )
                        .child(
                            Button::new("check-egress")
                                .small()
                                .icon(IconName::Radar)
                                .label(t(
                                    locale,
                                    if pending {
                                        Text::Working
                                    } else {
                                        Text::CheckEgress
                                    },
                                ))
                                .disabled(pending || !state.connected)
                                .on_click(move |_, _, cx| stores_check.run_egress_check(cx)),
                        )
                        .child(
                            Button::new("open-connectivity-tool")
                                .small()
                                .ghost()
                                .icon(IconName::ArrowUpRight)
                                .tooltip(t(locale, Text::OpenConnectivityTool))
                                .accessibility_label(t(locale, Text::OpenConnectivityTool))
                                .on_click(|_, window, cx| {
                                    window.dispatch_action(Box::new(OpenConnectivityTool), cx)
                                }),
                        ),
                ),
        );

        if let Some(proxy) = &state.lan_proxy {
            panel = panel.child(
                lan_details(proxy, locale, cx)
                    .id("lan-details")
                    .test_support(),
            );
        }

        match result.as_deref() {
            Some(Ok(report)) => {
                panel = panel.child(
                    compact_report_result(report, locale, cx)
                        .id("egress-result")
                        .test_support(),
                );
            }
            Some(Err(error)) => panel = panel.child(error_text(error.to_string(), cx)),
            None if !pending => {
                panel = panel.child(
                    muted(t(locale, Text::RunCheckPrompt), cx)
                        .text_size(crate::tokens::text::COMPACT),
                );
            }
            None => {}
        }
        panel
    }

    fn render_full(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let locale = self.stores.locale(cx);
        let theme = cx.theme().clone();
        let state = self.stores.settings.read(cx).snapshot.clone();
        let egress = self.stores.egress.read(cx);
        let pending = egress.pending;
        let result = egress.result.clone();
        let probe_pending = egress.probe_pending;
        let probe_result = egress.probe_result.clone();
        let sharing = state.lan_proxy.is_some();

        let probe_input = self.ensure_probe_input(locale, window, cx);
        let probe_text = probe_input.read(cx).value().trim().to_owned();
        let can_probe = !probe_text.is_empty() && !probe_pending && state.connected;

        let report_text = result
            .as_deref()
            .and_then(|r| r.as_ref().ok())
            .map(EgressReport::format_report);
        let selected_proxy = self.selected_proxy.clone();
        let proxy_choices: Vec<String> = {
            let snap = self.stores.proxies.read(cx).0.clone();
            let mut names = Vec::new();
            for group in &snap.groups {
                if !names.contains(&group.name) {
                    names.push(group.name.clone());
                }
                for node in &group.nodes {
                    if !matches!(node.name.as_str(), "DIRECT" | "REJECT")
                        && !names.contains(&node.name)
                    {
                        names.push(node.name.clone());
                    }
                }
            }
            names
        };
        let proxy_label = selected_proxy
            .clone()
            .unwrap_or_else(|| t(locale, Text::DefaultRoute).to_owned());
        let entity_for_menu = cx.entity().downgrade();
        let run_proxy = selected_proxy.clone();
        let stores_check = self.stores.clone();
        let stores_lan = self.stores.clone();
        let stores_probe = self.stores.clone();

        // 1. Top Toolbar & Summary Strip
        let mut toolbar = row().w_full().flex_wrap().justify_between().gap_2().child(
            row()
                .flex_wrap()
                .gap_2()
                .child(
                    Button::new("connectivity-target-proxy")
                        .small()
                        .icon(IconName::Waypoints)
                        .label(proxy_label)
                        .child(Icon::new(IconName::ChevronDown).xsmall())
                        .dropdown_menu(move |menu, _, _| {
                            let entity_default = entity_for_menu.clone();
                            let is_default = selected_proxy.is_none();
                            let mut menu = menu.item(
                                PopupMenuItem::new(t(locale, Text::DefaultRoute))
                                    .checked(is_default)
                                    .on_click(move |_, _, cx| {
                                        let _ = entity_default.update(cx, |view, cx| {
                                            view.selected_proxy = None;
                                            cx.notify();
                                        });
                                    }),
                            );
                            if !proxy_choices.is_empty() {
                                menu = menu.separator();
                            }
                            for name in &proxy_choices {
                                let entity_pick = entity_for_menu.clone();
                                let pick = name.clone();
                                let checked = selected_proxy.as_deref() == Some(name.as_str());
                                menu = menu.item(
                                    PopupMenuItem::new(name.clone()).checked(checked).on_click(
                                        move |_, _, cx| {
                                            let _ = entity_pick.update(cx, |view, cx| {
                                                view.selected_proxy = Some(pick.clone());
                                                cx.notify();
                                            });
                                        },
                                    ),
                                );
                            }
                            menu
                        }),
                )
                .child(
                    Button::new("connectivity-run-check")
                        .small()
                        .primary()
                        .icon(IconName::Radar)
                        .label(t(
                            locale,
                            if pending {
                                Text::Working
                            } else {
                                Text::CheckEgress
                            },
                        ))
                        .disabled(pending || !state.connected)
                        .on_click(move |_, _, cx| {
                            if let Some(proxy) = &run_proxy {
                                stores_check.run_proxy_egress_check(proxy.clone(), cx);
                            } else {
                                stores_check.run_egress_check(cx);
                            }
                        }),
                )
                .child(
                    Button::new("connectivity-copy-report")
                        .small()
                        .icon(IconName::Copy)
                        .label(t(locale, Text::CopyReport))
                        .disabled(report_text.is_none())
                        .on_click(move |_, _, cx| {
                            if let Some(text) = &report_text {
                                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                            }
                        }),
                )
                .child(
                    Button::new("connectivity-lan-share")
                        .small()
                        .outline()
                        .icon(IconName::QrCode)
                        .label(t(
                            locale,
                            if sharing {
                                Text::LanStop
                            } else {
                                Text::LanStart
                            },
                        ))
                        .disabled(state.busy || !state.connected)
                        .on_click(move |_, _, cx| {
                            stores_lan.send(AppCommand::SetLanSharing(!sharing), cx)
                        }),
                ),
        );

        if let Some(Ok(report)) = result.as_deref() {
            let reachable = report.reachable_count();
            let total = report.checks.len();
            let avg = report.average_latency_ms();
            toolbar = toolbar.child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .flex_none()
                            .px_2p5()
                            .py_1()
                            .rounded(px(6.))
                            .bg(theme.success.opacity(if theme.mode.is_dark() {
                                0.18
                            } else {
                                0.12
                            }))
                            .text_size(crate::tokens::text::CAPTION)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.success)
                            .whitespace_nowrap()
                            .child(format!(
                                "{reachable} / {total} {}",
                                t(locale, Text::ReachableSummary)
                            )),
                    )
                    .when_some(avg, |r, ms| {
                        r.child(
                            data_text(format!("{} {ms} ms", t(locale, Text::AverageLatency)), cx)
                                .flex_none()
                                .px_2p5()
                                .py_1()
                                .rounded(px(6.))
                                .bg(theme.muted)
                                .text_size(crate::tokens::text::CAPTION)
                                .text_color(latency_color(ms, cx))
                                .whitespace_nowrap(),
                        )
                    }),
            );
        }

        // 2. Dual Exit IP Comparison (Proxy vs Direct)
        let exit_section: Div = match result.as_deref() {
            Some(Ok(report)) => {
                let route_badge = report.proxy_differs_from_direct().map(|differs| {
                    let (label, color) = if differs {
                        (Text::RoutedViaProxy, theme.success)
                    } else {
                        (Text::MatchesDirectIp, theme.warning)
                    };
                    div()
                        .flex_none()
                        .px_2()
                        .py(px(1.5))
                        .rounded_full()
                        .bg(color.opacity(if theme.mode.is_dark() { 0.20 } else { 0.13 }))
                        .text_size(text::BADGE)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(color)
                        .whitespace_nowrap()
                        .child(t(locale, label))
                });
                row()
                    .w_full()
                    .items_stretch()
                    .gap_3()
                    .child(exit_card(
                        "proxy-exit",
                        t(locale, Text::ProxyExit),
                        &report.address,
                        route_badge,
                        locale,
                        cx,
                    ))
                    .child(exit_card(
                        "direct-exit",
                        t(locale, Text::DirectExit),
                        &report.direct_address,
                        None,
                        locale,
                        cx,
                    ))
            }
            Some(Err(error)) => card(cx).p_4().child(error_text(error.to_string(), cx)),
            None => card(cx).p_4().child(
                row().justify_between().gap_3().child(
                    column()
                        .gap_1()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(crate::tokens::text::SECTION)
                                .child(t(locale, Text::Egress)),
                        )
                        .child(muted(t(locale, Text::RunCheckPrompt), cx)),
                ),
            ),
        };

        // 3. Custom URL Probe (Proxy vs Direct)
        let mut custom_probe_card = card(cx)
            .w_full()
            .p_4()
            .gap_3()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(crate::tokens::text::SECTION)
                    .child(t(locale, Text::CustomEndpointProbe)),
            )
            .child(
                row()
                    .w_full()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&probe_input).small()),
                    )
                    .child(
                        Button::new("connectivity-probe-url")
                            .small()
                            .icon(IconName::Play)
                            .label(t(
                                locale,
                                if probe_pending {
                                    Text::Working
                                } else {
                                    Text::TestUrl
                                },
                            ))
                            .disabled(!can_probe)
                            .on_click(move |_, _, cx| {
                                stores_probe.run_endpoint_probe(probe_text.clone(), cx);
                            }),
                    ),
            );
        match probe_result.as_deref() {
            Some(Ok(probe)) => {
                custom_probe_card = custom_probe_card.child(probe_comparison(probe, locale, cx));
            }
            Some(Err(error)) => {
                custom_probe_card = custom_probe_card.child(error_text(error.to_string(), cx));
            }
            None => {}
        }

        // 4. Service Access Matrix (Filterable by Category)
        let service_matrix = match result.as_deref() {
            Some(Ok(report)) => {
                let mut filter_tabs = segment_group(cx);
                for (index, (cat, label)) in CategoryFilter::ALL.into_iter().enumerate() {
                    let selected = self.category == cat;
                    let count = report
                        .checks
                        .iter()
                        .filter(|c| cat.matches(c.category))
                        .count();
                    filter_tabs = filter_tabs.child(
                        segment_tab(
                            ("connectivity-cat", index),
                            format!("{} ({count})", t(locale, label)),
                            selected,
                            cx,
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.category = cat;
                            cx.notify();
                        })),
                    );
                }

                let cards = div().w_full().grid().grid_cols(4).gap_2p5().children(
                    report
                        .checks
                        .iter()
                        .filter(|c| self.category.matches(c.category))
                        .map(|check| service_tile(check, locale, cx)),
                );

                Some(
                    card(cx)
                        .w_full()
                        .p_4()
                        .gap_3()
                        .id("egress-result")
                        .test_support()
                        .child(
                            row()
                                .w_full()
                                .flex_wrap()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_size(crate::tokens::text::SECTION)
                                        .child(t(locale, Text::ServiceAccessMatrix)),
                                )
                                .child(filter_tabs),
                        )
                        .child(cards)
                        .child(
                            muted(t(locale, Text::EgressHint), cx)
                                .text_size(crate::tokens::text::CAPTION),
                        ),
                )
            }
            _ => None,
        };

        let mut container = column()
            .id("connectivity-tool-scroll")
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .gap_3p5()
            .pr_1()
            .child(toolbar)
            .child(exit_section)
            .child(custom_probe_card);

        if let Some(matrix) = service_matrix {
            container = container.child(matrix);
        }
        if let Some(proxy) = &state.lan_proxy {
            container = container.child(
                card(cx).p_4().child(
                    lan_details(proxy, locale, cx)
                        .id("lan-details")
                        .test_support(),
                ),
            );
        }
        container
    }
}

impl Render for EgressView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.full_mode {
            self.render_full(window, cx).into_any_element()
        } else {
            self.render_compact(cx).into_any_element()
        }
    }
}

fn latency_color(ms: u64, cx: &App) -> Hsla {
    let theme = cx.theme();
    if ms < 150 {
        theme.success
    } else if ms < 400 {
        theme.warning
    } else {
        theme.danger
    }
}

fn status_meta(status: ServiceStatus, cx: &App) -> (Text, Hsla) {
    let theme = cx.theme();
    match status {
        ServiceStatus::Reachable => (Text::ServiceReachable, theme.success),
        ServiceStatus::LoginRequired => (Text::ServiceLogin, theme.chart_1),
        ServiceStatus::Restricted => (Text::ServiceRestricted, theme.danger),
        ServiceStatus::Unconfirmed => (Text::ServiceUnknown, theme.warning),
        ServiceStatus::Unreachable => (Text::ServiceUnreachable, theme.muted_foreground),
    }
}

fn exit_card(
    id: &'static str,
    title: &str,
    result: &Result<ExitAddress, VelaError>,
    badge: Option<Div>,
    locale: Locale,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let mut header = row()
        .w_full()
        .min_h(px(22.))
        .justify_between()
        .gap_2()
        .child(
            div()
                .text_size(crate::tokens::text::COMPACT)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .whitespace_nowrap()
                .child(title.to_uppercase()),
        );
    if let Some(badge) = badge {
        header = header.child(badge);
    }

    let mut panel = card(cx)
        .flex_1()
        .min_w(px(260.))
        .p_4()
        .gap_2p5()
        .child(header);
    match result {
        Ok(address) => {
            let ip = address.ip.to_string();
            let ip_copy = ip.clone();
            let network = address.asn.map_or_else(
                || address.network.clone(),
                |asn| format!("AS{asn} {}", address.network),
            );
            panel = panel
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .gap_2()
                        .child(
                            row()
                                .gap_1()
                                .min_w_0()
                                .child(
                                    data_text(ip, cx)
                                        .text_size(crate::tokens::text::PAGE_TITLE)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .truncate(),
                                )
                                .child(
                                    Button::new(id)
                                        .xsmall()
                                        .ghost()
                                        .icon(IconName::Copy)
                                        .accessibility_label(t(locale, Text::CopyAddress))
                                        .on_click(move |_, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                ip_copy.clone(),
                                            ))
                                        }),
                                ),
                        )
                        .child(
                            data_text(format!("{} ms", address.elapsed_ms), cx)
                                .flex_none()
                                .whitespace_nowrap()
                                .text_size(crate::tokens::text::CAPTION)
                                .text_color(latency_color(address.elapsed_ms, cx)),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .gap_4()
                        .flex_wrap()
                        .child(fact(
                            t(locale, Text::ExitLocation),
                            address.location.clone(),
                            cx,
                        ))
                        .child(fact(
                            t(locale, Text::ExitNetwork),
                            network.trim().to_owned(),
                            cx,
                        )),
                );
        }
        Err(error) => {
            panel = panel.child(error_text(error.to_string(), cx));
        }
    }
    panel
}

fn probe_comparison(probe: &EndpointProbeReport, locale: Locale, cx: &App) -> Div {
    column()
        .w_full()
        .gap_2()
        .child(
            data_text(probe.target.clone(), cx)
                .text_size(crate::tokens::text::CAPTION)
                .text_color(cx.theme().muted_foreground)
                .truncate(),
        )
        .child(
            row()
                .w_full()
                .items_stretch()
                .gap_2p5()
                .child(probe_leg_tile(
                    t(locale, Text::ViaProxy),
                    &probe.proxy,
                    locale,
                    cx,
                ))
                .child(probe_leg_tile(
                    t(locale, Text::DirectPath),
                    &probe.direct,
                    locale,
                    cx,
                )),
        )
}

fn probe_leg_tile(label: &str, leg: &EndpointProbeLeg, locale: Locale, cx: &App) -> Div {
    let theme = cx.theme();
    let (status_label, status_color) = status_meta(leg.status, cx);
    let latency = if leg.http_status.is_some() {
        latency_color(leg.elapsed_ms, cx)
    } else {
        theme.muted_foreground
    };
    column()
        .flex_1()
        .min_w(px(200.))
        .p_3()
        .gap_1p5()
        .rounded(px(8.))
        .bg(theme.muted)
        .child(
            row()
                .w_full()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_size(crate::tokens::text::COMPACT)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label.to_owned()),
                )
                .child(
                    data_text(format!("{} ms", leg.elapsed_ms), cx)
                        .flex_none()
                        .whitespace_nowrap()
                        .text_size(crate::tokens::text::COMPACT)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(latency),
                ),
        )
        .child(
            row()
                .gap_2()
                .child(
                    div()
                        .size(px(7.))
                        .rounded_full()
                        .bg(status_color)
                        .flex_none(),
                )
                .child(
                    div()
                        .text_size(crate::tokens::text::COMPACT)
                        .text_color(status_color)
                        .whitespace_nowrap()
                        .child(t(locale, status_label)),
                )
                .when_some(leg.http_status, |r, code| {
                    r.child(
                        data_text(format!("HTTP {code}"), cx)
                            .flex_none()
                            .whitespace_nowrap()
                            .text_size(crate::tokens::text::CAPTION)
                            .text_color(theme.muted_foreground),
                    )
                }),
        )
        .when_some(leg.redirect.clone(), |col, redirect| {
            col.child(
                data_text(format!("→ {redirect}"), cx)
                    .text_size(text::CAPTION)
                    .text_color(theme.muted_foreground)
                    .truncate(),
            )
        })
}

fn service_tile(check: &ServiceCheck, locale: Locale, cx: &App) -> Div {
    let theme = cx.theme();
    let (label, color) = status_meta(check.status, cx);
    let lat_color = if check.http_status.is_some() {
        latency_color(check.elapsed_ms, cx)
    } else {
        theme.muted_foreground
    };
    column()
        .w_full()
        .h_full()
        .min_w_0()
        .gap_1p5()
        .p_3()
        .rounded(px(8.))
        .bg(theme.muted)
        .child(
            row()
                .w_full()
                .justify_between()
                .gap_2()
                .child(
                    row()
                        .gap_1p5()
                        .flex_1()
                        .min_w_0()
                        .child(div().size(px(7.)).rounded_full().bg(color).flex_none())
                        .child(
                            div()
                                .text_size(crate::tokens::text::BODY)
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(check.service),
                        ),
                )
                .child(
                    data_text(
                        check
                            .http_status
                            .map_or_else(|| "—".into(), |_| format!("{} ms", check.elapsed_ms)),
                        cx,
                    )
                    .flex_none()
                    .whitespace_nowrap()
                    .text_size(crate::tokens::text::CAPTION)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(lat_color),
                ),
        )
        .child(
            row()
                .w_full()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(crate::tokens::text::CAPTION)
                        .text_color(color)
                        .child(t(locale, label)),
                )
                .when_some(check.http_status, |r, status| {
                    r.child(
                        data_text(format!("HTTP {status}"), cx)
                            .flex_none()
                            .whitespace_nowrap()
                            .text_size(text::CAPTION)
                            .text_color(theme.muted_foreground),
                    )
                }),
        )
}

fn compact_report_result(report: &EgressReport, locale: Locale, cx: &App) -> Div {
    let theme = cx.theme();
    let mut content = column().gap_2p5();
    match &report.address {
        Ok(address) => {
            let ip = address.ip.to_string();
            let ip_copy = ip.clone();
            let subtitle = match (
                address.location.is_empty(),
                address.asn,
                address.network.is_empty(),
            ) {
                (false, Some(asn), false) => {
                    format!("{} · AS{asn} {}", address.location, address.network)
                }
                (false, _, false) => format!("{} · {}", address.location, address.network),
                (false, _, true) => address.location.clone(),
                (true, Some(asn), false) => format!("AS{asn} {}", address.network),
                (true, _, false) => address.network.clone(),
                (true, _, true) => "—".into(),
            };
            let route_badge = report.proxy_differs_from_direct().map(|differs| {
                let (label, color) = if differs {
                    (Text::RoutedViaProxy, theme.success)
                } else {
                    (Text::MatchesDirectIp, theme.warning)
                };
                div()
                    .px_2()
                    .py(px(1.5))
                    .rounded_full()
                    .bg(color.opacity(if theme.mode.is_dark() { 0.20 } else { 0.13 }))
                    .text_size(text::BADGE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(color)
                    .child(t(locale, label))
            });
            content = content.child(
                column()
                    .p_3()
                    .gap_1()
                    .rounded(px(8.))
                    .bg(theme.muted)
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .gap_2()
                            .child(
                                row()
                                    .gap_1()
                                    .min_w_0()
                                    .child(
                                        data_text(ip, cx)
                                            .text_size(crate::tokens::text::SECTION)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .truncate(),
                                    )
                                    .child(
                                        Button::new("copy-exit-ip")
                                            .xsmall()
                                            .ghost()
                                            .icon(IconName::Copy)
                                            .accessibility_label(t(locale, Text::CopyAddress))
                                            .on_click(move |_, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    ip_copy.clone(),
                                                ))
                                            }),
                                    ),
                            )
                            .children(route_badge),
                    )
                    .child(
                        data_text(subtitle, cx)
                            .text_size(crate::tokens::text::CAPTION)
                            .text_color(theme.muted_foreground)
                            .truncate(),
                    ),
            );
        }
        Err(error) => {
            content = content.child(
                row()
                    .child(muted(t(locale, Text::ExitAddress), cx))
                    .child(error_text(error.to_string(), cx)),
            );
        }
    }

    // Compact summary + chips
    let reachable = report.reachable_count();
    let total = report.checks.len();
    let summary_text = match report.average_latency_ms() {
        Some(ms) => format!(
            "{reachable}/{total} {} · {} {ms} ms",
            t(locale, Text::ReachableSummary),
            t(locale, Text::AverageLatency),
        ),
        None => format!("{reachable}/{total} {}", t(locale, Text::ReachableSummary)),
    };

    let chips = row()
        .w_full()
        .flex_wrap()
        .gap_1p5()
        .children(report.checks.iter().map(|check| {
            let (_, color) = status_meta(check.status, cx);
            row()
                .px_2()
                .py(px(3.))
                .gap_1p5()
                .rounded(px(6.))
                .bg(theme.muted)
                .child(div().size(px(6.)).rounded_full().bg(color).flex_none())
                .child(
                    div()
                        .text_size(crate::tokens::text::CAPTION)
                        .font_weight(FontWeight::MEDIUM)
                        .child(check.service),
                )
                .when_some(check.http_status, |r, _| {
                    r.child(
                        data_text(format!("{}ms", check.elapsed_ms), cx)
                            .flex_none()
                            .whitespace_nowrap()
                            .text_size(text::CAPTION)
                            .text_color(theme.muted_foreground),
                    )
                })
        }));

    content
        .child(
            row()
                .w_full()
                .justify_between()
                .child(
                    data_text(summary_text, cx)
                        .text_size(crate::tokens::text::CAPTION)
                        .text_color(theme.muted_foreground),
                )
                .child(
                    Button::new("egress-open-full-report")
                        .xsmall()
                        .ghost()
                        .text_size(crate::tokens::text::CAPTION)
                        .label(t(locale, Text::FullReport))
                        .child(Icon::new(IconName::ArrowUpRight).xsmall())
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(OpenConnectivityTool), cx)
                        }),
                ),
        )
        .child(chips)
}

fn lan_details(proxy: &LanProxy, locale: Locale, cx: &App) -> Div {
    let data = proxy.qr.clone();
    let side = px(((data.len() + 8) * 3) as f32);
    let code = canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            window.paint_quad(fill(bounds, rgb(0xffffff)));
            for (y, cells) in data.iter().enumerate() {
                for (x, dark) in cells.iter().enumerate() {
                    if *dark {
                        let origin = bounds.origin
                            + point(px(((x + 4) * 3) as f32), px(((y + 4) * 3) as f32));
                        window.paint_quad(fill(
                            Bounds::new(origin, size(px(3.), px(3.))),
                            rgb(0x141820),
                        ));
                    }
                }
            }
        },
    )
    .size(side);
    let url = proxy.url();
    row()
        .items_start()
        .p_2()
        .gap_3()
        .rounded(px(6.))
        .bg(cx.theme().muted)
        .child(div().flex_none().child(code))
        .child(
            column()
                .gap_1()
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t(locale, Text::Lan)),
                )
                .child(data_text(proxy.address.to_string(), cx))
                .child(
                    row()
                        .child(muted(t(locale, Text::LanCredentials), cx))
                        .child(
                            data_text(format!("{} / {}", LanProxy::USERNAME, proxy.password), cx)
                                .truncate(),
                        ),
                )
                .child(muted(t(locale, Text::LanHint), cx).text_size(crate::tokens::text::CAPTION))
                .child(
                    row().child(
                        Button::new("copy-lan-url")
                            .xsmall()
                            .ghost()
                            .icon(IconName::Copy)
                            .label(t(locale, Text::LanCopy))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(url.clone()))
                            }),
                    ),
                ),
        )
}

fn fact(label: &str, value: String, cx: &App) -> Div {
    column()
        .gap_0p5()
        .flex_1()
        .min_w(px(110.))
        .child(muted(label.to_owned(), cx).text_size(text::CAPTION))
        .child(
            data_text(
                if value.is_empty() {
                    "—".into()
                } else {
                    value
                },
                cx,
            )
            .text_size(crate::tokens::text::COMPACT)
            .truncate(),
        )
}
