use super::{
    Locale, Text, bytes, card, column, data_text, error_text, muted, row, segment_group,
    segment_tab, t,
};
use crate::{
    stores::AppStores,
    tokens::{height, radius, text},
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        resizable::{h_resizable, resizable_panel},
        switch::Switch,
    },
    prelude::FluentBuilder as _,
    *,
};
use vela_domain::{
    CaptureAction, CaptureConfig, CapturedExchange, MockRule, RewriteKind, RewriteRule,
    ThrottleConfig, ThrottlePreset,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum CaptureTab {
    #[default]
    Requests,
    MobileCa,
    RewriteMock,
    Throttle,
}

impl CaptureTab {
    const ALL: [(Self, Text); 4] = [
        (Self::Requests, Text::CaptureRequestsTab),
        (Self::MobileCa, Text::MobileCaTab),
        (Self::RewriteMock, Text::RewriteMockTab),
        (Self::Throttle, Text::ThrottleTab),
    ];
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum InspectorTab {
    #[default]
    Headers,
    ResponseBody,
    RequestBody,
    Raw,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ActionFilter {
    #[default]
    All,
    Mitm,
    Mocked,
    Rewritten,
    Tunnel,
}

impl ActionFilter {
    const ALL: [(Self, &'static str); 5] = [
        (Self::All, "All"),
        (Self::Mitm, "MITM"),
        (Self::Mocked, "Mock"),
        (Self::Rewritten, "Rewrite"),
        (Self::Tunnel, "Tunnel"),
    ];

    fn matches(self, action: CaptureAction) -> bool {
        match self {
            Self::All => true,
            Self::Mitm => action == CaptureAction::Mitm,
            Self::Mocked => action == CaptureAction::Mocked,
            Self::Rewritten => action == CaptureAction::Rewritten,
            Self::Tunnel => matches!(action, CaptureAction::Tunnel | CaptureAction::Passthrough),
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum RewriteDraftKind {
    #[default]
    SetResponseHeader,
    SetRequestHeader,
    Redirect,
}

struct CaptureInputs {
    search: Entity<InputState>,
    body_search: Entity<InputState>,
    listen_port: Entity<InputState>,
    mitm_host: Entity<InputState>,
    mock_pattern: Entity<InputState>,
    mock_body: Entity<InputState>,
    rw_pattern: Entity<InputState>,
    rw_name: Entity<InputState>,
    rw_value: Entity<InputState>,
    throttle_ip: Entity<InputState>,
    locale: Locale,
}

pub(super) struct CaptureView {
    stores: AppStores,
    show_capture_toggle: bool,
    tab: CaptureTab,
    inspector_tab: InspectorTab,
    action_filter: ActionFilter,
    selected_id: Option<u64>,
    url_expanded: bool,
    rw_kind: RewriteDraftKind,
    inputs: Option<CaptureInputs>,
    exporting: bool,
    replaying: bool,
    installing_ca: bool,
    status_note: Option<Result<String, String>>,
    _subscriptions: Vec<Subscription>,
}

impl CaptureView {
    pub(super) fn new(
        stores: AppStores,
        show_capture_toggle: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.capture, |_, _, cx| cx.notify()),
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
        ];
        Self {
            stores,
            show_capture_toggle,
            tab: CaptureTab::Requests,
            inspector_tab: InspectorTab::Headers,
            action_filter: ActionFilter::All,
            selected_id: None,
            url_expanded: false,
            rw_kind: RewriteDraftKind::SetResponseHeader,
            inputs: None,
            exporting: false,
            replaying: false,
            installing_ca: false,
            status_note: None,
            _subscriptions: subscriptions,
        }
    }

    fn ensure_inputs(&mut self, locale: Locale, window: &mut Window, cx: &mut Context<Self>) {
        if self.inputs.is_none() {
            let mut make = |cx: &mut Context<Self>| {
                let entity = cx.new(|cx| InputState::new(window, cx));
                self._subscriptions
                    .push(cx.subscribe(&entity, |_, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            cx.notify();
                        }
                    }));
                entity
            };
            let search = make(cx);
            let body_search = make(cx);
            let listen_port = make(cx);
            let mitm_host = make(cx);
            let mock_pattern = make(cx);
            let mock_body = make(cx);
            let rw_pattern = make(cx);
            let rw_name = make(cx);
            let rw_value = make(cx);
            let throttle_ip = make(cx);
            let (initial_port, initial_ip) = {
                let cfg = &self.stores.capture.read(cx).0.config;
                (
                    cfg.listen_port.to_string(),
                    cfg.throttle.target_client_ip.clone(),
                )
            };
            listen_port.update(cx, |state, cx| state.set_value(initial_port, window, cx));
            if !initial_ip.is_empty() {
                throttle_ip.update(cx, |state, cx| state.set_value(initial_ip, window, cx));
            }
            self.inputs = Some(CaptureInputs {
                search,
                body_search,
                listen_port,
                mitm_host,
                mock_pattern,
                mock_body,
                rw_pattern,
                rw_name,
                rw_value,
                throttle_ip,
                locale: Locale::En,
            });
            self.sync_placeholders(locale, window, cx);
        } else if let Some(inputs) = &self.inputs
            && inputs.locale != locale
        {
            self.sync_placeholders(locale, window, cx);
        }
    }

    fn sync_placeholders(&mut self, locale: Locale, window: &mut Window, cx: &mut Context<Self>) {
        let Some(inputs) = &mut self.inputs else {
            return;
        };
        inputs.locale = locale;
        inputs.search.update(cx, |s, cx| {
            s.set_placeholder(t(locale, Text::FilterCapturePlaceholder), window, cx)
        });
        inputs.body_search.update(cx, |s, cx| {
            s.set_placeholder(t(locale, Text::SearchBodyPlaceholder), window, cx)
        });
        inputs.mitm_host.update(cx, |s, cx| {
            s.set_placeholder(t(locale, Text::MitmHostPlaceholder), window, cx)
        });
        inputs.mock_pattern.update(cx, |s, cx| {
            s.set_placeholder(t(locale, Text::UrlPatternPlaceholder), window, cx)
        });
        inputs.mock_body.update(cx, |s, cx| {
            s.set_placeholder(t(locale, Text::MockBodyPlaceholder), window, cx)
        });
        inputs.rw_pattern.update(cx, |s, cx| {
            s.set_placeholder(t(locale, Text::UrlPatternPlaceholder), window, cx)
        });
        inputs.rw_name.update(cx, |s, cx| {
            s.set_placeholder(t(locale, Text::HeaderNamePlaceholder), window, cx)
        });
        inputs.rw_value.update(cx, |s, cx| {
            s.set_placeholder(t(locale, Text::HeaderValuePlaceholder), window, cx)
        });
        inputs.throttle_ip.update(cx, |s, cx| {
            s.set_placeholder(t(locale, Text::TargetDeviceIpPlaceholder), window, cx)
        });
    }

    fn export_har(&mut self, exchanges: Vec<CapturedExchange>, cx: &mut Context<Self>) {
        if self.exporting || exchanges.is_empty() {
            return;
        }
        let target = cx.prompt_for_new_path(std::path::Path::new("."), Some("vela-capture.har"));
        let runtime = self.stores.runtime.clone();
        self.exporting = true;
        self.status_note = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = match target.await {
                Ok(Ok(Some(path))) => Some(
                    runtime
                        .export_har(path, exchanges)
                        .await
                        .map(|()| "HAR exported.".to_owned())
                        .map_err(|e| e.to_string()),
                ),
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(err)) => Some(Err(err.to_string())),
            };
            let _ = view.update(cx, |view, cx| {
                view.exporting = false;
                view.status_note = result;
                cx.notify();
            });
        })
        .detach();
    }

    fn replay_exchange(&mut self, exchange: CapturedExchange, cx: &mut Context<Self>) {
        if self.replaying {
            return;
        }
        let runtime = self.stores.runtime.clone();
        self.replaying = true;
        self.status_note = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = runtime.replay_capture(exchange).await;
            let _ = view.update(cx, |view, cx| {
                view.replaying = false;
                match result {
                    Ok(replayed) => {
                        view.selected_id = Some(replayed.id);
                        view.status_note = Some(Ok(format!(
                            "Replayed -> HTTP {} ({} ms)",
                            replayed.status.unwrap_or(0),
                            replayed.elapsed_ms
                        )));
                    }
                    Err(err) => {
                        view.status_note = Some(Err(err.to_string()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn prefill_mock(
        &mut self,
        exchange: &CapturedExchange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path_only = exchange.path.split('?').next().unwrap_or(&exchange.path);
        let pattern = format!("*{}{}*", exchange.host, path_only);
        let body = if exchange.response_body.trim().is_empty() {
            r#"{"ok":true}"#.to_owned()
        } else {
            exchange.response_body.clone()
        };
        if let Some(inputs) = &self.inputs {
            inputs
                .mock_pattern
                .update(cx, |s, cx| s.set_value(pattern, window, cx));
            inputs
                .mock_body
                .update(cx, |s, cx| s.set_value(body, window, cx));
        }
        self.tab = CaptureTab::RewriteMock;
        cx.notify();
    }

    fn install_mac_ca(&mut self, cx: &mut Context<Self>) {
        if self.installing_ca {
            return;
        }
        let runtime = self.stores.runtime.clone();
        self.installing_ca = true;
        self.status_note = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = runtime.install_mac_ca().await;
            let _ = view.update(cx, |view, cx| {
                view.installing_ca = false;
                view.status_note = Some(result.map_err(|e| e.to_string()));
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_config(&self, config: CaptureConfig, cx: &mut App) {
        self.stores.update_capture_config(config, cx);
    }
}

impl Render for CaptureView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        self.ensure_inputs(locale, window, cx);
        let theme = cx.theme().clone();
        let snap = self.stores.capture.read(cx).0.clone();
        let config = snap.config.clone();

        // Top control bar: Capture ON/OFF, MITM ON/OFF, LAN addr, Subtabs, Export HAR, Clear
        let cfg_enable = config.clone();
        let cfg_mitm = config.clone();
        let stores_enable = self.stores.clone();
        let stores_mitm = self.stores.clone();
        let stores_clear = self.stores.clone();
        let exchanges_for_har = snap.exchanges.clone();
        let addr_display = snap
            .lan_addr
            .clone()
            .unwrap_or_else(|| snap.listen_addr.clone());
        let addr_copy = addr_display.clone();

        let mut subtabs = segment_group(cx);
        for (index, (tab, label)) in CaptureTab::ALL.into_iter().enumerate() {
            let selected = self.tab == tab;
            let text_label = if tab == CaptureTab::Requests && !snap.exchanges.is_empty() {
                format!("{} ({})", t(locale, label), snap.exchanges.len())
            } else {
                t(locale, label).to_owned()
            };
            subtabs = subtabs.child(
                segment_tab(("capture-subtab", index), text_label, selected, cx).on_click(
                    cx.listener(move |view, _, _, cx| {
                        view.tab = tab;
                        cx.notify();
                    }),
                ),
            );
        }

        // Top control strip sits directly on canvas (clean, no duplicate Capture switch in MainWindow)
        let show_capture_toggle = self.show_capture_toggle;
        let top_bar = column()
            .gap_1p5()
            .flex_none()
            .w_full()
            .child(
                row()
                    .w_full()
                    .flex_wrap()
                    .justify_between()
                    .gap_3()
                    .child(subtabs)
                    .child(
                        row()
                            .flex_wrap()
                            .gap_3()
                            .when(show_capture_toggle, |r| {
                                r.child(
                                    row()
                                        .gap_1p5()
                                        .child(
                                            Switch::new("capture-enabled-switch")
                                                .small()
                                                .checked(config.enabled)
                                                .accessibility_label(t(locale, Text::CaptureProxy))
                                                .on_click(move |next, _, cx| {
                                                    let mut next_cfg = cfg_enable.clone();
                                                    next_cfg.enabled = *next;
                                                    stores_enable
                                                        .update_capture_config(next_cfg, cx);
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_size(text::COMPACT)
                                                .font_weight(FontWeight::MEDIUM)
                                                .child("Capture"),
                                        ),
                                )
                            })
                            .child(
                                row()
                                    .gap_1p5()
                                    .child(
                                        Switch::new("capture-mitm-switch")
                                            .small()
                                            .checked(config.mitm_enabled)
                                            .tooltip(t(locale, Text::MitmTooltip))
                                            .accessibility_label(t(locale, Text::MitmHttps))
                                            .on_click(move |next, _, cx| {
                                                let mut next_cfg = cfg_mitm.clone();
                                                next_cfg.mitm_enabled = *next;
                                                stores_mitm.update_capture_config(next_cfg, cx);
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(text::COMPACT)
                                            .text_color(theme.muted_foreground)
                                            .child("MITM"),
                                    ),
                            )
                            .when(
                                show_capture_toggle && snap.running && !addr_display.is_empty(),
                                |r| {
                                    r.child(
                                        row()
                                            .h(height::CONTROL_SM)
                                            .px_2p5()
                                            .rounded(radius::CONTROL)
                                            .bg(theme.group_box)
                                            .border_1()
                                            .border_color(theme.border)
                                            .gap_1p5()
                                            .child(
                                                div().size(px(6.)).rounded_full().bg(theme.success),
                                            )
                                            .child(
                                                data_text(addr_display.clone(), cx)
                                                    .text_size(text::COMPACT),
                                            )
                                            .child(
                                                Button::new("copy-capture-addr")
                                                    .xsmall()
                                                    .ghost()
                                                    .rounded(radius::CONTROL)
                                                    .icon(IconName::Copy)
                                                    .on_click(move |_, _, cx| {
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(
                                                                addr_copy.clone(),
                                                            ),
                                                        )
                                                    }),
                                            ),
                                    )
                                },
                            )
                            .child(
                                row()
                                    .gap_1()
                                    .child(
                                        Button::new("capture-export-har")
                                            .small()
                                            .ghost()
                                            .h(height::CONTROL_SM)
                                            .rounded(radius::CONTROL)
                                            .text_size(text::COMPACT)
                                            .icon(IconName::Upload)
                                            .label(t(locale, Text::ExportHar))
                                            .disabled(self.exporting || snap.exchanges.is_empty())
                                            .on_click(cx.listener(move |view, _, _, cx| {
                                                view.export_har(exchanges_for_har.clone(), cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("capture-clear")
                                            .small()
                                            .ghost()
                                            .h(height::CONTROL_SM)
                                            .rounded(radius::CONTROL)
                                            .text_size(text::COMPACT)
                                            .icon(IconName::Trash)
                                            .label(t(locale, Text::Clear))
                                            .disabled(snap.exchanges.is_empty())
                                            .on_click(move |_, _, _| {
                                                stores_clear.runtime.clear_captures();
                                            }),
                                    ),
                            ),
                    ),
            )
            .when(
                snap.last_error.is_some() || self.status_note.is_some(),
                |c| {
                    c.child(
                        row()
                            .w_full()
                            .gap_2()
                            .when_some(snap.last_error.clone(), |r, err| {
                                r.child(error_text(err, cx))
                            })
                            .when_some(self.status_note.clone(), |r, note| match note {
                                Ok(msg) => r.child(
                                    div()
                                        .text_size(text::COMPACT)
                                        .text_color(theme.success)
                                        .child(msg),
                                ),
                                Err(err) => r.child(error_text(err, cx)),
                            }),
                    )
                },
            );

        let body: AnyElement = match self.tab {
            CaptureTab::Requests => self
                .render_requests(&snap, locale, window, cx)
                .into_any_element(),
            CaptureTab::MobileCa => self.render_mobile_ca(&snap, locale, cx).into_any_element(),
            CaptureTab::RewriteMock => self
                .render_rewrite_mock(&snap, locale, cx)
                .into_any_element(),
            CaptureTab::Throttle => self.render_throttle(&snap, locale, cx).into_any_element(),
        };

        column()
            .size_full()
            .min_h_0()
            .gap_3()
            .child(top_bar)
            .child(div().flex_1().min_h_0().w_full().child(body))
    }
}

impl CaptureView {
    fn render_requests(
        &mut self,
        snap: &vela_domain::CaptureSnapshot,
        locale: Locale,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
        if snap.exchanges.is_empty() {
            return card(cx)
                .size_full()
                .items_center()
                .justify_center()
                .child(muted(t(locale, Text::NoCaptureYet), cx));
        }

        let search_input = self.inputs.as_ref().map(|i| i.search.clone());
        let query = search_input
            .as_ref()
            .map(|input| input.read(cx).value().trim().to_ascii_lowercase())
            .unwrap_or_default();

        let filtered: Vec<&CapturedExchange> = snap
            .exchanges
            .iter()
            .filter(|ex| self.action_filter.matches(ex.action))
            .filter(|ex| {
                if query.is_empty() {
                    return true;
                }
                ex.url.to_ascii_lowercase().contains(&query)
                    || ex.host.to_ascii_lowercase().contains(&query)
                    || ex.method.to_ascii_lowercase().contains(&query)
                    || ex.client_ip.to_ascii_lowercase().contains(&query)
                    || ex.status.is_some_and(|s| s.to_string().contains(&query))
            })
            .collect();

        let selected = self
            .selected_id
            .and_then(|id| filtered.iter().copied().find(|e| e.id == id))
            .or_else(|| filtered.first().copied());
        let selected_id = selected.map(|e| e.id);

        // Left pane: Search + Calm borderless filter tabs + Spacious 4-column table
        let mut filter_pills = row().flex_wrap().gap_1();
        for (idx, (filter, label)) in ActionFilter::ALL.into_iter().enumerate() {
            let active = self.action_filter == filter;
            let count = snap
                .exchanges
                .iter()
                .filter(|ex| filter.matches(ex.action))
                .count();
            let text_label = if filter == ActionFilter::All {
                format!("{label} ({count})")
            } else if count > 0 {
                format!("{label} {count}")
            } else {
                label.to_owned()
            };
            filter_pills = filter_pills.child(
                div()
                    .id(("capture-filter-pill", idx))
                    .h(px(26.))
                    .px_2()
                    .flex()
                    .items_center()
                    .rounded(radius::CONTROL)
                    .bg(if active {
                        theme.accent
                    } else {
                        theme.transparent
                    })
                    .text_size(text::CAPTION)
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if active {
                        theme.accent_foreground
                    } else {
                        theme.muted_foreground
                    })
                    .cursor_pointer()
                    .hover(|s| {
                        s.bg(if active {
                            theme.accent
                        } else {
                            theme.list_hover
                        })
                    })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.action_filter = filter;
                        cx.notify();
                    }))
                    .child(text_label),
            );
        }

        let left_toolbar = column()
            .flex_none()
            .w_full()
            .px_3p5()
            .py_2p5()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .when_some(search_input, |col, input| {
                col.child(Input::new(&input).small().cleanable(true))
            })
            .child(filter_pills);

        let table_header = row()
            .flex_none()
            .w_full()
            .h(height::TABLE_HEADER)
            .pl(px(15.))
            .pr_3p5()
            .gap_2p5()
            .items_center()
            .bg(theme.muted.opacity(0.45))
            .border_b_1()
            .border_color(theme.border)
            .text_size(text::CAPTION)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.muted_foreground)
            .child(
                div()
                    .w(px(40.))
                    .flex_none()
                    .whitespace_nowrap()
                    .child(t(locale, Text::StatusLabel)),
            )
            .child(
                div()
                    .w(px(62.))
                    .flex_none()
                    .whitespace_nowrap()
                    .child(t(locale, Text::MethodColumn)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(t(locale, Text::HostPathColumn)),
            )
            .child(
                div()
                    .w(px(62.))
                    .flex_none()
                    .text_right()
                    .whitespace_nowrap()
                    .child(t(locale, Text::TimeColumn)),
            );

        let mut rows_col = column()
            .id("capture-exchange-list")
            .gap_0()
            .flex_1()
            .w_full()
            .min_h_0()
            .overflow_y_scroll();

        if filtered.is_empty() {
            rows_col = rows_col.child(
                div()
                    .w_full()
                    .p_6()
                    .flex()
                    .justify_center()
                    .child(muted(t(locale, Text::Empty), cx)),
            );
        } else {
            for (idx, ex) in filtered.iter().enumerate() {
                let is_selected = Some(ex.id) == selected_id;
                let ex_id = ex.id;
                let (_, action_dot_color) = action_colors(ex.action, cx);
                let status_color = status_code_color(ex.status, cx);
                let method_color = method_badge_color(&ex.method, cx);
                let row_bg = if is_selected {
                    theme.accent
                } else if idx % 2 == 1 {
                    theme.muted.opacity(0.2)
                } else {
                    theme.transparent
                };

                rows_col = rows_col.child(
                    row()
                        .id(("capture-row", ex.id))
                        .w_full()
                        .h(height::TABLE_ROW)
                        .min_w_0()
                        .items_stretch()
                        .overflow_hidden()
                        .border_b_1()
                        .border_color(theme.border.opacity(0.45))
                        .bg(row_bg)
                        .cursor_pointer()
                        .hover(|s| {
                            s.bg(if is_selected {
                                theme.accent
                            } else {
                                theme.list_hover
                            })
                        })
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.selected_id = Some(ex_id);
                            cx.notify();
                        }))
                        .child(div().w(px(3.)).flex_none().bg(if is_selected {
                            theme.primary
                        } else {
                            theme.transparent
                        }))
                        .child(
                            row()
                                .flex_1()
                                .min_w_0()
                                .pl_3()
                                .pr_3p5()
                                .gap_2p5()
                                .items_center()
                                .overflow_hidden()
                                .child(
                                    data_text(
                                        ex.status
                                            .map(|c| c.to_string())
                                            .unwrap_or_else(|| "—".into()),
                                        cx,
                                    )
                                    .w(px(40.))
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .text_size(text::COMPACT)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(status_color),
                                )
                                .child(
                                    data_text(ex.method.clone(), cx)
                                        .w(px(62.))
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .text_size(text::CAPTION)
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(method_color),
                                )
                                .child(
                                    row()
                                        .flex_1()
                                        .min_w_0()
                                        .gap_1p5()
                                        .overflow_hidden()
                                        .items_center()
                                        .child(
                                            div()
                                                .size(px(6.))
                                                .flex_none()
                                                .rounded_full()
                                                .bg(action_dot_color),
                                        )
                                        .child(
                                            data_text(format!("{}{}", ex.host, ex.path), cx)
                                                .flex_1()
                                                .min_w_0()
                                                .whitespace_nowrap()
                                                .truncate()
                                                .text_size(text::COMPACT)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme.foreground),
                                        ),
                                )
                                .child(
                                    data_text(format!("{} ms", ex.elapsed_ms), cx)
                                        .w(px(62.))
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .text_right()
                                        .text_size(text::COMPACT)
                                        .text_color(theme.muted_foreground),
                                ),
                        ),
                );
            }
        }

        let left_pane = column()
            .gap_0()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(left_toolbar)
            .child(table_header)
            .child(rows_col);

        // Right pane: Pinned Inspector Header + Subtabs + Scrollable Tabular Body
        let right_pane = if let Some(ex) = selected {
            self.render_inspector(ex, snap, locale, cx)
        } else {
            column()
                .gap_0()
                .size_full()
                .min_w_0()
                .items_center()
                .justify_center()
                .child(muted(t(locale, Text::Empty), cx))
        };

        let max_left = (window.viewport_size().width * 0.58).clamp(px(400.), px(640.));
        card(cx)
            .p_0()
            .gap_0()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .child(
                h_resizable("capture-requests-split")
                    .child(
                        resizable_panel()
                            .size(px(460.))
                            .size_range(px(340.)..max_left)
                            .child(left_pane),
                    )
                    .child(
                        resizable_panel()
                            .size_range(px(360.)..Pixels::MAX)
                            .child(right_pane),
                    ),
            )
    }

    fn render_inspector(
        &self,
        ex: &CapturedExchange,
        snap: &vela_domain::CaptureSnapshot,
        locale: Locale,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
        let curl_cmd = ex.to_curl();
        let url_copy = ex.url.clone();
        let host_to_mitm = ex.host.clone();
        let show_add_mitm = ex.action == CaptureAction::Tunnel && !ex.host.is_empty();
        let cfg_for_mitm = snap.config.clone();
        let stores_mitm = self.stores.clone();

        let (badge_bg, badge_fg) = action_colors(ex.action, cx);
        let status_color = status_code_color(ex.status, cx);
        let method_color = method_badge_color(&ex.method, cx);
        let dark = theme.mode.is_dark();
        let badge_alpha = if dark { 0.22 } else { 0.14 };

        let url_expanded = self.url_expanded;
        let can_replay = !ex.method.eq_ignore_ascii_case("CONNECT");
        let ex_for_replay = ex.clone();
        let ex_for_mock = ex.clone();

        // Airy pinned inspector header (2 calm lines, clickable URL to expand full text)
        let inspector_header = column()
            .flex_none()
            .w_full()
            .min_w_0()
            .px_5()
            .pt_3p5()
            .pb_2p5()
            .gap_2()
            .child(
                row()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_none()
                            .px_2()
                            .py(px(2.))
                            .rounded(radius::BADGE)
                            .bg(method_color.opacity(badge_alpha))
                            .text_size(text::CAPTION)
                            .font_weight(FontWeight::BOLD)
                            .text_color(method_color)
                            .child(ex.method.clone()),
                    )
                    .when_some(ex.status, |r, code| {
                        r.child(
                            div()
                                .flex_none()
                                .px_2()
                                .py(px(2.))
                                .rounded(radius::BADGE)
                                .bg(status_color.opacity(badge_alpha))
                                .text_size(text::CAPTION)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(status_color)
                                .child(code.to_string()),
                        )
                    })
                    .child(
                        div()
                            .flex_none()
                            .px_1p5()
                            .py(px(2.))
                            .rounded(radius::BADGE)
                            .bg(badge_bg)
                            .text_size(text::BADGE)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(badge_fg)
                            .child(ex.action.label()),
                    )
                    .child(
                        div()
                            .id("capture-url-expand")
                            .flex_1()
                            .min_w_0()
                            .cursor_pointer()
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.url_expanded = !view.url_expanded;
                                cx.notify();
                            }))
                            .child(
                                data_text(ex.url.clone(), cx)
                                    .text_size(text::BODY)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .when(!url_expanded, |d| d.truncate()),
                            ),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .justify_between()
                    .gap_2()
                    .child(
                        row()
                            .flex_wrap()
                            .gap_2p5()
                            .text_size(text::CAPTION)
                            .text_color(theme.muted_foreground)
                            .child(data_text(ex.client_ip.clone(), cx))
                            .child(data_text(ex.local_time.clone(), cx))
                            .child(data_text(format!("{} ms", ex.elapsed_ms), cx))
                            .child(data_text(
                                format!(
                                    "↑ {}  ↓ {}",
                                    bytes(ex.request_bytes as u64),
                                    bytes(ex.response_bytes as u64)
                                ),
                                cx,
                            ))
                            .when_some(ex.note.clone(), |r, note| {
                                r.child(
                                    data_text(format!("· {note}"), cx)
                                        .text_color(badge_fg)
                                        .truncate(),
                                )
                            }),
                    )
                    .child(
                        row()
                            .flex_none()
                            .gap_1()
                            .when(show_add_mitm, |r| {
                                r.child(
                                    Button::new("capture-add-mitm")
                                        .small()
                                        .primary()
                                        .h(height::CONTROL_SM)
                                        .rounded(radius::CONTROL)
                                        .icon(IconName::Shield)
                                        .label(t(locale, Text::AddToMitm))
                                        .on_click(move |_, _, cx| {
                                            let mut next_cfg = cfg_for_mitm.clone();
                                            if !next_cfg
                                                .mitm_hosts
                                                .iter()
                                                .any(|h| h.eq_ignore_ascii_case(&host_to_mitm))
                                            {
                                                next_cfg.mitm_hosts.push(host_to_mitm.clone());
                                                next_cfg.mitm_enabled = true;
                                                stores_mitm.update_capture_config(next_cfg, cx);
                                            }
                                        }),
                                )
                            })
                            .when(can_replay, |r| {
                                r.child(
                                    Button::new("capture-replay-btn")
                                        .small()
                                        .ghost()
                                        .h(height::CONTROL_SM)
                                        .rounded(radius::CONTROL)
                                        .icon(IconName::RefreshCw)
                                        .label(t(locale, Text::ReplayAction))
                                        .disabled(self.replaying)
                                        .on_click(cx.listener(move |view, _, _, cx| {
                                            view.replay_exchange(ex_for_replay.clone(), cx);
                                        })),
                                )
                                .child(
                                    Button::new("capture-create-mock-btn")
                                        .small()
                                        .ghost()
                                        .h(height::CONTROL_SM)
                                        .rounded(radius::CONTROL)
                                        .icon(IconName::Plus)
                                        .label(t(locale, Text::CreateMockAction))
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            view.prefill_mock(&ex_for_mock, window, cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("capture-copy-url")
                                    .small()
                                    .ghost()
                                    .h(height::CONTROL_SM)
                                    .rounded(radius::CONTROL)
                                    .icon(IconName::Copy)
                                    .label(t(locale, Text::CopyUrl))
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            url_copy.clone(),
                                        ))
                                    }),
                            )
                            .child(
                                Button::new("capture-copy-curl")
                                    .small()
                                    .outline()
                                    .h(height::CONTROL_SM)
                                    .rounded(radius::CONTROL)
                                    .icon(IconName::Copy)
                                    .label(t(locale, Text::CopyAsCurl))
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            curl_cmd.clone(),
                                        ))
                                    }),
                            ),
                    ),
            );

        // Clean Apple underline inspector tabs (no extra gray pill box inside inspector)
        let headers_count = ex.request_headers.len() + ex.response_headers.len();
        let mut tab_bar = row()
            .flex_none()
            .w_full()
            .px_5()
            .gap_5()
            .border_b_1()
            .border_color(theme.border);
        for (idx, (itab, label)) in [
            (
                InspectorTab::Headers,
                format!("{} ({headers_count})", t(locale, Text::HeadersTab)),
            ),
            (
                InspectorTab::ResponseBody,
                t(locale, Text::ResponseBody).to_owned(),
            ),
            (
                InspectorTab::RequestBody,
                t(locale, Text::RequestBody).to_owned(),
            ),
            (InspectorTab::Raw, t(locale, Text::RawTab).to_owned()),
        ]
        .into_iter()
        .enumerate()
        {
            let sel = self.inspector_tab == itab;
            tab_bar = tab_bar.child(
                div()
                    .id(("capture-itab", idx))
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .border_b_2()
                    .border_color(if sel {
                        theme.primary
                    } else {
                        theme.transparent
                    })
                    .text_size(text::COMPACT)
                    .font_weight(if sel {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if sel {
                        theme.foreground
                    } else {
                        theme.muted_foreground
                    })
                    .cursor_pointer()
                    .hover(|s| s.text_color(theme.foreground))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.inspector_tab = itab;
                        cx.notify();
                    }))
                    .child(label),
            );
        }

        // Scrollable inspector content
        let tab_body: AnyElement = match self.inspector_tab {
            InspectorTab::Headers => {
                let query_params = parse_query_params(&ex.url);
                let req_pairs: Vec<(String, String)> = ex
                    .request_headers
                    .iter()
                    .map(|h| (h.name.clone(), h.value.clone()))
                    .collect();
                let resp_pairs: Vec<(String, String)> = ex
                    .response_headers
                    .iter()
                    .map(|h| (h.name.clone(), h.value.clone()))
                    .collect();

                column()
                    .w_full()
                    .min_w_0()
                    .gap_5()
                    .when(!query_params.is_empty(), |col| {
                        col.child(render_kv_table(
                            "kv-query",
                            t(locale, Text::QueryParamsSection),
                            &query_params,
                            locale,
                            cx,
                        ))
                    })
                    .child(render_kv_table(
                        "kv-req-headers",
                        t(locale, Text::RequestHeadersSection),
                        &req_pairs,
                        locale,
                        cx,
                    ))
                    .child(render_kv_table(
                        "kv-resp-headers",
                        t(locale, Text::ResponseHeadersSection),
                        &resp_pairs,
                        locale,
                        cx,
                    ))
                    .into_any_element()
            }
            InspectorTab::ResponseBody => {
                let body = ex.formatted_response_body();
                let content_type = header_value(&ex.response_headers, "content-type")
                    .unwrap_or("text/plain")
                    .to_owned();
                let body_search = self.inputs.as_ref().map(|i| i.body_search.clone());
                render_code_viewer(
                    "resp-body",
                    &content_type,
                    ex.response_bytes,
                    &body,
                    body_search.as_ref(),
                    locale,
                    cx,
                )
                .into_any_element()
            }
            InspectorTab::RequestBody => {
                let body = ex.formatted_request_body();
                let content_type = header_value(&ex.request_headers, "content-type")
                    .unwrap_or("text/plain")
                    .to_owned();
                let body_search = self.inputs.as_ref().map(|i| i.body_search.clone());
                render_code_viewer(
                    "req-body",
                    &content_type,
                    ex.request_bytes,
                    &body,
                    body_search.as_ref(),
                    locale,
                    cx,
                )
                .into_any_element()
            }
            InspectorTab::Raw => {
                let raw_text = build_raw_http(ex);
                let total_len = raw_text.len();
                let body_search = self.inputs.as_ref().map(|i| i.body_search.clone());
                render_code_viewer(
                    "raw-http",
                    "message/http",
                    total_len,
                    &raw_text,
                    body_search.as_ref(),
                    locale,
                    cx,
                )
                .into_any_element()
            }
        };

        column()
            .gap_0()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(inspector_header)
            .child(tab_bar)
            .child(
                column()
                    .id("capture-inspector-body")
                    .gap_0()
                    .flex_1()
                    .w_full()
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_5()
                    .py_4()
                    .child(tab_body),
            )
    }

    fn render_mobile_ca(
        &mut self,
        snap: &vela_domain::CaptureSnapshot,
        locale: Locale,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme().clone();
        let Some(inputs) = &self.inputs else {
            return column().id("capture-mobile-empty");
        };
        let listen_port_input = inputs.listen_port.clone();
        let port_raw = listen_port_input.read(cx).value().trim().to_owned();
        let parsed_port = port_raw.parse::<u16>().ok().filter(|p| *p >= 1024);
        let port_dirty = parsed_port.is_some_and(|p| p != snap.config.listen_port);
        let cfg_port = snap.config.clone();

        let host_input = inputs.mitm_host.clone();
        let host_val = host_input.read(cx).value().trim().to_owned();
        let cfg_add = snap.config.clone();
        let cfg_wildcard = snap.config.clone();
        let has_wildcard = snap.config.mitm_hosts.iter().any(|h| h.trim() == "*");

        let lan_host = snap
            .lan_addr
            .as_deref()
            .and_then(|addr| addr.rsplit_once(':').map(|(h, _)| h.to_owned()))
            .unwrap_or_else(|| "127.0.0.1".into());
        let lan_host_copy = lan_host.clone();

        let qr_widget = if !snap.ca_qr.is_empty() {
            let data = snap.ca_qr.clone();
            let side = px(((data.len() + 8) * 3) as f32);
            Some(
                canvas(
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
                .size(side),
            )
        } else {
            None
        };

        let ca_url = snap
            .ca_url
            .clone()
            .unwrap_or_else(|| "Enable Capture Proxy to generate CA URL".into());
        let ca_url_copy = ca_url.clone();

        let mobile_card = card(cx)
            .p_4()
            .gap_3()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(text::SECTION)
                    .child(t(locale, Text::MobileSetup)),
            )
            .child(
                row()
                    .items_start()
                    .gap_4()
                    .when_some(qr_widget, |r, qr| {
                        r.child(
                            div()
                                .flex_none()
                                .p_1()
                                .rounded(radius::CONTROL)
                                .bg(rgb(0xffffff))
                                .child(qr),
                        )
                    })
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .gap_2p5()
                            .child(
                                row()
                                    .flex_wrap()
                                    .gap_3()
                                    .child(
                                        column()
                                            .gap_1()
                                            .child(muted(t(locale, Text::ServerHost), cx))
                                            .child(
                                                row()
                                                    .px_2p5()
                                                    .py_1()
                                                    .rounded(px(6.))
                                                    .bg(theme.muted)
                                                    .gap_1p5()
                                                    .child(
                                                        data_text(lan_host, cx)
                                                            .text_size(px(14.))
                                                            .font_weight(FontWeight::SEMIBOLD),
                                                    )
                                                    .child(
                                                        Button::new("copy-lan-host")
                                                            .xsmall()
                                                            .ghost()
                                                            .icon(IconName::Copy)
                                                            .on_click(move |_, _, cx| {
                                                                cx.write_to_clipboard(
                                                                    ClipboardItem::new_string(
                                                                        lan_host_copy.clone(),
                                                                    ),
                                                                )
                                                            }),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        column()
                                            .gap_1()
                                            .child(muted(t(locale, Text::ServerPort), cx))
                                            .child(
                                                row()
                                                    .gap_1p5()
                                                    .child(div().w(px(96.)).child(
                                                        Input::new(&listen_port_input).small(),
                                                    ))
                                                    .child(
                                                        Button::new("save-capture-port")
                                                            .small()
                                                            .primary()
                                                            .label(t(locale, Text::Save))
                                                            .disabled(!port_dirty)
                                                            .on_click(cx.listener(
                                                                move |view, _, _, cx| {
                                                                    if let Some(port) = parsed_port
                                                                    {
                                                                        let mut next =
                                                                            cfg_port.clone();
                                                                        next.listen_port = port;
                                                                        view.apply_config(next, cx);
                                                                    }
                                                                },
                                                            )),
                                                    ),
                                            ),
                                    ),
                            )
                            .child(muted(t(locale, Text::MobileSetupSteps), cx))
                            .child(
                                row()
                                    .gap_2()
                                    .child(
                                        data_text(ca_url, cx)
                                            .text_size(px(13.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .truncate(),
                                    )
                                    .child(
                                        Button::new("copy-ca-url")
                                            .xsmall()
                                            .ghost()
                                            .icon(IconName::Copy)
                                            .on_click(move |_, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    ca_url_copy.clone(),
                                                ))
                                            }),
                                    ),
                            )
                            .child(
                                row()
                                    .flex_wrap()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        row()
                                            .gap_2()
                                            .child(muted(t(locale, Text::CaFingerprint), cx))
                                            .child(
                                                data_text(snap.ca_fingerprint.clone(), cx)
                                                    .text_size(text::CAPTION)
                                                    .text_color(theme.muted_foreground),
                                            ),
                                    )
                                    .when(cfg!(target_os = "macos"), |r| {
                                        r.child(
                                            Button::new("install-mac-root-ca")
                                                .small()
                                                .outline()
                                                .rounded(radius::CONTROL)
                                                .icon(IconName::Shield)
                                                .label(t(locale, Text::InstallMacCa))
                                                .disabled(self.installing_ca)
                                                .on_click(cx.listener(|view, _, _, cx| {
                                                    view.install_mac_ca(cx);
                                                })),
                                        )
                                    }),
                            ),
                    ),
            )
            .when(cfg!(target_os = "macos"), |c| {
                let cfg_takeover = snap.config.clone();
                let stores_takeover = self.stores.clone();
                c.child(div().h(px(1.)).bg(theme.border)).child(
                    row()
                        .w_full()
                        .justify_between()
                        .gap_3()
                        .child(
                            column()
                                .flex_1()
                                .min_w_0()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_size(text::BODY)
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(t(locale, Text::TakeoverMacProxy)),
                                )
                                .child(muted(t(locale, Text::TakeoverMacProxyHint), cx)),
                        )
                        .child(
                            Switch::new("capture-takeover-sysproxy")
                                .checked(snap.config.takeover_system_proxy)
                                .accessibility_label(t(locale, Text::TakeoverMacProxy))
                                .on_click(move |next, _, cx| {
                                    let mut next_cfg = cfg_takeover.clone();
                                    next_cfg.takeover_system_proxy = *next;
                                    stores_takeover.update_capture_config(next_cfg, cx);
                                }),
                        ),
                )
            });

        let mut host_chips = row().w_full().flex_wrap().gap_2();
        for (idx, host) in snap.config.mitm_hosts.iter().enumerate() {
            let cfg_rm = snap.config.clone();
            let stores_rm = self.stores.clone();
            host_chips = host_chips.child(
                row()
                    .px_2p5()
                    .py_1()
                    .gap_1p5()
                    .rounded(px(6.))
                    .bg(theme.muted)
                    .child(data_text(host.clone(), cx).text_size(px(13.)))
                    .child(
                        Button::new(("rm-mitm-host", idx))
                            .xsmall()
                            .ghost()
                            .icon(IconName::CircleX)
                            .on_click(move |_, _, cx| {
                                let mut next_cfg = cfg_rm.clone();
                                if idx < next_cfg.mitm_hosts.len() {
                                    next_cfg.mitm_hosts.remove(idx);
                                    stores_rm.update_capture_config(next_cfg, cx);
                                }
                            }),
                    ),
            );
        }

        let allowlist_card = card(cx)
            .p_4()
            .gap_3()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(15.))
                    .child(t(locale, Text::MitmAllowlist)),
            )
            .child(muted(t(locale, Text::MitmAllowlistHint), cx))
            .child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&host_input).small()),
                    )
                    .child(
                        Button::new("add-mitm-host")
                            .small()
                            .primary()
                            .icon(IconName::Plus)
                            .label(t(locale, Text::AddAction))
                            .disabled(host_val.is_empty())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let mut next = cfg_add.clone();
                                if !host_val.is_empty()
                                    && !next
                                        .mitm_hosts
                                        .iter()
                                        .any(|h| h.eq_ignore_ascii_case(&host_val))
                                {
                                    next.mitm_hosts.push(host_val.clone());
                                    view.apply_config(next, cx);
                                    if let Some(inputs) = &view.inputs {
                                        inputs
                                            .mitm_host
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                    }
                                }
                            })),
                    )
                    .child(
                        Button::new("add-mitm-wildcard")
                            .small()
                            .ghost()
                            .icon(IconName::Shield)
                            .label(t(locale, Text::DecryptAllHosts))
                            .disabled(has_wildcard)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                let mut next = cfg_wildcard.clone();
                                if !next.mitm_hosts.iter().any(|h| h.trim() == "*") {
                                    next.mitm_hosts.push("*".into());
                                    next.mitm_enabled = true;
                                    view.apply_config(next, cx);
                                }
                            })),
                    ),
            )
            .child(host_chips);

        column()
            .id("capture-mobile-scroll")
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .gap_3()
            .pr_1()
            .child(mobile_card)
            .child(allowlist_card)
    }

    fn render_rewrite_mock(
        &mut self,
        snap: &vela_domain::CaptureSnapshot,
        locale: Locale,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme().clone();
        let Some(inputs) = &self.inputs else {
            return column().id("capture-rw-empty");
        };
        let mock_pattern = inputs.mock_pattern.clone();
        let mock_body = inputs.mock_body.clone();
        let rw_pattern = inputs.rw_pattern.clone();
        let rw_name = inputs.rw_name.clone();
        let rw_value = inputs.rw_value.clone();

        let mp_val = mock_pattern.read(cx).value().trim().to_owned();
        let mb_val = mock_body.read(cx).value().to_owned();
        let rp_val = rw_pattern.read(cx).value().trim().to_owned();
        let rn_val = rw_name.read(cx).value().trim().to_owned();
        let rv_val = rw_value.read(cx).value().to_owned();

        let cfg_add_mock = snap.config.clone();
        let mut mock_list = column().gap_2();
        for (idx, rule) in snap.config.mock_rules.iter().enumerate() {
            let cfg_toggle = snap.config.clone();
            let cfg_del = snap.config.clone();
            let stores_t = self.stores.clone();
            let stores_d = self.stores.clone();
            mock_list = mock_list.child(
                row()
                    .w_full()
                    .p_2p5()
                    .gap_2()
                    .rounded(px(8.))
                    .bg(theme.muted)
                    .child(
                        Switch::new(("mock-toggle", idx))
                            .checked(rule.enabled)
                            .on_click(move |next, _, cx| {
                                let mut next_cfg = cfg_toggle.clone();
                                if let Some(r) = next_cfg.mock_rules.get_mut(idx) {
                                    r.enabled = *next;
                                    stores_t.update_capture_config(next_cfg, cx);
                                }
                            }),
                    )
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                data_text(
                                    format!("{} · HTTP {}", rule.url_pattern, rule.status_code),
                                    cx,
                                )
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .truncate(),
                            )
                            .child(
                                data_text(rule.body.clone(), cx)
                                    .text_size(px(12.))
                                    .text_color(theme.muted_foreground)
                                    .truncate(),
                            ),
                    )
                    .child(
                        Button::new(("mock-del", idx))
                            .xsmall()
                            .ghost()
                            .icon(IconName::Trash)
                            .on_click(move |_, _, cx| {
                                let mut next_cfg = cfg_del.clone();
                                if idx < next_cfg.mock_rules.len() {
                                    next_cfg.mock_rules.remove(idx);
                                    stores_d.update_capture_config(next_cfg, cx);
                                }
                            }),
                    ),
            );
        }

        let mock_card = card(cx)
            .p_4()
            .gap_3()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(15.))
                    .child(t(locale, Text::MapLocalRules)),
            )
            .child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&mock_pattern).small()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&mock_body).small()),
                    )
                    .child(
                        Button::new("add-mock-rule")
                            .small()
                            .primary()
                            .icon(IconName::Plus)
                            .label(t(locale, Text::AddMockRule))
                            .disabled(mp_val.is_empty())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let mut next = cfg_add_mock.clone();
                                next.mock_rules.push(MockRule {
                                    id: format!("mock-{}", next.mock_rules.len() + 1),
                                    enabled: true,
                                    url_pattern: mp_val.clone(),
                                    status_code: 200,
                                    content_type: "application/json".into(),
                                    body: if mb_val.trim().is_empty() {
                                        r#"{"ok":true}"#.into()
                                    } else {
                                        mb_val.to_string()
                                    },
                                });
                                view.apply_config(next, cx);
                                if let Some(inputs) = &view.inputs {
                                    inputs
                                        .mock_pattern
                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                    inputs
                                        .mock_body
                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                }
                            })),
                    ),
            )
            .child(mock_list);

        // Rewrite rules
        let mut kind_tabs = segment_group(cx);
        for (idx, (kind, label)) in [
            (RewriteDraftKind::SetResponseHeader, Text::SetRespHeader),
            (RewriteDraftKind::SetRequestHeader, Text::SetReqHeader),
            (RewriteDraftKind::Redirect, Text::RedirectAction),
        ]
        .into_iter()
        .enumerate()
        {
            let sel = self.rw_kind == kind;
            kind_tabs = kind_tabs.child(
                segment_tab(("rw-kind", idx), t(locale, label), sel, cx).on_click(cx.listener(
                    move |view, _, _, cx| {
                        view.rw_kind = kind;
                        cx.notify();
                    },
                )),
            );
        }

        let cfg_add_rw = snap.config.clone();
        let rw_kind = self.rw_kind;
        let can_add_rw = !rp_val.is_empty()
            && match rw_kind {
                RewriteDraftKind::Redirect => !rv_val.trim().is_empty(),
                _ => !rn_val.is_empty(),
            };

        let mut rw_list = column().gap_2();
        for (idx, rule) in snap.config.rewrite_rules.iter().enumerate() {
            let cfg_toggle = snap.config.clone();
            let cfg_del = snap.config.clone();
            let stores_t = self.stores.clone();
            let stores_d = self.stores.clone();
            let desc = match &rule.kind {
                RewriteKind::Redirect { target } => format!("Redirect → {target}"),
                RewriteKind::SetRequestHeader { name, value } => {
                    format!("Req Header {name}: {value}")
                }
                RewriteKind::SetResponseHeader { name, value } => {
                    format!("Resp Header {name}: {value}")
                }
            };
            rw_list = rw_list.child(
                row()
                    .w_full()
                    .p_2p5()
                    .gap_2()
                    .rounded(px(8.))
                    .bg(theme.muted)
                    .child(
                        Switch::new(("rw-toggle", idx))
                            .checked(rule.enabled)
                            .on_click(move |next, _, cx| {
                                let mut next_cfg = cfg_toggle.clone();
                                if let Some(r) = next_cfg.rewrite_rules.get_mut(idx) {
                                    r.enabled = *next;
                                    stores_t.update_capture_config(next_cfg, cx);
                                }
                            }),
                    )
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                data_text(rule.url_pattern.clone(), cx)
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate(),
                            )
                            .child(
                                data_text(desc, cx)
                                    .text_size(px(12.))
                                    .text_color(theme.muted_foreground)
                                    .truncate(),
                            ),
                    )
                    .child(
                        Button::new(("rw-del", idx))
                            .xsmall()
                            .ghost()
                            .icon(IconName::Trash)
                            .on_click(move |_, _, cx| {
                                let mut next_cfg = cfg_del.clone();
                                if idx < next_cfg.rewrite_rules.len() {
                                    next_cfg.rewrite_rules.remove(idx);
                                    stores_d.update_capture_config(next_cfg, cx);
                                }
                            }),
                    ),
            );
        }

        let rw_card = card(cx)
            .p_4()
            .gap_3()
            .child(
                row()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(15.))
                            .child(t(locale, Text::RewriteRules)),
                    )
                    .child(kind_tabs),
            )
            .child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&rw_pattern).small()),
                    )
                    .when(rw_kind != RewriteDraftKind::Redirect, |r| {
                        r.child(div().w(px(160.)).child(Input::new(&rw_name).small()))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&rw_value).small()),
                    )
                    .child(
                        Button::new("add-rw-rule")
                            .small()
                            .primary()
                            .icon(IconName::Plus)
                            .label(t(locale, Text::AddRewriteRule))
                            .disabled(!can_add_rw)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let mut next = cfg_add_rw.clone();
                                let kind = match rw_kind {
                                    RewriteDraftKind::Redirect => RewriteKind::Redirect {
                                        target: rv_val.trim().to_owned(),
                                    },
                                    RewriteDraftKind::SetRequestHeader => {
                                        RewriteKind::SetRequestHeader {
                                            name: rn_val.clone(),
                                            value: rv_val.to_string(),
                                        }
                                    }
                                    RewriteDraftKind::SetResponseHeader => {
                                        RewriteKind::SetResponseHeader {
                                            name: rn_val.clone(),
                                            value: rv_val.to_string(),
                                        }
                                    }
                                };
                                next.rewrite_rules.push(RewriteRule {
                                    id: format!("rw-{}", next.rewrite_rules.len() + 1),
                                    enabled: true,
                                    url_pattern: rp_val.clone(),
                                    kind,
                                });
                                view.apply_config(next, cx);
                                if let Some(inputs) = &view.inputs {
                                    inputs
                                        .rw_pattern
                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                    inputs
                                        .rw_name
                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                    inputs
                                        .rw_value
                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                }
                            })),
                    ),
            )
            .child(rw_list);

        column()
            .id("capture-rw-scroll")
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .gap_3()
            .pr_1()
            .child(mock_card)
            .child(rw_card)
    }

    fn render_throttle(
        &mut self,
        snap: &vela_domain::CaptureSnapshot,
        locale: Locale,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme().clone();
        let Some(inputs) = &self.inputs else {
            return column().id("capture-throttle-empty");
        };
        let ip_input = inputs.throttle_ip.clone();
        let ip_val = ip_input.read(cx).value().trim().to_owned();
        let current = &snap.config.throttle;

        let mut presets = row().w_full().flex_wrap().gap_2();
        for (idx, (preset, label, desc)) in [
            (
                ThrottlePreset::Off,
                Text::ThrottleOff,
                "No delay · Unlimited",
            ),
            (
                ThrottlePreset::Fast4G,
                Text::Throttle4G,
                "40 ms · 10 Mbps · 0% loss",
            ),
            (
                ThrottlePreset::Slow3G,
                Text::Throttle3G,
                "250 ms · 750 Kbps · 0% loss",
            ),
            (
                ThrottlePreset::LossyMobile,
                Text::ThrottleLossy,
                "380 ms · 1.5 Mbps · 8% drop",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let selected = current.preset == preset;
            let cfg_next = snap.config.clone();
            let ip_for_preset = ip_val.clone();
            let stores = self.stores.clone();
            presets = presets.child(
                column()
                    .id(("throttle-preset", idx))
                    .flex_1()
                    .min_w(px(160.))
                    .p_3()
                    .gap_1()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if selected {
                        theme.primary
                    } else {
                        theme.border
                    })
                    .bg(if selected { theme.accent } else { theme.muted })
                    .cursor_pointer()
                    .on_click(move |_, _, cx| {
                        let mut next_cfg = cfg_next.clone();
                        let (latency_ms, bandwidth_kbps, packet_loss_pct) = preset.defaults();
                        next_cfg.throttle = ThrottleConfig {
                            preset,
                            latency_ms,
                            bandwidth_kbps,
                            packet_loss_pct,
                            target_client_ip: ip_for_preset.clone(),
                        };
                        stores.update_capture_config(next_cfg, cx);
                    })
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t(locale, label)),
                    )
                    .child(
                        data_text(desc, cx)
                            .text_size(px(12.))
                            .text_color(theme.muted_foreground),
                    ),
            );
        }

        let cfg_ip = snap.config.clone();
        let stores_ip = self.stores.clone();
        column()
            .id("capture-throttle-scroll")
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .gap_3()
            .pr_1()
            .child(
                card(cx)
                    .p_4()
                    .gap_3()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(15.))
                            .child(t(locale, Text::ThrottleProfile)),
                    )
                    .child(muted(t(locale, Text::ThrottleHint), cx))
                    .child(presets)
                    .child(
                        row()
                            .gap_2()
                            .pt_1()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&ip_input).small()),
                            )
                            .child(
                                Button::new("apply-throttle-ip")
                                    .small()
                                    .label(t(locale, Text::Save))
                                    .on_click(move |_, _, cx| {
                                        let mut next_cfg = cfg_ip.clone();
                                        next_cfg.throttle.target_client_ip = ip_val.clone();
                                        stores_ip.update_capture_config(next_cfg, cx);
                                    }),
                            ),
                    ),
            )
    }
}

