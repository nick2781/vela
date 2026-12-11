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
        input::{Editor, EditorState, Input, InputEvent, InputState},
        resizable::{h_resizable, resizable_panel},
        switch::Switch,
    },
    prelude::FluentBuilder as _,
    *,
};
use std::{
    collections::{BTreeSet, HashSet},
    sync::Arc,
};
use vela_domain::{
    BreakpointDecision, BreakpointPhase, BreakpointRule, CaptureAction, CaptureConfig,
    CaptureRuleBundle, CapturedExchange, ComposeRequest, DiffEntry, DiffKind, JsonValueKind,
    MockRule, PendingBreakpoint, RewriteKind, RewriteRule, SimulatorDevice, StreamKind,
    ThrottleConfig, ThrottlePreset, build_incident_bundle, decode_base64, diff_exchanges,
    flatten_json_tree, format_headers_text, parse_form_fields, parse_headers_text,
    parse_request_cookies, parse_response_cookies, redact_body, redact_header_value, redact_url,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum CaptureTab {
    #[default]
    Requests,
    Breakpoints,
    MobileCa,
    RewriteMock,
    Throttle,
}

impl CaptureTab {
    const ALL: [(Self, Text); 5] = [
        (Self::Requests, Text::CaptureRequestsTab),
        (Self::Breakpoints, Text::BreakpointsTab),
        (Self::MobileCa, Text::MobileCaTab),
        (Self::RewriteMock, Text::RewriteMockTab),
        (Self::Throttle, Text::ThrottleTab),
    ];
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum InspectorTab {
    #[default]
    Headers,
    Frames,
    ResponseBody,
    RequestBody,
    Raw,
    Compose,
    Diff,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ActionFilter {
    #[default]
    All,
    Stream,
    Mitm,
    Mocked,
    Rewritten,
    Tunnel,
}

impl ActionFilter {
    const ALL: [(Self, &'static str); 6] = [
        (Self::All, "All"),
        (Self::Stream, "SSE / WS"),
        (Self::Mitm, "MITM"),
        (Self::Mocked, "Mock"),
        (Self::Rewritten, "Rewrite"),
        (Self::Tunnel, "Tunnel"),
    ];

    fn matches(self, ex: &CapturedExchange) -> bool {
        match self {
            Self::All => true,
            Self::Stream => ex.is_stream(),
            Self::Mitm => ex.action == CaptureAction::Mitm,
            Self::Mocked => ex.action == CaptureAction::Mocked,
            Self::Rewritten => ex.action == CaptureAction::Rewritten,
            Self::Tunnel => matches!(
                ex.action,
                CaptureAction::Tunnel | CaptureAction::Passthrough
            ),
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
    compose_method: Entity<InputState>,
    compose_url: Entity<InputState>,
    compose_headers: Entity<EditorState>,
    compose_body: Entity<EditorState>,
    bp_pattern: Entity<InputState>,
    bp_method: Entity<InputState>,
    bp_edit_status: Entity<InputState>,
    bp_edit_url: Entity<InputState>,
    bp_edit_headers: Entity<EditorState>,
    bp_edit_body: Entity<EditorState>,
    rule_group: Entity<InputState>,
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
    diff_target_id: Option<u64>,
    url_expanded: bool,
    privacy_mode: bool,
    json_tree_mode: bool,
    collapsed_json: HashSet<String>,
    bp_break_request: bool,
    bp_break_response: bool,
    loaded_bp_id: Option<u64>,
    rw_kind: RewriteDraftKind,
    inputs: Option<CaptureInputs>,
    exporting: bool,
    replaying: bool,
    composing: bool,
    installing_ca: bool,
    installing_sim_ca: bool,
    loading_simulators: bool,
    simulators_loaded: bool,
    simulators: Vec<SimulatorDevice>,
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
            diff_target_id: None,
            url_expanded: false,
            privacy_mode: false,
            json_tree_mode: true,
            collapsed_json: HashSet::new(),
            bp_break_request: true,
            bp_break_response: false,
            loaded_bp_id: None,
            rw_kind: RewriteDraftKind::SetResponseHeader,
            inputs: None,
            exporting: false,
            replaying: false,
            composing: false,
            installing_ca: false,
            installing_sim_ca: false,
            loading_simulators: false,
            simulators_loaded: false,
            simulators: Vec::new(),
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
            let compose_method = make(cx);
            let compose_url = make(cx);
            let bp_pattern = make(cx);
            let bp_method = make(cx);
            let bp_edit_status = make(cx);
            let bp_edit_url = make(cx);
            let rule_group = make(cx);
            let listen_port = make(cx);
            let mitm_host = make(cx);
            let mock_pattern = make(cx);
            let mock_body = make(cx);
            let rw_pattern = make(cx);
            let rw_name = make(cx);
            let rw_value = make(cx);
            let throttle_ip = make(cx);
            let compose_headers = cx.new(|cx| EditorState::new(window, cx));
            self._subscriptions.push(cx.subscribe(
                &compose_headers,
                |_, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                },
            ));
            let compose_body = cx.new(|cx| EditorState::new(window, cx));
            self._subscriptions.push(cx.subscribe(
                &compose_body,
                |_, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                },
            ));
            let bp_edit_headers = cx.new(|cx| EditorState::new(window, cx));
            let bp_edit_body = cx.new(|cx| EditorState::new(window, cx));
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
                compose_method,
                compose_url,
                compose_headers,
                compose_body,
                bp_pattern,
                bp_method,
                bp_edit_status,
                bp_edit_url,
                bp_edit_headers,
                bp_edit_body,
                rule_group,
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
        inputs
            .compose_method
            .update(cx, |s, cx| s.set_placeholder("GET / POST", window, cx));
        inputs.compose_url.update(cx, |s, cx| {
            s.set_placeholder("https://api.example.com/v1/...", window, cx)
        });
        inputs.compose_headers.update(cx, |s, cx| {
            s.set_placeholder("Content-Type: application/json", window, cx)
        });
        inputs.compose_body.update(cx, |s, cx| {
            s.set_placeholder(r#"{"key":"value"}"#, window, cx)
        });
        inputs
            .bp_pattern
            .update(cx, |s, cx| s.set_placeholder("*/v1/checkout*", window, cx));
        inputs.bp_method.update(cx, |s, cx| {
            s.set_placeholder("Method (optional)", window, cx)
        });
        inputs.rule_group.update(cx, |s, cx| {
            s.set_placeholder(t(locale, Text::RuleGroupPlaceholder), window, cx)
        });
    }

    fn import_har(&mut self, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select a HAR 1.2 file to import".into()),
        });
        let runtime = self.stores.runtime.clone();
        self.status_note = None;
        cx.spawn(async move |view, cx| {
            let result = match prompt.await {
                Ok(Ok(Some(paths))) => match paths.into_iter().next() {
                    Some(path) => Some(
                        runtime
                            .import_har_file(path)
                            .await
                            .map(|n| format!("Imported {n} HAR entries."))
                            .map_err(|e| e.to_string()),
                    ),
                    None => None,
                },
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(err)) => Some(Err(err.to_string())),
            };
            let _ = view.update(cx, |view, cx| {
                if result.is_some() {
                    view.status_note = result;
                    view.tab = CaptureTab::Requests;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn export_rules_json(&mut self, cfg: CaptureConfig, cx: &mut Context<Self>) {
        let target = cx.prompt_for_new_path(std::path::Path::new("."), Some("vela-rules.json"));
        let runtime = self.stores.runtime.clone();
        let bundle = CaptureRuleBundle {
            version: 1,
            mock_rules: cfg.mock_rules,
            rewrite_rules: cfg.rewrite_rules,
            breakpoints: cfg.breakpoints,
        };
        cx.spawn(async move |view, cx| {
            let result = match target.await {
                Ok(Ok(Some(path))) => Some(
                    runtime
                        .export_rule_bundle(path, bundle)
                        .await
                        .map(|()| "Capture rules exported as JSON.".to_owned())
                        .map_err(|e| e.to_string()),
                ),
                _ => None,
            };
            let _ = view.update(cx, |view, cx| {
                if result.is_some() {
                    view.status_note = result;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn import_rules_json(&mut self, mut cfg: CaptureConfig, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select a Vela rules JSON file".into()),
        });
        let runtime = self.stores.runtime.clone();
        let stores = self.stores.clone();
        cx.spawn(async move |view, cx| {
            let result = match prompt.await {
                Ok(Ok(Some(paths))) => match paths.into_iter().next() {
                    Some(path) => Some(runtime.import_rule_bundle(path).await),
                    None => None,
                },
                _ => None,
            };
            if let Some(res) = result {
                let _ = view.update(cx, |view, cx| {
                    match res {
                        Ok(bundle) => {
                            let added = bundle.mock_rules.len()
                                + bundle.rewrite_rules.len()
                                + bundle.breakpoints.len();
                            cfg.mock_rules.extend(bundle.mock_rules);
                            cfg.rewrite_rules.extend(bundle.rewrite_rules);
                            cfg.breakpoints.extend(bundle.breakpoints);
                            stores.update_capture_config(cfg, cx);
                            view.status_note = Some(Ok(format!("Imported {added} capture rules.")));
                        }
                        Err(err) => {
                            view.status_note = Some(Err(err.to_string()));
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn resolve_breakpoint(
        &mut self,
        id: u64,
        decision: BreakpointDecision,
        cx: &mut Context<Self>,
    ) {
        let runtime = self.stores.runtime.clone();
        self.loaded_bp_id = None;
        cx.spawn(async move |view, cx| {
            let res = runtime.resolve_breakpoint(id, decision).await;
            let _ = view.update(cx, |view, cx| {
                if let Err(err) = res {
                    view.status_note = Some(Err(err.to_string()));
                }
                cx.notify();
            });
        })
        .detach();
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

    fn refresh_simulators(&mut self, cx: &mut Context<Self>) {
        if self.loading_simulators {
            return;
        }
        let runtime = self.stores.runtime.clone();
        self.loading_simulators = true;
        self.simulators_loaded = true;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let devices = runtime.list_booted_simulators().await;
            let _ = view.update(cx, |view, cx| {
                view.loading_simulators = false;
                view.simulators = devices;
                cx.notify();
            });
        })
        .detach();
    }

    fn install_simulator_ca(&mut self, udid: Option<String>, cx: &mut Context<Self>) {
        if self.installing_sim_ca {
            return;
        }
        let runtime = self.stores.runtime.clone();
        self.installing_sim_ca = true;
        self.status_note = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = runtime.install_simulator_ca(udid).await;
            let _ = view.update(cx, |view, cx| {
                view.installing_sim_ca = false;
                view.status_note = Some(result.map_err(|e| e.to_string()));
                cx.notify();
            });
        })
        .detach();
    }

    fn open_compose(
        &mut self,
        exchange: &CapturedExchange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft = ComposeRequest::from_exchange(exchange);
        if let Some(inputs) = &self.inputs {
            inputs
                .compose_method
                .update(cx, |s, cx| s.set_value(draft.method, window, cx));
            inputs
                .compose_url
                .update(cx, |s, cx| s.set_value(draft.url, window, cx));
            inputs.compose_headers.update(cx, |s, cx| {
                s.set_value(format_headers_text(&draft.headers), window, cx)
            });
            inputs
                .compose_body
                .update(cx, |s, cx| s.set_value(draft.body, window, cx));
        }
        self.inspector_tab = InspectorTab::Compose;
        cx.notify();
    }

    fn send_composed_request(&mut self, cx: &mut Context<Self>) {
        if self.composing {
            return;
        }
        let Some(inputs) = &self.inputs else {
            return;
        };
        let method = inputs.compose_method.read(cx).value().trim().to_owned();
        let url = inputs.compose_url.read(cx).value().trim().to_owned();
        let headers = parse_headers_text(&inputs.compose_headers.read(cx).value());
        let body = inputs.compose_body.read(cx).value().to_string();
        let runtime = self.stores.runtime.clone();
        self.composing = true;
        self.status_note = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = runtime
                .compose_capture(ComposeRequest {
                    method,
                    url,
                    headers,
                    body,
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.composing = false;
                match result {
                    Ok(composed) => {
                        view.selected_id = Some(composed.id);
                        view.inspector_tab = InspectorTab::ResponseBody;
                        view.status_note = Some(Ok(format!(
                            "Sent -> HTTP {} ({} ms)",
                            composed.status.unwrap_or(0),
                            composed.elapsed_ms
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
            } else if tab == CaptureTab::Breakpoints && !snap.pending_breakpoints.is_empty() {
                format!(
                    "⏸ {} ({})",
                    t(locale, label),
                    snap.pending_breakpoints.len()
                )
            } else {
                t(locale, label).to_owned()
            };
            subtabs = subtabs.child(
                segment_tab(("capture-subtab", index), text_label, selected, cx).on_click(
                    cx.listener(move |view, _, _, cx| {
                        view.tab = tab;
                        if tab == CaptureTab::MobileCa
                            && cfg!(target_os = "macos")
                            && !view.simulators_loaded
                        {
                            view.refresh_simulators(cx);
                        }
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
                                        Button::new("capture-privacy-toggle")
                                            .small()
                                            .when(self.privacy_mode, |b| b.primary())
                                            .when(!self.privacy_mode, |b| b.ghost())
                                            .h(height::CONTROL_SM)
                                            .rounded(radius::CONTROL)
                                            .text_size(text::COMPACT)
                                            .icon(IconName::Shield)
                                            .label(t(locale, Text::PrivacyMode))
                                            .on_click(cx.listener(|view, _, _, cx| {
                                                view.privacy_mode = !view.privacy_mode;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("capture-import-har")
                                            .small()
                                            .ghost()
                                            .h(height::CONTROL_SM)
                                            .rounded(radius::CONTROL)
                                            .text_size(text::COMPACT)
                                            .icon(IconName::Download)
                                            .label(t(locale, Text::ImportHarAction))
                                            .on_click(cx.listener(|view, _, _, cx| {
                                                view.import_har(cx);
                                            })),
                                    )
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
            CaptureTab::Breakpoints => self
                .render_breakpoints(&snap, locale, window, cx)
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
            let cfg_quick = snap.config.clone();
            let stores_quick = self.stores.clone();
            return card(cx)
                .size_full()
                .items_center()
                .justify_center()
                .gap_3()
                .child(muted(t(locale, Text::NoCaptureYet), cx))
                .child(
                    row()
                        .gap_2()
                        .child(
                            Button::new("capture-empty-start")
                                .small()
                                .primary()
                                .rounded(radius::CONTROL)
                                .icon(IconName::Play)
                                .label(t(locale, Text::StartCaptureNow))
                                .on_click(move |_, _, cx| {
                                    let mut next = cfg_quick.clone();
                                    next.enabled = true;
                                    next.mitm_enabled = true;
                                    next.takeover_system_proxy = true;
                                    stores_quick.update_capture_config(next, cx);
                                }),
                        )
                        .child(
                            Button::new("capture-empty-import-har")
                                .small()
                                .outline()
                                .rounded(radius::CONTROL)
                                .icon(IconName::Download)
                                .label(t(locale, Text::ImportHarAction))
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.import_har(cx);
                                })),
                        ),
                );
        }

        let search_input = self.inputs.as_ref().map(|i| i.search.clone());
        let query = search_input
            .as_ref()
            .map(|input| input.read(cx).value().trim().to_ascii_lowercase())
            .unwrap_or_default();

        let filtered: Vec<&CapturedExchange> = snap
            .exchanges
            .iter()
            .filter(|ex| self.action_filter.matches(ex))
            .filter(|ex| {
                if query.is_empty() {
                    return true;
                }
                ex.url.to_ascii_lowercase().contains(&query)
                    || ex.host.to_ascii_lowercase().contains(&query)
                    || ex.method.to_ascii_lowercase().contains(&query)
                    || ex.client_ip.to_ascii_lowercase().contains(&query)
                    || ex.source_label().to_ascii_lowercase().contains(&query)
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
                .filter(|ex| filter.matches(ex))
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
                                        .when(ex.stream_kind != StreamKind::None, |r| {
                                            r.child(
                                                div()
                                                    .flex_none()
                                                    .px_1()
                                                    .py(px(1.))
                                                    .rounded(radius::BADGE)
                                                    .bg(theme.primary.opacity(0.16))
                                                    .text_size(text::BADGE)
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme.primary)
                                                    .child(ex.stream_kind.label()),
                                            )
                                        })
                                        .when_some(ex.graphql_operation(), |r, op| {
                                            r.child(
                                                div()
                                                    .flex_none()
                                                    .px_1()
                                                    .py(px(1.))
                                                    .rounded(radius::BADGE)
                                                    .bg(theme.warning.opacity(0.16))
                                                    .text_size(text::BADGE)
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme.warning)
                                                    .child(format!("GQL {op}")),
                                            )
                                        })
                                        .child(
                                            data_text(
                                                if self.privacy_mode {
                                                    redact_url(&format!("{}{}", ex.host, ex.path))
                                                } else {
                                                    format!("{}{}", ex.host, ex.path)
                                                },
                                                cx,
                                            )
                                            .flex_1()
                                            .min_w_0()
                                            .whitespace_nowrap()
                                            .truncate()
                                            .text_size(text::COMPACT)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.foreground),
                                        )
                                        .when_some(ex.client_process.clone(), |r, proc_name| {
                                            r.child(
                                                div()
                                                    .flex_none()
                                                    .max_w(px(96.))
                                                    .px_1p5()
                                                    .py(px(1.))
                                                    .rounded(radius::BADGE)
                                                    .bg(theme.muted)
                                                    .text_size(text::BADGE)
                                                    .text_color(theme.muted_foreground)
                                                    .whitespace_nowrap()
                                                    .truncate()
                                                    .child(proc_name),
                                            )
                                        }),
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
        let ex_for_compose = ex.clone();
        let ex_for_mock = ex.clone();
        let ex_for_bundle = ex.clone();
        let display_url = if self.privacy_mode {
            redact_url(&ex.url)
        } else {
            ex.url.clone()
        };
        let proxy_mode_label =
            format!("{:?}", self.stores.settings.read(cx).snapshot.mode).to_ascii_lowercase();
        let has_diff_peer = snap.exchanges.len() >= 2;
        let default_diff_peer = snap
            .exchanges
            .iter()
            .find(|other| other.id != ex.id)
            .map(|other| other.id);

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
                    .when(ex.stream_kind != StreamKind::None, |r| {
                        r.child(
                            div()
                                .flex_none()
                                .px_1p5()
                                .py(px(2.))
                                .rounded(radius::BADGE)
                                .bg(theme.primary.opacity(badge_alpha))
                                .text_size(text::BADGE)
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme.primary)
                                .child(ex.stream_kind.label()),
                        )
                    })
                    .when_some(ex.graphql_operation(), |r, op| {
                        r.child(
                            div()
                                .flex_none()
                                .px_1p5()
                                .py(px(2.))
                                .rounded(radius::BADGE)
                                .bg(theme.warning.opacity(badge_alpha))
                                .text_size(text::BADGE)
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme.warning)
                                .child(format!("GQL {op}")),
                        )
                    })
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
                                data_text(display_url, cx)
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
                            .child(
                                data_text(ex.source_label(), cx)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.foreground.opacity(0.8)),
                            )
                            .when(ex.client_process.is_some(), |r| {
                                r.child(data_text(
                                    if self.privacy_mode {
                                        "•••.•••.•••.•••".into()
                                    } else {
                                        ex.client_ip.clone()
                                    },
                                    cx,
                                ))
                            })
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
                            .flex_wrap()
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
                                    Button::new("capture-compose-btn")
                                        .small()
                                        .ghost()
                                        .h(height::CONTROL_SM)
                                        .rounded(radius::CONTROL)
                                        .icon(IconName::Pencil)
                                        .label(t(locale, Text::ComposeAction))
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            view.open_compose(&ex_for_compose, window, cx);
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
                            .when(has_diff_peer, |r| {
                                r.child(
                                    Button::new("capture-diff-btn")
                                        .small()
                                        .ghost()
                                        .h(height::CONTROL_SM)
                                        .rounded(radius::CONTROL)
                                        .icon(IconName::ArrowLeftRight)
                                        .label(t(locale, Text::CompareAction))
                                        .on_click(cx.listener(move |view, _, _, cx| {
                                            if view.diff_target_id.is_none()
                                                || view.diff_target_id == view.selected_id
                                            {
                                                view.diff_target_id = default_diff_peer;
                                            }
                                            view.inspector_tab = InspectorTab::Diff;
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(
                                Button::new("capture-copy-bundle")
                                    .small()
                                    .ghost()
                                    .h(height::CONTROL_SM)
                                    .rounded(radius::CONTROL)
                                    .icon(IconName::Shield)
                                    .label(t(locale, Text::CopyBundleAction))
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        let (md, _) = build_incident_bundle(
                                            &ex_for_bundle,
                                            None,
                                            &[],
                                            &proxy_mode_label,
                                        );
                                        cx.write_to_clipboard(ClipboardItem::new_string(md));
                                        view.status_note = Some(Ok(
                                            "Copied redacted diagnostic bundle to clipboard."
                                                .into(),
                                        ));
                                        cx.notify();
                                    })),
                            )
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

        // Clean Apple underline inspector tabs
        let headers_count = ex.request_headers.len() + ex.response_headers.len();
        let mut inspector_tabs: Vec<(InspectorTab, String)> = vec![(
            InspectorTab::Headers,
            format!("{} ({headers_count})", t(locale, Text::HeadersTab)),
        )];
        if ex.is_stream() {
            inspector_tabs.push((
                InspectorTab::Frames,
                format!("{} ({})", t(locale, Text::FramesTab), ex.frames.len()),
            ));
        }
        inspector_tabs.push((
            InspectorTab::ResponseBody,
            t(locale, Text::ResponseBody).to_owned(),
        ));
        inspector_tabs.push((
            InspectorTab::RequestBody,
            t(locale, Text::RequestBody).to_owned(),
        ));
        inspector_tabs.push((InspectorTab::Raw, t(locale, Text::RawTab).to_owned()));
        if self.inspector_tab == InspectorTab::Compose {
            inspector_tabs.push((
                InspectorTab::Compose,
                t(locale, Text::ComposeAction).to_owned(),
            ));
        }
        if self.inspector_tab == InspectorTab::Diff {
            inspector_tabs.push((
                InspectorTab::Diff,
                t(locale, Text::CompareAction).to_owned(),
            ));
        }
        let active_itab = if self.inspector_tab == InspectorTab::Frames && !ex.is_stream() {
            InspectorTab::Headers
        } else {
            self.inspector_tab
        };

        let mut tab_bar = row()
            .flex_none()
            .w_full()
            .px_5()
            .gap_5()
            .border_b_1()
            .border_color(theme.border);
        for (idx, (itab, label)) in inspector_tabs.into_iter().enumerate() {
            let sel = active_itab == itab;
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
        let tab_body: AnyElement = match active_itab {
            InspectorTab::Headers => {
                let query_params = parse_query_params(&ex.url);
                let req_cookies = parse_request_cookies(&ex.request_headers);
                let resp_cookies = parse_response_cookies(&ex.response_headers);
                let privacy = self.privacy_mode;
                let req_pairs: Vec<(String, String)> = ex
                    .request_headers
                    .iter()
                    .map(|h| {
                        let val = if privacy {
                            redact_header_value(&h.name, &h.value)
                        } else {
                            h.value.clone()
                        };
                        (h.name.clone(), val)
                    })
                    .collect();
                let resp_pairs: Vec<(String, String)> = ex
                    .response_headers
                    .iter()
                    .map(|h| {
                        let val = if privacy {
                            redact_header_value(&h.name, &h.value)
                        } else {
                            h.value.clone()
                        };
                        (h.name.clone(), val)
                    })
                    .collect();
                let req_cookies_disp: Vec<(String, String)> = req_cookies
                    .into_iter()
                    .map(|(k, v)| {
                        if privacy {
                            (k, format!("[REDACTED:{}]", v.len()))
                        } else {
                            (k, v)
                        }
                    })
                    .collect();
                let resp_cookies_disp: Vec<(String, String)> = resp_cookies
                    .into_iter()
                    .map(|(k, v)| {
                        if privacy {
                            (k, format!("[REDACTED:{}]", v.len()))
                        } else {
                            (k, v)
                        }
                    })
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
                    .when(!req_cookies_disp.is_empty(), |col| {
                        col.child(render_kv_table(
                            "kv-req-cookies",
                            t(locale, Text::CookiesSection),
                            &req_cookies_disp,
                            locale,
                            cx,
                        ))
                    })
                    .when(!resp_cookies_disp.is_empty(), |col| {
                        col.child(render_kv_table(
                            "kv-resp-cookies",
                            t(locale, Text::SetCookiesSection),
                            &resp_cookies_disp,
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
            InspectorTab::Frames => render_stream_frames(ex, locale, cx).into_any_element(),
            InspectorTab::ResponseBody => {
                let raw_body = ex.formatted_response_body();
                let body = if self.privacy_mode {
                    redact_body(&raw_body)
                } else {
                    raw_body
                };
                let content_type = header_value(&ex.response_headers, "content-type")
                    .unwrap_or("text/plain")
                    .to_owned();
                let image_preview = ex.response_image_base64.as_deref().and_then(|b64| {
                    let bytes_vec = decode_base64(b64)?;
                    let mime = ex.response_image_mime().unwrap_or("image/png");
                    let fmt = match mime.to_ascii_lowercase().as_str() {
                        "image/jpeg" | "image/jpg" => ImageFormat::Jpeg,
                        "image/gif" => ImageFormat::Gif,
                        "image/webp" => ImageFormat::Webp,
                        _ => ImageFormat::Png,
                    };
                    Some(Arc::new(Image::from_bytes(fmt, bytes_vec)))
                });
                column()
                    .w_full()
                    .min_w_0()
                    .gap_3()
                    .when_some(image_preview, |col, image| {
                        col.child(
                            div()
                                .p_4()
                                .rounded(radius::PANEL)
                                .border_1()
                                .border_color(theme.border)
                                .bg(theme.muted.opacity(0.3))
                                .flex()
                                .justify_center()
                                .child(
                                    img(image)
                                        .max_w(px(460.))
                                        .max_h(px(320.))
                                        .object_fit(ObjectFit::Contain),
                                ),
                        )
                    })
                    .child(self.render_body_viewer(
                        "resp-body",
                        &content_type,
                        ex.response_bytes,
                        &body,
                        locale,
                        cx,
                    ))
                    .into_any_element()
            }
            InspectorTab::RequestBody => {
                let raw_body = ex.formatted_request_body();
                let body = if self.privacy_mode {
                    redact_body(&raw_body)
                } else {
                    raw_body
                };
                let content_type = header_value(&ex.request_headers, "content-type")
                    .unwrap_or("text/plain")
                    .to_owned();
                let form_fields = parse_form_fields(&content_type, &ex.request_body);
                column()
                    .w_full()
                    .min_w_0()
                    .gap_4()
                    .when_some(form_fields, |col, pairs| {
                        col.child(render_kv_table(
                            "kv-form-fields",
                            t(locale, Text::FormDataSection),
                            &pairs,
                            locale,
                            cx,
                        ))
                    })
                    .child(self.render_body_viewer(
                        "req-body",
                        &content_type,
                        ex.request_bytes,
                        &body,
                        locale,
                        cx,
                    ))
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
            InspectorTab::Compose => self.render_compose_editor(locale, cx).into_any_element(),
            InspectorTab::Diff => self
                .render_diff_viewer(ex, snap, locale, cx)
                .into_any_element(),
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

        let detected_lan_host = snap
            .lan_addr
            .as_deref()
            .and_then(|addr| addr.rsplit_once(':').map(|(h, _)| h.to_owned()));
        let effective_port = snap
            .lan_addr
            .as_deref()
            .and_then(|addr| {
                addr.rsplit_once(':')
                    .and_then(|(_, p)| p.parse::<u16>().ok())
            })
            .unwrap_or(snap.config.listen_port);
        let lan_host_display = detected_lan_host
            .clone()
            .unwrap_or_else(|| t(locale, Text::NoLanIpHint).to_owned());
        let lan_host_copy = detected_lan_host.clone();
        let proxy_url_display = detected_lan_host
            .as_deref()
            .map(|h| format!("http://{h}:{effective_port}"))
            .unwrap_or_else(|| format!("http://127.0.0.1:{effective_port}"));
        let proxy_url_copy = proxy_url_display.clone();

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
            .unwrap_or_else(|| format!("{proxy_url_display}/ca"));
        let ca_url_copy = ca_url.clone();
        let cfg_start = snap.config.clone();
        let stores_start = self.stores.clone();

        let mobile_card = card(cx)
            .p_4()
            .gap_3()
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(text::SECTION)
                            .child(t(locale, Text::MobileSetup)),
                    )
                    .child(if snap.running {
                        row()
                            .px_2p5()
                            .py_1()
                            .rounded_full()
                            .bg(theme.success.opacity(0.14))
                            .gap_1p5()
                            .child(div().size(px(7.)).rounded_full().bg(theme.success))
                            .child(
                                data_text(
                                    format!(
                                        "{}:{effective_port}",
                                        detected_lan_host.as_deref().unwrap_or("127.0.0.1")
                                    ),
                                    cx,
                                )
                                .text_size(text::COMPACT)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.success),
                            )
                            .into_any_element()
                    } else {
                        row()
                            .gap_2()
                            .child(
                                div()
                                    .px_2p5()
                                    .py_1()
                                    .rounded_full()
                                    .bg(theme.warning.opacity(0.14))
                                    .text_size(text::COMPACT)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.warning)
                                    .child(t(locale, Text::CaptureProxyStopped)),
                            )
                            .child(
                                Button::new("mobile-start-capture")
                                    .small()
                                    .primary()
                                    .rounded(radius::CONTROL)
                                    .label(t(locale, Text::StartCaptureProxy))
                                    .on_click(move |_, _, cx| {
                                        let mut next = cfg_start.clone();
                                        next.enabled = true;
                                        stores_start.update_capture_config(next, cx);
                                    }),
                            )
                            .into_any_element()
                    }),
            )
            .child(
                row()
                    .items_start()
                    .gap_4()
                    .child(
                        column()
                            .flex_none()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .p_2()
                                    .rounded(radius::PANEL)
                                    .border_1()
                                    .border_color(theme.border)
                                    .bg(rgb(0xffffff))
                                    .child(match qr_widget {
                                        Some(qr) => qr.into_any_element(),
                                        None => div()
                                            .size(px(117.))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                gpui_kit::component::Icon::new(IconName::QrCode)
                                                    .size(px(36.))
                                                    .text_color(theme.muted_foreground),
                                            )
                                            .into_any_element(),
                                    }),
                            )
                            .child(
                                div()
                                    .text_size(text::CAPTION)
                                    .text_color(theme.muted_foreground)
                                    .child(t(locale, Text::ScanQrToInstallCa)),
                            ),
                    )
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .gap_3()
                            .child(
                                column()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(text::BODY)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.foreground)
                                            .child(t(locale, Text::MobileSetupStep1)),
                                    )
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
                                                            .rounded(radius::CONTROL)
                                                            .bg(theme.muted)
                                                            .gap_1p5()
                                                            .child(
                                                                data_text(lan_host_display, cx)
                                                                    .text_size(px(14.))
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    ),
                                                            )
                                                            .when_some(lan_host_copy, |r, host| {
                                                                r.child(
                                                                    Button::new("copy-lan-host")
                                                                        .xsmall()
                                                                        .ghost()
                                                                        .icon(IconName::Copy)
                                                                        .on_click(move |_, _, cx| {
                                                                            cx.write_to_clipboard(
                                                                                ClipboardItem::new_string(
                                                                                    host.clone(),
                                                                                ),
                                                                            )
                                                                        }),
                                                                )
                                                            }),
                                                    ),
                                            )
                                            .child(
                                                column()
                                                    .gap_1()
                                                    .child(muted(t(locale, Text::ServerPort), cx))
                                                    .child(
                                                        row()
                                                            .gap_1p5()
                                                            .child(
                                                                div().w(px(90.)).child(
                                                                    Input::new(&listen_port_input)
                                                                        .small(),
                                                                ),
                                                            )
                                                            .child(
                                                                Button::new("save-capture-port")
                                                                    .small()
                                                                    .primary()
                                                                    .rounded(radius::CONTROL)
                                                                    .label(t(locale, Text::Save))
                                                                    .disabled(!port_dirty)
                                                                    .on_click(cx.listener(
                                                                        move |view, _, _, cx| {
                                                                            if let Some(port) =
                                                                                parsed_port
                                                                            {
                                                                                let mut next =
                                                                                    cfg_port.clone();
                                                                                next.listen_port =
                                                                                    port;
                                                                                view.apply_config(
                                                                                    next, cx,
                                                                                );
                                                                            }
                                                                        },
                                                                    )),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                column()
                                                    .gap_1()
                                                    .child(muted(
                                                        t(locale, Text::ProxyUrlLabel),
                                                        cx,
                                                    ))
                                                    .child(
                                                        row()
                                                            .px_2p5()
                                                            .py_1()
                                                            .rounded(radius::CONTROL)
                                                            .bg(theme.muted)
                                                            .gap_1p5()
                                                            .child(
                                                                data_text(proxy_url_display, cx)
                                                                    .text_size(px(13.5))
                                                                    .font_weight(
                                                                        FontWeight::MEDIUM,
                                                                    ),
                                                            )
                                                            .child(
                                                                Button::new("copy-proxy-url")
                                                                    .xsmall()
                                                                    .ghost()
                                                                    .icon(IconName::Copy)
                                                                    .on_click(move |_, _, cx| {
                                                                        cx.write_to_clipboard(
                                                                            ClipboardItem::new_string(
                                                                                proxy_url_copy
                                                                                    .clone(),
                                                                            ),
                                                                        )
                                                                    }),
                                                            ),
                                                    ),
                                            ),
                                    ),
                            )
                            .child(
                                column()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_size(text::BODY)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.foreground)
                                            .child(t(locale, Text::MobileSetupStep2)),
                                    )
                                    .child(
                                        row()
                                            .gap_1p5()
                                            .child(
                                                row()
                                                    .px_2p5()
                                                    .py_1()
                                                    .rounded(radius::CONTROL)
                                                    .bg(theme.muted)
                                                    .gap_1p5()
                                                    .child(
                                                        data_text(ca_url, cx)
                                                            .text_size(px(13.5))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .truncate(),
                                                    )
                                                    .child(
                                                        Button::new("copy-ca-url")
                                                            .xsmall()
                                                            .ghost()
                                                            .icon(IconName::Copy)
                                                            .on_click(move |_, _, cx| {
                                                                cx.write_to_clipboard(
                                                                    ClipboardItem::new_string(
                                                                        ca_url_copy.clone(),
                                                                    ),
                                                                )
                                                            }),
                                                    ),
                                            ),
                                    )
                                    .child(muted(t(locale, Text::MobileCaShortcutHint), cx)),
                            )
                            .child(
                                row()
                                    .flex_wrap()
                                    .justify_between()
                                    .gap_2()
                                    .pt_1()
                                    .border_t_1()
                                    .border_color(theme.border.opacity(0.6))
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

        let simulator_card = cfg!(target_os = "macos").then(|| {
            let mut sim_list = column().gap_1p5();
            if self.simulators.is_empty() {
                sim_list = sim_list.child(muted(t(locale, Text::NoBootedSimulator), cx));
            } else {
                for (idx, sim) in self.simulators.iter().enumerate() {
                    let udid = sim.udid.clone();
                    sim_list = sim_list.child(
                        row()
                            .w_full()
                            .justify_between()
                            .px_3()
                            .py_2()
                            .rounded(radius::CONTROL)
                            .bg(theme.muted.opacity(0.45))
                            .child(
                                row()
                                    .gap_2()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_size(text::COMPACT)
                                            .child(sim.name.clone()),
                                    )
                                    .child(
                                        data_text(sim.runtime.clone(), cx)
                                            .text_size(text::CAPTION)
                                            .text_color(theme.muted_foreground),
                                    ),
                            )
                            .child(
                                Button::new(("install-sim-ca-one", idx))
                                    .small()
                                    .outline()
                                    .rounded(radius::CONTROL)
                                    .icon(IconName::Shield)
                                    .label(t(locale, Text::InstallSimCa))
                                    .disabled(self.installing_sim_ca)
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.install_simulator_ca(Some(udid.clone()), cx);
                                    })),
                            ),
                    );
                }
            }
            card(cx)
                .p_4()
                .gap_2p5()
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(text::SECTION)
                                .child(t(locale, Text::IosSimulatorTitle)),
                        )
                        .child(
                            row()
                                .gap_1p5()
                                .child(
                                    Button::new("refresh-ios-simulators")
                                        .small()
                                        .ghost()
                                        .rounded(radius::CONTROL)
                                        .icon(IconName::RefreshCw)
                                        .label(t(locale, Text::RefreshSimulators))
                                        .disabled(self.loading_simulators)
                                        .on_click(cx.listener(|view, _, _, cx| {
                                            view.refresh_simulators(cx);
                                        })),
                                )
                                .when(!self.simulators.is_empty(), |r| {
                                    r.child(
                                        Button::new("install-all-sim-ca")
                                            .small()
                                            .primary()
                                            .rounded(radius::CONTROL)
                                            .icon(IconName::Smartphone)
                                            .label(t(locale, Text::InstallSimCa))
                                            .disabled(self.installing_sim_ca)
                                            .on_click(cx.listener(|view, _, _, cx| {
                                                view.install_simulator_ca(None, cx);
                                            })),
                                    )
                                }),
                        ),
                )
                .child(muted(t(locale, Text::IosSimulatorHint), cx))
                .child(sim_list)
        });

        column()
            .id("capture-mobile-scroll")
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .gap_3()
            .pr_1()
            .child(mobile_card)
            .when_some(simulator_card, |c, card_el| c.child(card_el))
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
        let rule_group_input = inputs.rule_group.clone();

        let mp_val = mock_pattern.read(cx).value().trim().to_owned();
        let mb_val = mock_body.read(cx).value().to_owned();
        let rp_val = rw_pattern.read(cx).value().trim().to_owned();
        let rn_val = rw_name.read(cx).value().trim().to_owned();
        let rv_val = rw_value.read(cx).value().to_owned();
        let group_val = {
            let raw = rule_group_input.read(cx).value().trim().to_owned();
            if raw.is_empty() {
                "Default".into()
            } else {
                raw
            }
        };
        let group_val_mock = group_val.clone();
        let group_val_rw = group_val;

        let groups: BTreeSet<String> = snap
            .config
            .mock_rules
            .iter()
            .map(|r| r.group_label().to_owned())
            .chain(
                snap.config
                    .rewrite_rules
                    .iter()
                    .map(|r| r.group_label().to_owned()),
            )
            .collect();
        let mut group_chips = row().flex_wrap().gap_1p5();
        for (idx, group_name) in groups.iter().enumerate() {
            let any_enabled = snap
                .config
                .mock_rules
                .iter()
                .any(|r| r.group_label() == group_name && r.enabled)
                || snap
                    .config
                    .rewrite_rules
                    .iter()
                    .any(|r| r.group_label() == group_name && r.enabled);
            let cfg_grp = snap.config.clone();
            let stores_grp = self.stores.clone();
            let gname = group_name.clone();
            group_chips = group_chips.child(
                Button::new(("rule-group-chip", idx))
                    .small()
                    .when(any_enabled, |b| b.primary())
                    .when(!any_enabled, |b| b.outline())
                    .rounded(radius::CONTROL)
                    .label(format!(
                        "{} {}",
                        if any_enabled { "●" } else { "○" },
                        group_name
                    ))
                    .on_click(move |_, _, cx| {
                        let mut next = cfg_grp.clone();
                        let target_state = !any_enabled;
                        for r in &mut next.mock_rules {
                            if r.group_label() == gname {
                                r.enabled = target_state;
                            }
                        }
                        for r in &mut next.rewrite_rules {
                            if r.group_label() == gname {
                                r.enabled = target_state;
                            }
                        }
                        stores_grp.update_capture_config(next, cx);
                    }),
            );
        }
        let cfg_exp = snap.config.clone();
        let cfg_imp = snap.config.clone();
        let groups_bar = card(cx).p_3p5().gap_2().child(
            row()
                .w_full()
                .flex_wrap()
                .justify_between()
                .gap_2()
                .child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .w(px(170.))
                                .child(Input::new(&rule_group_input).small()),
                        )
                        .child(group_chips),
                )
                .child(
                    row()
                        .gap_1p5()
                        .child(
                            Button::new("export-rules-json")
                                .small()
                                .ghost()
                                .rounded(radius::CONTROL)
                                .icon(IconName::Upload)
                                .label(t(locale, Text::ExportRulesJson))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.export_rules_json(cfg_exp.clone(), cx);
                                })),
                        )
                        .child(
                            Button::new("import-rules-json")
                                .small()
                                .outline()
                                .rounded(radius::CONTROL)
                                .icon(IconName::Download)
                                .label(t(locale, Text::ImportRulesJson))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.import_rules_json(cfg_imp.clone(), cx);
                                })),
                        ),
                ),
        );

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
                                    format!(
                                        "[{}] {} · HTTP {}",
                                        rule.group_label(),
                                        rule.url_pattern,
                                        rule.status_code
                                    ),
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
                                    group: group_val_mock.clone(),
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
                                data_text(
                                    format!("[{}] {}", rule.group_label(), rule.url_pattern),
                                    cx,
                                )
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
                                    group: group_val_rw.clone(),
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
            .child(groups_bar)
            .child(mock_card)
            .child(rw_card)
    }

    fn render_breakpoints(
        &mut self,
        snap: &vela_domain::CaptureSnapshot,
        locale: Locale,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = cx.theme().clone();
        if let Some(first_bp) = snap.pending_breakpoints.first()
            && self.loaded_bp_id != Some(first_bp.id)
            && let Some(inputs) = &self.inputs
        {
            self.loaded_bp_id = Some(first_bp.id);
            inputs
                .bp_edit_url
                .update(cx, |s, cx| s.set_value(first_bp.url.clone(), window, cx));
            inputs.bp_edit_status.update(cx, |s, cx| {
                s.set_value(
                    first_bp
                        .status
                        .map(|code| code.to_string())
                        .unwrap_or_default(),
                    window,
                    cx,
                )
            });
            inputs.bp_edit_headers.update(cx, |s, cx| {
                s.set_value(format_headers_text(&first_bp.headers), window, cx)
            });
            inputs
                .bp_edit_body
                .update(cx, |s, cx| s.set_value(first_bp.body.clone(), window, cx));
        }
        let Some(inputs) = &self.inputs else {
            return column().id("capture-bp-empty");
        };
        let bp_pattern = inputs.bp_pattern.clone();
        let bp_method = inputs.bp_method.clone();
        let bp_edit_status = inputs.bp_edit_status.clone();
        let bp_edit_url = inputs.bp_edit_url.clone();
        let bp_edit_headers = inputs.bp_edit_headers.clone();
        let bp_edit_body = inputs.bp_edit_body.clone();

        let pat_val = bp_pattern.read(cx).value().trim().to_owned();
        let method_val = bp_method.read(cx).value().trim().to_ascii_uppercase();

        let pending_card = snap
            .pending_breakpoints
            .first()
            .map(|bp: &PendingBreakpoint| {
                let bp_id = bp.id;
                let bp_method_orig = bp.method.clone();
                let bp_phase = bp.phase;
                let edit_url_r = bp_edit_url.clone();
                let edit_status_r = bp_edit_status.clone();
                let edit_headers_r = bp_edit_headers.clone();
                let edit_body_r = bp_edit_body.clone();
                card(cx)
                    .p_4()
                    .gap_3()
                    .border_color(theme.warning)
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .gap_2()
                            .child(
                                row()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .px_2()
                                            .py(px(2.))
                                            .rounded(radius::BADGE)
                                            .bg(theme.warning.opacity(0.18))
                                            .text_size(text::CAPTION)
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme.warning)
                                            .child(format!("⏸ {}", bp.phase.label())),
                                    )
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_size(text::SECTION)
                                            .child(format!(
                                                "{} #{} ({})",
                                                t(locale, Text::BreakpointPaused),
                                                bp.id,
                                                bp.matched_rule
                                            )),
                                    ),
                            )
                            .child(
                                row()
                                    .gap_1p5()
                                    .child(
                                        Button::new("bp-abort-btn")
                                            .small()
                                            .outline()
                                            .rounded(radius::CONTROL)
                                            .icon(IconName::CircleX)
                                            .label(t(locale, Text::AbortAction))
                                            .on_click(cx.listener(move |view, _, _, cx| {
                                                view.resolve_breakpoint(
                                                    bp_id,
                                                    BreakpointDecision::Abort,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("bp-resume-btn")
                                            .small()
                                            .primary()
                                            .rounded(radius::CONTROL)
                                            .icon(IconName::Play)
                                            .label(t(locale, Text::ResumeAction))
                                            .on_click(cx.listener(move |view, _, _, cx| {
                                                let url =
                                                    edit_url_r.read(cx).value().trim().to_owned();
                                                let status = edit_status_r
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .parse::<u16>()
                                                    .ok();
                                                let headers = parse_headers_text(
                                                    &edit_headers_r.read(cx).value(),
                                                );
                                                let body = edit_body_r.read(cx).value().to_string();
                                                view.resolve_breakpoint(
                                                    bp_id,
                                                    BreakpointDecision::Continue {
                                                        method: Some(bp_method_orig.clone()),
                                                        url: Some(url),
                                                        status,
                                                        headers,
                                                        body,
                                                    },
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        row()
                            .w_full()
                            .gap_2()
                            .when(bp_phase == BreakpointPhase::Response, |r| {
                                r.child(
                                    div()
                                        .w(px(90.))
                                        .flex_none()
                                        .child(Input::new(&bp_edit_status).small()),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&bp_edit_url).small()),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(110.))
                            .child(Editor::new(&bp_edit_headers).h_full()),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(150.))
                            .child(Editor::new(&bp_edit_body).h_full()),
                    )
            });

        let cfg_add_bp = snap.config.clone();
        let req_checked = self.bp_break_request;
        let resp_checked = self.bp_break_response;
        let mut bp_list = column().gap_2();
        for (idx, rule) in snap.config.breakpoints.iter().enumerate() {
            let cfg_t = snap.config.clone();
            let cfg_d = snap.config.clone();
            let stores_t = self.stores.clone();
            let stores_d = self.stores.clone();
            let phase_desc = match (rule.break_request, rule.break_response) {
                (true, true) => "Request + Response",
                (true, false) => "Request",
                (false, true) => "Response",
                (false, false) => "Disabled",
            };
            bp_list = bp_list.child(
                row()
                    .w_full()
                    .p_2p5()
                    .gap_2()
                    .rounded(px(8.))
                    .bg(theme.muted)
                    .child(
                        Switch::new(("bp-rule-toggle", idx))
                            .checked(rule.enabled)
                            .on_click(move |next, _, cx| {
                                let mut next_cfg = cfg_t.clone();
                                if let Some(r) = next_cfg.breakpoints.get_mut(idx) {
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
                                    format!(
                                        "{}{}",
                                        rule.method
                                            .as_deref()
                                            .map(|m| format!("{m} "))
                                            .unwrap_or_default(),
                                        rule.url_pattern
                                    ),
                                    cx,
                                )
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .truncate(),
                            )
                            .child(
                                data_text(phase_desc, cx)
                                    .text_size(px(12.))
                                    .text_color(theme.muted_foreground),
                            ),
                    )
                    .child(
                        Button::new(("bp-rule-del", idx))
                            .xsmall()
                            .ghost()
                            .icon(IconName::Trash)
                            .on_click(move |_, _, cx| {
                                let mut next_cfg = cfg_d.clone();
                                if idx < next_cfg.breakpoints.len() {
                                    next_cfg.breakpoints.remove(idx);
                                    stores_d.update_capture_config(next_cfg, cx);
                                }
                            }),
                    ),
            );
        }

        let rules_card = card(cx)
            .p_4()
            .gap_3()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(text::SECTION)
                    .child(t(locale, Text::BreakpointsTab)),
            )
            .child(
                row()
                    .w_full()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(200.))
                            .child(Input::new(&bp_pattern).small()),
                    )
                    .child(div().w(px(130.)).child(Input::new(&bp_method).small()))
                    .child(
                        Button::new("bp-toggle-req-draft")
                            .small()
                            .when(req_checked, |b| b.primary())
                            .when(!req_checked, |b| b.outline())
                            .rounded(radius::CONTROL)
                            .label(t(locale, Text::BreakOnRequest))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.bp_break_request = !view.bp_break_request;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("bp-toggle-resp-draft")
                            .small()
                            .when(resp_checked, |b| b.primary())
                            .when(!resp_checked, |b| b.outline())
                            .rounded(radius::CONTROL)
                            .label(t(locale, Text::BreakOnResponse))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.bp_break_response = !view.bp_break_response;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("add-bp-rule")
                            .small()
                            .primary()
                            .icon(IconName::Plus)
                            .label(t(locale, Text::AddAction))
                            .disabled(pat_val.is_empty() || (!req_checked && !resp_checked))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let mut next = cfg_add_bp.clone();
                                next.breakpoints.push(BreakpointRule {
                                    id: format!("bp-{}", next.breakpoints.len() + 1),
                                    enabled: true,
                                    url_pattern: pat_val.clone(),
                                    method: if method_val.is_empty() {
                                        None
                                    } else {
                                        Some(method_val.clone())
                                    },
                                    break_request: req_checked,
                                    break_response: resp_checked,
                                });
                                view.apply_config(next, cx);
                                if let Some(inputs) = &view.inputs {
                                    inputs
                                        .bp_pattern
                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                    inputs
                                        .bp_method
                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                }
                            })),
                    ),
            )
            .child(bp_list);

        column()
            .id("capture-bp-scroll")
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .gap_3()
            .pr_1()
            .when_some(pending_card, |c, card_el| c.child(card_el))
            .child(rules_card)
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

    fn render_body_viewer(
        &self,
        id: &'static str,
        content_type: &str,
        byte_len: usize,
        body: &str,
        locale: Locale,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
        let body_search = self.inputs.as_ref().map(|i| i.body_search.clone());
        let json_rows = flatten_json_tree(body, &self.collapsed_json);
        let Some(rows) = json_rows else {
            return render_code_viewer(
                id,
                content_type,
                byte_len,
                body,
                body_search.as_ref(),
                locale,
                cx,
            );
        };

        let mode_bar = row()
            .w_full()
            .justify_between()
            .items_center()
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
                        data_text(bytes(byte_len as u64), cx)
                            .text_size(text::COMPACT)
                            .text_color(theme.muted_foreground),
                    ),
            )
            .child(
                row()
                    .gap_1p5()
                    .child(
                        segment_group(cx)
                            .child(
                                segment_tab(
                                    (id, 1000usize),
                                    t(locale, Text::TreeView),
                                    self.json_tree_mode,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |view, _, _, cx| {
                                        view.json_tree_mode = true;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                segment_tab(
                                    (id, 1001usize),
                                    t(locale, Text::PrettyView),
                                    !self.json_tree_mode,
                                    cx,
                                )
                                .on_click(cx.listener(
                                    |view, _, _, cx| {
                                        view.json_tree_mode = false;
                                        cx.notify();
                                    },
                                )),
                            ),
                    )
                    .child({
                        let copy_text = body.to_owned();
                        Button::new((id, 1002usize))
                            .small()
                            .ghost()
                            .h(height::CONTROL_SM)
                            .rounded(radius::CONTROL)
                            .icon(IconName::Copy)
                            .label(t(locale, Text::CopyBody))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()))
                            })
                    }),
            );

        if !self.json_tree_mode {
            return column()
                .w_full()
                .min_w_0()
                .gap_2()
                .child(mode_bar)
                .child(render_code_viewer(
                    id,
                    content_type,
                    byte_len,
                    body,
                    body_search.as_ref(),
                    locale,
                    cx,
                ));
        }

        let needle = body_search
            .as_ref()
            .map(|input| input.read(cx).value().trim().to_ascii_lowercase())
            .unwrap_or_default();

        let mut tree_box = column()
            .gap_0()
            .w_full()
            .min_w_0()
            .rounded(radius::PANEL)
            .border_1()
            .border_color(theme.border)
            .bg(theme.muted.opacity(0.35))
            .overflow_hidden();

        for (idx, item) in rows.into_iter().enumerate() {
            let matched = !needle.is_empty()
                && (item
                    .key
                    .as_deref()
                    .is_some_and(|k| k.to_ascii_lowercase().contains(&needle))
                    || item.value_text.to_ascii_lowercase().contains(&needle));
            let val_color = match item.value_kind {
                JsonValueKind::String => theme.success,
                JsonValueKind::Number => theme.primary,
                JsonValueKind::Bool => theme.warning,
                JsonValueKind::Null => theme.muted_foreground,
                JsonValueKind::Object | JsonValueKind::Array => theme.muted_foreground,
            };
            let path_for_toggle = item.path.clone();
            let collapsible = item.collapsible;
            let val_for_copy = item.value_text.clone();
            let indent = px((item.depth * 16 + 10) as f32);

            tree_box = tree_box.child(
                row()
                    .id((id, idx + 2000))
                    .w_full()
                    .min_w_0()
                    .h(px(26.))
                    .pl(indent)
                    .pr_3()
                    .gap_1p5()
                    .items_center()
                    .when(matched, |r| r.bg(theme.accent))
                    .cursor_pointer()
                    .hover(|s| {
                        s.bg(if matched {
                            theme.accent
                        } else {
                            theme.list_hover
                        })
                    })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if collapsible {
                            if !view.collapsed_json.remove(&path_for_toggle) {
                                view.collapsed_json.insert(path_for_toggle.clone());
                            }
                            cx.notify();
                        } else {
                            cx.write_to_clipboard(ClipboardItem::new_string(val_for_copy.clone()));
                        }
                    }))
                    .child(
                        div()
                            .w(px(14.))
                            .flex_none()
                            .text_size(text::CAPTION)
                            .text_color(theme.muted_foreground)
                            .child(if item.collapsible {
                                if item.collapsed { "▸" } else { "▾" }
                            } else {
                                " "
                            }),
                    )
                    .when_some(item.key, |r, key| {
                        r.child(
                            div()
                                .flex_none()
                                .text_size(text::COMPACT)
                                .font_family(theme.mono_font_family.clone())
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.foreground)
                                .child(format!("{key}:")),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_nowrap()
                            .truncate()
                            .text_size(text::COMPACT)
                            .font_family(theme.mono_font_family.clone())
                            .text_color(val_color)
                            .child(item.value_text),
                    ),
            );
        }

        column()
            .w_full()
            .min_w_0()
            .gap_2()
            .child(mode_bar)
            .when_some(body_search, |col, input| {
                col.child(
                    div()
                        .w(px(240.))
                        .child(Input::new(&input).small().cleanable(true)),
                )
            })
            .child(tree_box)
    }

    fn render_compose_editor(&self, locale: Locale, cx: &mut Context<Self>) -> Div {
        let Some(inputs) = &self.inputs else {
            return column();
        };
        let method_input = inputs.compose_method.clone();
        let url_input = inputs.compose_url.clone();
        let headers_input = inputs.compose_headers.clone();
        let body_input = inputs.compose_body.clone();
        let url_empty = url_input.read(cx).value().trim().is_empty();

        column()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(
                row()
                    .w_full()
                    .gap_2()
                    .child(
                        div()
                            .w(px(100.))
                            .flex_none()
                            .child(Input::new(&method_input).small()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&url_input).small()),
                    )
                    .child(
                        Button::new("compose-send-btn")
                            .small()
                            .primary()
                            .rounded(radius::CONTROL)
                            .icon(IconName::Play)
                            .label(t(locale, Text::SendRequest))
                            .disabled(self.composing || url_empty)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.send_composed_request(cx);
                            })),
                    ),
            )
            .child(
                column()
                    .w_full()
                    .gap_1()
                    .child(muted(t(locale, Text::RequestHeadersSection), cx))
                    .child(
                        div()
                            .w_full()
                            .h(px(120.))
                            .child(Editor::new(&headers_input).h_full()),
                    ),
            )
            .child(
                column()
                    .w_full()
                    .gap_1()
                    .child(muted(t(locale, Text::RequestBody), cx))
                    .child(
                        div()
                            .w_full()
                            .h(px(170.))
                            .child(Editor::new(&body_input).h_full()),
                    ),
            )
    }

    fn render_diff_viewer(
        &self,
        left: &CapturedExchange,
        snap: &vela_domain::CaptureSnapshot,
        locale: Locale,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
        let peers: Vec<&CapturedExchange> = snap
            .exchanges
            .iter()
            .filter(|e| e.id != left.id)
            .take(12)
            .collect();
        let right = self
            .diff_target_id
            .and_then(|id| peers.iter().copied().find(|e| e.id == id))
            .or_else(|| peers.first().copied());

        let mut peer_bar = row().w_full().flex_wrap().gap_1p5().items_center().child(
            div()
                .text_size(text::CAPTION)
                .text_color(theme.muted_foreground)
                .child(format!("{}:", t(locale, Text::CompareSelectHint))),
        );
        for peer in &peers {
            let peer_id = peer.id;
            let active = right.is_some_and(|r| r.id == peer_id);
            peer_bar = peer_bar.child(
                div()
                    .id(("diff-peer", peer_id))
                    .px_2()
                    .py(px(3.))
                    .rounded(radius::CONTROL)
                    .bg(if active { theme.accent } else { theme.muted })
                    .text_size(text::CAPTION)
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if active {
                        theme.accent_foreground
                    } else {
                        theme.foreground
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.diff_target_id = Some(peer_id);
                        cx.notify();
                    }))
                    .child(format!("#{} {} {}", peer.id, peer.method, peer.host)),
            );
        }

        let Some(right) = right else {
            return column()
                .w_full()
                .gap_3()
                .child(peer_bar)
                .child(muted(t(locale, Text::Empty), cx));
        };

        let diff = diff_exchanges(left, right);
        let mut out = column().w_full().min_w_0().gap_4().child(peer_bar);
        if diff.total_changes() == 0 {
            return out.child(muted(t(locale, Text::NoDiffChanges), cx));
        }
        out = out
            .child(render_diff_section("Summary", &diff.summary, cx))
            .child(render_diff_section(
                t(locale, Text::RequestHeadersSection),
                &diff.request_headers,
                cx,
            ))
            .child(render_diff_section(
                t(locale, Text::ResponseHeadersSection),
                &diff.response_headers,
                cx,
            ))
            .child(render_diff_section(
                t(locale, Text::RequestBody),
                &diff.request_body,
                cx,
            ))
            .child(render_diff_section(
                t(locale, Text::ResponseBody),
                &diff.response_body,
                cx,
            ));
        out
    }
}