fn render_kv_table(
    id_prefix: &'static str,
    title: &str,
    entries: &[(String, String)],
    locale: Locale,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let copy_all_text: String = entries
        .iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join("\n");

    let mut table = column()
        .gap_0()
        .w_full()
        .min_w_0()
        .rounded(radius::PANEL)
        .border_1()
        .border_color(theme.border)
        .overflow_hidden();

    table = table.child(
        row()
            .w_full()
            .h(height::TABLE_HEADER)
            .min_w_0()
            .items_center()
            .bg(theme.muted.opacity(0.65))
            .border_b_1()
            .border_color(theme.border)
            .text_size(text::CAPTION)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.muted_foreground)
            .child(
                div()
                    .w(px(176.))
                    .h_full()
                    .flex_none()
                    .flex()
                    .items_center()
                    .px_3()
                    .border_r_1()
                    .border_color(theme.border)
                    .whitespace_nowrap()
                    .child(t(locale, Text::HeaderKeyColumn)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .px_3()
                    .whitespace_nowrap()
                    .child(t(locale, Text::HeaderValueColumn)),
            ),
    );

    if entries.is_empty() {
        table = table.child(
            div()
                .w_full()
                .h(px(30.))
                .flex()
                .items_center()
                .px_2p5()
                .child(muted(t(locale, Text::Empty), cx)),
        );
    } else {
        let last_idx = entries.len().saturating_sub(1);
        for (idx, (k, v)) in entries.iter().enumerate() {
            let val_copy = v.clone();
            let row_bg = if idx % 2 == 1 {
                theme.muted.opacity(0.24)
            } else {
                theme.transparent
            };
            table = table.child(
                row()
                    .id((id_prefix, idx))
                    .w_full()
                    .h(height::KV_ROW)
                    .min_w_0()
                    .items_stretch()
                    .overflow_hidden()
                    .bg(row_bg)
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.list_hover))
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(val_copy.clone()))
                    })
                    .when(idx < last_idx, |r| {
                        r.border_b_1().border_color(theme.border.opacity(0.5))
                    })
                    .child(
                        div()
                            .w(px(176.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .px_3()
                            .overflow_hidden()
                            .border_r_1()
                            .border_color(theme.border.opacity(0.45))
                            .child(
                                data_text(k.clone(), cx)
                                    .w_full()
                                    .whitespace_nowrap()
                                    .truncate()
                                    .text_size(text::COMPACT)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.foreground),
                            ),
                    )
                    .child(
                        row()
                            .flex_1()
                            .min_w_0()
                            .px_3()
                            .items_center()
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .whitespace_nowrap()
                                    .truncate()
                                    .text_size(text::COMPACT)
                                    .font_family(theme.mono_font_family.clone())
                                    .text_color(theme.foreground.opacity(0.85))
                                    .child(v.clone()),
                            ),
                    ),
            );
        }
    }

    column()
        .w_full()
        .min_w_0()
        .gap_1()
        .child(
            row()
                .w_full()
                .h(px(22.))
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    row()
                        .gap_1p5()
                        .items_center()
                        .child(
                            div()
                                .text_size(text::COMPACT)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.foreground)
                                .child(title.to_owned()),
                        )
                        .child(
                            div()
                                .px_1p5()
                                .rounded(radius::BADGE)
                                .bg(theme.muted)
                                .text_size(text::BADGE)
                                .text_color(theme.muted_foreground)
                                .child(entries.len().to_string()),
                        ),
                )
                .when(!entries.is_empty(), |r| {
                    r.child(
                        Button::new((id_prefix, 9999usize))
                            .small()
                            .ghost()
                            .h(height::CONTROL_SM)
                            .rounded(radius::CONTROL)
                            .icon(IconName::Copy)
                            .label(t(locale, Text::CopyAll))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    copy_all_text.clone(),
                                ))
                            }),
                    )
                }),
        )
        .child(table)
}

fn render_code_viewer(
    id: &'static str,
    content_type: &str,
    byte_len: usize,
    body: &str,
    search_input: Option<&Entity<InputState>>,
    locale: Locale,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let copy_text = body.to_owned();
    let line_count = if body.is_empty() {
        0
    } else {
        body.lines().count()
    };
    let needle = search_input
        .map(|input| input.read(cx).value().trim().to_ascii_lowercase())
        .unwrap_or_default();
    let match_count = if needle.is_empty() {
        0
    } else {
        body.lines()
            .filter(|line| line.to_ascii_lowercase().contains(&needle))
            .count()
    };

    let header = row()
        .w_full()
        .flex_wrap()
        .justify_between()
        .gap_2()
        .child(
            row()
                .gap_2()
                .child(
                    div()
                        .px_2()
                        .py(px(2.))
                        .rounded(radius::BADGE)
                        .bg(theme.muted)
                        .text_size(text::CAPTION)
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.foreground)
                        .child(content_type.to_owned()),
                )
                .child(
                    data_text(
                        if !needle.is_empty() {
                            format!(
                                "{} · {} lines · {} matches",
                                bytes(byte_len as u64),
                                line_count,
                                match_count
                            )
                        } else {
                            format!("{} · {} lines", bytes(byte_len as u64), line_count)
                        },
                        cx,
                    )
                    .text_size(text::COMPACT)
                    .text_color(theme.muted_foreground),
                ),
        )
        .child(row().gap_1p5().when(!body.is_empty(), |r| {
            r.when_some(search_input, |r, input| {
                r.child(
                    div()
                        .w(px(190.))
                        .child(Input::new(input).small().cleanable(true)),
                )
            })
            .child(
                Button::new((id, 0usize))
                    .small()
                    .ghost()
                    .h(height::CONTROL_SM)
                    .rounded(radius::CONTROL)
                    .icon(IconName::Copy)
                    .label(t(locale, Text::CopyBody))
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()))
                    }),
            )
        }));

    let mut box_el = column()
        .gap_0()
        .w_full()
        .min_w_0()
        .rounded(radius::PANEL)
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted.opacity(0.35))
        .overflow_hidden();

    if body.is_empty() {
        box_el = box_el.child(div().p_4().child(muted(t(locale, Text::Empty), cx)));
    } else {
        for (idx, line) in body.lines().take(500).enumerate() {
            let matched = !needle.is_empty() && line.to_ascii_lowercase().contains(&needle);
            box_el = box_el.child(
                row()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .when(matched, |r| r.bg(theme.accent))
                    .hover(|s| {
                        s.bg(if matched {
                            theme.accent
                        } else {
                            theme.list_hover
                        })
                    })
                    .child(
                        div()
                            .w(px(38.))
                            .flex_none()
                            .px_2()
                            .py(px(2.))
                            .border_r_1()
                            .border_color(theme.border.opacity(0.5))
                            .text_right()
                            .text_size(text::CAPTION)
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground.opacity(0.7))
                            .child((idx + 1).to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_3()
                            .py(px(3.))
                            .text_size(text::COMPACT)
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.foreground)
                            .child(if line.is_empty() {
                                " ".to_owned()
                            } else {
                                line.to_owned()
                            }),
                    ),
            );
        }
    }

    column()
        .w_full()
        .min_w_0()
        .gap_2()
        .child(header)
        .child(box_el)
}