fn render_stream_frames(ex: &CapturedExchange, locale: Locale, cx: &App) -> Div {
    let theme = cx.theme();
    if ex.frames.is_empty() {
        return div().p_4().child(muted(t(locale, Text::Empty), cx));
    }
    let mut list = column()
        .gap_0()
        .w_full()
        .min_w_0()
        .rounded(radius::PANEL)
        .border_1()
        .border_color(theme.border)
        .overflow_hidden();

    for (idx, frame) in ex.frames.iter().enumerate() {
        let payload_copy = frame.payload.clone();
        let dir_color = match frame.direction {
            vela_domain::FrameDirection::Outbound => theme.primary,
            vela_domain::FrameDirection::Inbound => theme.success,
            vela_domain::FrameDirection::Event => theme.warning,
        };
        let label = frame
            .event_type
            .as_deref()
            .unwrap_or(frame.opcode.as_str())
            .to_owned();
        let row_bg = if idx % 2 == 1 {
            theme.muted.opacity(0.22)
        } else {
            theme.transparent
        };
        list = list.child(
            row()
                .id(("stream-frame", idx))
                .w_full()
                .min_w_0()
                .px_3()
                .py_2()
                .gap_2p5()
                .items_start()
                .bg(row_bg)
                .border_b_1()
                .border_color(theme.border.opacity(0.45))
                .cursor_pointer()
                .hover(|s| s.bg(theme.list_hover))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(payload_copy.clone()))
                })
                .child(
                    data_text(format!("#{}", frame.seq), cx)
                        .w(px(34.))
                        .flex_none()
                        .text_size(text::CAPTION)
                        .text_color(theme.muted_foreground),
                )
                .child(
                    div()
                        .w(px(20.))
                        .flex_none()
                        .text_size(text::COMPACT)
                        .font_weight(FontWeight::BOLD)
                        .text_color(dir_color)
                        .child(frame.direction.arrow()),
                )
                .child(
                    div()
                        .flex_none()
                        .px_1p5()
                        .py(px(1.))
                        .rounded(radius::BADGE)
                        .bg(dir_color.opacity(0.14))
                        .text_size(text::BADGE)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(dir_color)
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(text::COMPACT)
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.foreground)
                        .child(frame.payload.clone()),
                )
                .child(
                    data_text(format!("+{}ms", frame.offset_ms), cx)
                        .w(px(62.))
                        .flex_none()
                        .text_right()
                        .text_size(text::CAPTION)
                        .text_color(theme.muted_foreground),
                ),
        );
    }
    list
}