fn parse_query_params(url: &str) -> Vec<(String, String)> {
    let Some((_, query)) = url.split_once('?') else {
        return Vec::new();
    };
    let query = query.split('#').next().unwrap_or(query);
    query
        .split('&')
        .filter(|part| !part.is_empty())
        .map(|part| match part.split_once('=') {
            Some((k, v)) => (k.to_owned(), v.to_owned()),
            None => (part.to_owned(), String::new()),
        })
        .collect()
}

fn header_value<'a>(headers: &'a [vela_domain::CaptureHeader], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case(name))
        .map(|h| h.value.as_str())
}

fn build_raw_http(ex: &CapturedExchange) -> String {
    let mut out = format!("{} {} HTTP/1.1\n", ex.method, ex.path);
    for h in &ex.request_headers {
        out.push_str(&format!("{}: {}\n", h.name, h.value));
    }
    if !ex.request_body.is_empty() {
        out.push('\n');
        out.push_str(&ex.formatted_request_body());
        out.push('\n');
    }
    out.push_str("\n────────────────────────────────────\n\n");
    if let Some(status) = ex.status {
        out.push_str(&format!("HTTP/1.1 {status}\n"));
    }
    for h in &ex.response_headers {
        out.push_str(&format!("{}: {}\n", h.name, h.value));
    }
    if !ex.response_body.is_empty() {
        out.push('\n');
        out.push_str(&ex.formatted_response_body());
    }
    out
}

fn status_code_color(status: Option<u16>, cx: &App) -> Hsla {
    let theme = cx.theme();
    match status {
        Some(200..=299) => theme.success,
        Some(300..=399) => theme.chart_1,
        Some(400..=499) => theme.warning,
        Some(500..=599) => theme.danger,
        _ => theme.muted_foreground,
    }
}

fn method_badge_color(method: &str, cx: &App) -> Hsla {
    let theme = cx.theme();
    match method {
        "GET" => theme.chart_1,
        "POST" => theme.success,
        "PUT" | "PATCH" => theme.warning,
        "DELETE" => theme.danger,
        _ => theme.muted_foreground,
    }
}

fn action_colors(action: CaptureAction, cx: &App) -> (Hsla, Hsla) {
    let theme = cx.theme();
    let dark = theme.mode.is_dark();
    let alpha = if dark { 0.22 } else { 0.14 };
    match action {
        CaptureAction::Mitm => (theme.chart_1.opacity(alpha), theme.chart_1),
        CaptureAction::Mocked => (theme.chart_3.opacity(alpha), theme.chart_3),
        CaptureAction::Rewritten => (theme.chart_4.opacity(alpha), theme.chart_4),
        CaptureAction::Throttled => (theme.warning.opacity(alpha), theme.warning),
        CaptureAction::Dropped => (theme.danger.opacity(alpha), theme.danger),
        CaptureAction::Passthrough | CaptureAction::Tunnel => (theme.muted, theme.muted_foreground),
    }
}