fn render_diff_section(title: &str, entries: &[DiffEntry], cx: &App) -> Div {
    let theme = cx.theme();
    let changed: Vec<&DiffEntry> = entries
        .iter()
        .filter(|e| e.kind != DiffKind::Same)
        .collect();
    if changed.is_empty() {
        return div();
    }
    let mut table = column()
        .gap_0()
        .w_full()
        .min_w_0()
        .rounded(radius::PANEL)
        .border_1()
        .border_color(theme.border)
        .overflow_hidden();

    for entry in changed {
        let (symbol, color, bg) = match entry.kind {
            DiffKind::Added => ("+", theme.success, theme.success.opacity(0.08)),
            DiffKind::Removed => ("-", theme.danger, theme.danger.opacity(0.08)),
            DiffKind::Changed => ("~", theme.warning, theme.warning.opacity(0.08)),
            DiffKind::Same => (" ", theme.muted_foreground, theme.transparent),
        };
        let detail = match (&entry.left, &entry.right) {
            (Some(l), Some(r)) => format!("{l}  →  {r}"),
            (Some(l), None) => l.clone(),
            (None, Some(r)) => r.clone(),
            (None, None) => String::new(),
        };
        table = table.child(
            row()
                .w_full()
                .min_w_0()
                .px_3()
                .py_1p5()
                .gap_2()
                .items_start()
                .bg(bg)
                .border_b_1()
                .border_color(theme.border.opacity(0.4))
                .child(
                    div()
                        .w(px(14.))
                        .flex_none()
                        .font_weight(FontWeight::BOLD)
                        .text_color(color)
                        .child(symbol),
                )
                .child(
                    data_text(entry.key.clone(), cx)
                        .w(px(180.))
                        .flex_none()
                        .truncate()
                        .text_size(text::COMPACT)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.foreground),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(text::COMPACT)
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.foreground.opacity(0.9))
                        .child(detail),
                ),
        );
    }

    column()
        .w_full()
        .min_w_0()
        .gap_1()
        .child(
            div()
                .text_size(text::COMPACT)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .child(title.to_owned()),
        )
        .child(table)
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
