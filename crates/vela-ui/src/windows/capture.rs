use super::{
    Locale, Text, bytes,
    capture_helpers::{
        CaptureSort, CaptureSortColumn, LlmTranscript, exchange_has_jwt, external_plugin_badge,
        extract_grpc_status, frame_payload_preview, is_sse_exchange, matches_capture_search,
        parse_llm_sse_transcript, sort_exchanges, step_selection,
    },
    card, column, data_text, error_text, muted, row, segment_group, segment_tab, t,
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
        menu::{ContextMenuExt as _, DropdownMenu, PopupMenuItem},
        resizable::{h_resizable, resizable_panel, v_resizable},
        switch::Switch,
    },
    prelude::FluentBuilder as _,
    *,
};
use std::{collections::HashSet, sync::Arc};
use vela_domain::{
    BreakpointDecision, BreakpointPhase, BreakpointRule, CaptureAction, CaptureConfig,
    CapturedExchange, ComposeRequest, DiffEntry, DiffKind, GraphQlParsed, GrpcClientRequest,
    JsonValueKind, JwtFinding, PLUGIN_GRAPHQL, PLUGIN_JWT, PLUGIN_SSE, PLUGIN_TOOLBOX,
    PendingBreakpoint, ProtoMethodInfo, RuleHitStage, SimulatorDevice, SseEvent, SseSummary,
    StreamKind, ThrottleConfig, ThrottlePreset, build_incident_bundle, decode_base64,
    diff_exchanges, extract_jwts_from_exchange, flatten_json_tree, format_headers_text,
    format_unix_iso_utc, parse_form_fields, parse_graphql_exchange, parse_headers_text,
    parse_request_cookies, parse_response_cookies, parse_sse_exchange, redact_body,
    redact_header_value, redact_url,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum CaptureTab {
    #[default]
    Requests,
    Client,
    Breakpoints,
    MobileCa,
    Throttle,
}

impl CaptureTab {
    const ALL: [(Self, Text); 5] = [
        (Self::Requests, Text::CaptureRequestsTab),
        (Self::Client, Text::ClientTab),
        (Self::Breakpoints, Text::BreakpointsTab),
        (Self::MobileCa, Text::MobileCaTab),
        (Self::Throttle, Text::ThrottleTab),
    ];
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ClientMode {
    #[default]
    Http,
    Grpc,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ClientResponseTab {
    #[default]
    Body,
    Headers,
}

const HTTP_METHODS: [&str; 5] = ["GET", "POST", "PUT", "PATCH", "DELETE"];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SplitLayout {
    #[default]
    Bottom,
    Side,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum InspectorTab {
    #[default]
    Headers,
    Frames,
    Jwt,
    GraphQl,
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
    Protobuf,
    Stream,
    Mitm,
    Mocked,
    Rewritten,
    Tunnel,
}

impl ActionFilter {
    const ALL: [(Self, &'static str); 7] = [
        (Self::All, "All"),
        (Self::Protobuf, "Proto / RPC"),
        (Self::Stream, "SSE / WS"),
        (Self::Mitm, "MITM"),
        (Self::Mocked, "Mock"),
        (Self::Rewritten, "Rewrite"),
        (Self::Tunnel, "Tunnel"),
    ];

    fn matches(self, ex: &CapturedExchange) -> bool {
        match self {
            Self::All => true,
            Self::Protobuf => ex.protocol_tag.is_some(),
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

struct CaptureInputs {
    search: Entity<InputState>,
    body_search: Entity<InputState>,
    compose_method: Entity<InputState>,
    compose_url: Entity<InputState>,
    compose_headers: Entity<EditorState>,
    compose_body: Entity<EditorState>,
    client_url: Entity<InputState>,
    client_headers: Entity<EditorState>,
    client_body: Entity<EditorState>,
    grpc_endpoint: Entity<InputState>,
    grpc_method: Entity<InputState>,
    grpc_metadata: Entity<EditorState>,
    grpc_body: Entity<EditorState>,
    bp_pattern: Entity<InputState>,
    bp_method: Entity<InputState>,
    bp_edit_status: Entity<InputState>,
    bp_edit_url: Entity<InputState>,
    bp_edit_headers: Entity<EditorState>,
    bp_edit_body: Entity<EditorState>,
    listen_port: Entity<InputState>,
    mitm_host: Entity<InputState>,
    throttle_ip: Entity<InputState>,
    locale: Locale,
}

pub(super) struct CaptureView {
    stores: AppStores,
    show_capture_toggle: bool,
    tab: CaptureTab,
    split_layout: SplitLayout,
    inspector_tab: InspectorTab,
    action_filter: ActionFilter,
    sort: CaptureSort,
    regex_filter: bool,
    body_search_enabled: bool,
    sse_llm_view: bool,
    expanded_frame_seq: Option<u64>,
    show_rewrite_diff: bool,
    selected_id: Option<u64>,
    diff_target_id: Option<u64>,
    url_expanded: bool,
    privacy_mode: bool,
    json_tree_mode: bool,
    collapsed_json: HashSet<String>,
    list_focus: FocusHandle,
    list_scroll: ScrollHandle,
    client_mode: ClientMode,
    client_http_method: String,
    client_response_tab: ClientResponseTab,
    client_response: Option<CapturedExchange>,
    client_sending: bool,
    grpc_methods: Vec<ProtoMethodInfo>,
    grpc_methods_loaded: bool,
    loading_grpc_methods: bool,
    bp_break_request: bool,
    bp_break_response: bool,
    loaded_bp_id: Option<u64>,
    inputs: Option<CaptureInputs>,
    exporting: bool,
    session_busy: bool,
    replaying: bool,
    composing: bool,
    installing_ca: bool,
    installing_sim_ca: bool,
    loading_simulators: bool,
    simulators_loaded: bool,
    simulators: Vec<SimulatorDevice>,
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
        let is_mock = stores.settings.read(cx).snapshot.mock;
        let initial_tab = if is_mock {
            match std::env::var("VELA_MOCK_CAPTURE_TAB").as_deref() {
                Ok("client") => CaptureTab::Client,
                Ok("breakpoints") => CaptureTab::Breakpoints,
                Ok("mobile") => CaptureTab::MobileCa,
                Ok("throttle") => CaptureTab::Throttle,
                _ => CaptureTab::Requests,
            }
        } else {
            CaptureTab::Requests
        };
        let initial_client_mode = if is_mock {
            match std::env::var("VELA_MOCK_CAPTURE_CLIENT_MODE").as_deref() {
                Ok("grpc") => ClientMode::Grpc,
                _ => ClientMode::Http,
            }
        } else {
            ClientMode::Http
        };
        let initial_client_response = if is_mock && initial_tab == CaptureTab::Client {
            let exchanges = &stores.capture.read(cx).0.exchanges;
            match initial_client_mode {
                ClientMode::Grpc => exchanges
                    .iter()
                    .find(|ex| ex.protocol_tag.as_deref() == Some("gRPC"))
                    .cloned(),
                ClientMode::Http => exchanges
                    .iter()
                    .find(|ex| ex.protocol_tag.is_none() && ex.stream_kind == StreamKind::None)
                    .cloned(),
            }
        } else {
            None
        };
        let initial_layout = if is_mock {
            match std::env::var("VELA_MOCK_CAPTURE_LAYOUT").as_deref() {
                Ok("side") => SplitLayout::Side,
                _ => SplitLayout::Bottom,
            }
        } else {
            SplitLayout::Bottom
        };
        let (initial_selected_id, initial_inspector_tab) = if is_mock {
            match std::env::var("VELA_MOCK_CAPTURE_SELECT").as_deref() {
                Ok("proto") => {
                    let proto_id = stores
                        .capture
                        .read(cx)
                        .0
                        .exchanges
                        .iter()
                        .find(|ex| ex.protocol_tag.is_some())
                        .map(|ex| ex.id);
                    (proto_id, InspectorTab::ResponseBody)
                }
                Ok("sse") => {
                    let sse_id = stores
                        .capture
                        .read(cx)
                        .0
                        .exchanges
                        .iter()
                        .find(|ex| is_sse_exchange(ex))
                        .map(|ex| ex.id);
                    (sse_id, InspectorTab::Frames)
                }
                Ok("jwt") => {
                    let jwt_id = stores
                        .capture
                        .read(cx)
                        .0
                        .exchanges
                        .iter()
                        .find(|ex| exchange_has_jwt(ex))
                        .map(|ex| ex.id);
                    (jwt_id, InspectorTab::Jwt)
                }
                Ok("graphql") | Ok("gql") => {
                    let gql_id = stores
                        .capture
                        .read(cx)
                        .0
                        .exchanges
                        .iter()
                        .find(|ex| parse_graphql_exchange(ex).is_some())
                        .map(|ex| ex.id);
                    (gql_id, InspectorTab::GraphQl)
                }
                Ok("ws") => {
                    let ws_id = stores
                        .capture
                        .read(cx)
                        .0
                        .exchanges
                        .iter()
                        .find(|ex| ex.stream_kind == StreamKind::WebSocket)
                        .map(|ex| ex.id);
                    (ws_id, InspectorTab::Frames)
                }
                _ => (None, InspectorTab::Headers),
            }
        } else {
            (None, InspectorTab::Headers)
        };
        let initial_body_search =
            is_mock && std::env::var("VELA_MOCK_CAPTURE_BODY_SEARCH").as_deref() == Ok("1");
        let initial_sse_llm_view = is_mock
            && matches!(
                std::env::var("VELA_MOCK_CAPTURE_FRAMES_MODE").as_deref(),
                Ok("transcript") | Ok("llm")
            );
        let mut view = Self {
            stores,
            show_capture_toggle,
            tab: initial_tab,
            split_layout: initial_layout,
            inspector_tab: initial_inspector_tab,
            action_filter: ActionFilter::All,
            sort: CaptureSort::default(),
            regex_filter: false,
            body_search_enabled: initial_body_search,
            sse_llm_view: initial_sse_llm_view,
            expanded_frame_seq: None,
            show_rewrite_diff: false,
            selected_id: initial_selected_id,
            diff_target_id: None,
            url_expanded: false,
            privacy_mode: false,
            json_tree_mode: true,
            collapsed_json: HashSet::new(),
            list_focus: cx.focus_handle(),
            list_scroll: ScrollHandle::new(),
            client_mode: initial_client_mode,
            client_http_method: "POST".into(),
            client_response_tab: ClientResponseTab::Body,
            client_response: initial_client_response,
            client_sending: false,
            grpc_methods: Vec::new(),
            grpc_methods_loaded: false,
            loading_grpc_methods: false,
            bp_break_request: true,
            bp_break_response: false,
            loaded_bp_id: None,
            inputs: None,
            exporting: false,
            session_busy: false,
            replaying: false,
            composing: false,
            installing_ca: false,
            installing_sim_ca: false,
            loading_simulators: false,
            simulators_loaded: false,
            simulators: Vec::new(),
            _subscriptions: subscriptions,
        };
        if initial_tab == CaptureTab::Client {
            view.refresh_grpc_methods(cx);
        }
        view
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
            let client_url = make(cx);
            let grpc_endpoint = make(cx);
            let grpc_method = make(cx);
            let bp_pattern = make(cx);
            let bp_method = make(cx);
            let bp_edit_status = make(cx);
            let bp_edit_url = make(cx);
            let listen_port = make(cx);
            let mitm_host = make(cx);
            let throttle_ip = make(cx);
            let mut make_editor = |cx: &mut Context<Self>, lang: Option<&str>| {
                let entity = cx.new(|cx| {
                    let st = EditorState::new(window, cx);
                    if let Some(l) = lang {
                        st.language(l)
                    } else {
                        st
                    }
                });
                self._subscriptions
                    .push(cx.subscribe(&entity, |_, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            cx.notify();
                        }
                    }));
                entity
            };
            let compose_headers = make_editor(cx, None);
            let compose_body = make_editor(cx, Some("json"));
            let client_headers = make_editor(cx, None);
            let client_body = make_editor(cx, Some("json"));
            let grpc_metadata = make_editor(cx, None);
            let grpc_body = make_editor(cx, Some("json"));
            let bp_edit_headers = cx.new(|cx| EditorState::new(window, cx));
            let bp_edit_body = cx.new(|cx| EditorState::new(window, cx));
            client_url.update(cx, |s, cx| {
                s.set_value("https://api.example.test/graphql", window, cx)
            });
            client_headers.update(cx, |s, cx| {
                s.set_value(
                    "Content-Type: application/json\nAccept: application/json",
                    window,
                    cx,
                )
            });
            client_body.update(cx, |s, cx| {
                s.set_value(
                    "{\n  \"operationName\": \"GetOrderList\",\n  \"variables\": {\n    \"limit\": 5\n  }\n}",
                    window,
                    cx,
                )
            });
            grpc_endpoint.update(cx, |s, cx| {
                s.set_value("https://rpc.example.test:443", window, cx)
            });
            grpc_method.update(cx, |s, cx| {
                s.set_value("user.v1.UserService/GetProfile", window, cx)
            });
            grpc_metadata.update(cx, |s, cx| s.set_value("x-canary: 1", window, cx));
            grpc_body.update(cx, |s, cx| {
                s.set_value(
                    "{\n  \"userId\": \"u_9842\",\n  \"includeRoles\": true\n}",
                    window,
                    cx,
                )
            });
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
                client_url,
                client_headers,
                client_body,
                grpc_endpoint,
                grpc_method,
                grpc_metadata,
                grpc_body,
                bp_pattern,
                bp_method,
                bp_edit_status,
                bp_edit_url,
                bp_edit_headers,
                bp_edit_body,
                listen_port,
                mitm_host,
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
            s.set_placeholder(t(locale, Text::FilterCaptureDslPlaceholder), window, cx)
        });
        inputs.body_search.update(cx, |s, cx| {
            s.set_placeholder(t(locale, Text::SearchBodyPlaceholder), window, cx)
        });
        inputs.mitm_host.update(cx, |s, cx| {
            s.set_placeholder(t(locale, Text::MitmHostPlaceholder), window, cx)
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
        inputs.client_url.update(cx, |s, cx| {
            s.set_placeholder("https://api.example.com/v1/...", window, cx)
        });
        inputs.client_headers.update(cx, |s, cx| {
            s.set_placeholder("Content-Type: application/json", window, cx)
        });
        inputs.client_body.update(cx, |s, cx| {
            s.set_placeholder(r#"{"key":"value"}"#, window, cx)
        });
        inputs.grpc_endpoint.update(cx, |s, cx| {
            s.set_placeholder(t(locale, Text::GrpcEndpointPlaceholder), window, cx)
        });
        inputs.grpc_method.update(cx, |s, cx| {
            s.set_placeholder(t(locale, Text::GrpcMethodPlaceholder), window, cx)
        });
        inputs.grpc_metadata.update(cx, |s, cx| {
            s.set_placeholder("authorization: Bearer <token>", window, cx)
        });
        inputs.grpc_body.update(cx, |s, cx| {
            s.set_placeholder(r#"{"userId":"u_1024"}"#, window, cx)
        });
        inputs
            .bp_pattern
            .update(cx, |s, cx| s.set_placeholder("*/v1/checkout*", window, cx));
        inputs.bp_method.update(cx, |s, cx| {
            s.set_placeholder("Method (optional)", window, cx)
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
                if let Some(outcome) = result {
                    match outcome {
                        Ok(msg) => view.stores.push_success_toast(msg, cx),
                        Err(err) => view.stores.push_error_toast(err, cx),
                    }
                    view.tab = CaptureTab::Requests;
                    cx.notify();
                }
            });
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
                    view.stores.push_error_toast(err.to_string(), cx);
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
                if let Some(outcome) = result {
                    match outcome {
                        Ok(msg) => view.stores.push_success_toast(msg, cx),
                        Err(err) => view.stores.push_error_toast(err, cx),
                    }
                }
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
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = runtime.replay_capture(exchange).await;
            let _ = view.update(cx, |view, cx| {
                view.replaying = false;
                match result {
                    Ok(replayed) => {
                        view.selected_id = Some(replayed.id);
                        view.stores.push_success_toast(
                            format!(
                                "Replayed -> HTTP {} ({} ms)",
                                replayed.status.unwrap_or(0),
                                replayed.elapsed_ms
                            ),
                            cx,
                        );
                    }
                    Err(err) => {
                        view.stores.push_error_toast(err.to_string(), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_yaml_rule_from_exchange(
        &mut self,
        exchange: &CapturedExchange,
        cx: &mut Context<Self>,
    ) {
        let yaml = vela_runtime::exchange_to_yaml_pack(exchange);
        self.stores.open_yaml_draft(yaml, cx);
    }

    fn save_filter_as_yaml_rule(&mut self, query: String, cx: &mut Context<Self>) {
        let yaml =
            vela_runtime::filter_bar_to_yaml_pack(&query, self.regex_filter, "capture-filter-pack");
        self.stores.open_yaml_draft(yaml, cx);
    }

    fn install_mac_ca(&mut self, cx: &mut Context<Self>) {
        if self.installing_ca {
            return;
        }
        let runtime = self.stores.runtime.clone();
        self.installing_ca = true;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = runtime.install_mac_ca().await;
            let _ = view.update(cx, |view, cx| {
                view.installing_ca = false;
                match result {
                    Ok(msg) => view.stores.push_success_toast(msg, cx),
                    Err(err) => view.stores.push_error_toast(err.to_string(), cx),
                }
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
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = runtime.install_simulator_ca(udid).await;
            let _ = view.update(cx, |view, cx| {
                view.installing_sim_ca = false;
                match result {
                    Ok(msg) => view.stores.push_success_toast(msg, cx),
                    Err(err) => view.stores.push_error_toast(err.to_string(), cx),
                }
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
                        view.stores.push_success_toast(
                            format!(
                                "Sent -> HTTP {} ({} ms)",
                                composed.status.unwrap_or(0),
                                composed.elapsed_ms
                            ),
                            cx,
                        );
                    }
                    Err(err) => {
                        view.stores.push_error_toast(err.to_string(), cx);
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

    fn import_session(&mut self, cx: &mut Context<Self>) {
        if self.session_busy {
            return;
        }
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Select a .vela session archive to open".into()),
        });
        let runtime = self.stores.runtime.clone();
        self.session_busy = true;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = match prompt.await {
                Ok(Ok(Some(paths))) => match paths.into_iter().next() {
                    Some(path) => Some(
                        runtime
                            .import_session(path)
                            .await
                            .map(|n| format!("Opened .vela session ({n} exchanges)."))
                            .map_err(|e| e.to_string()),
                    ),
                    None => None,
                },
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(err)) => Some(Err(err.to_string())),
            };
            let _ = view.update(cx, |view, cx| {
                view.session_busy = false;
                if let Some(outcome) = result {
                    match outcome {
                        Ok(msg) => {
                            view.stores.push_success_toast(msg, cx);
                            view.tab = CaptureTab::Requests;
                        }
                        Err(err) => view.stores.push_error_toast(err, cx),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn export_session(&mut self, exchanges: Vec<CapturedExchange>, cx: &mut Context<Self>) {
        if self.session_busy || exchanges.is_empty() {
            return;
        }
        let target = cx.prompt_for_new_path(std::path::Path::new("."), Some("vela-session.vela"));
        let runtime = self.stores.runtime.clone();
        self.session_busy = true;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = match target.await {
                Ok(Ok(Some(path))) => Some(
                    runtime
                        .export_session(path, exchanges)
                        .await
                        .map(|()| "Saved .vela session archive.".to_owned())
                        .map_err(|e| e.to_string()),
                ),
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(err)) => Some(Err(err.to_string())),
            };
            let _ = view.update(cx, |view, cx| {
                view.session_busy = false;
                if let Some(outcome) = result {
                    match outcome {
                        Ok(msg) => view.stores.push_success_toast(msg, cx),
                        Err(err) => view.stores.push_error_toast(err, cx),
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_grpc_methods(&mut self, cx: &mut Context<Self>) {
        if self.loading_grpc_methods {
            return;
        }
        let runtime = self.stores.runtime.clone();
        self.loading_grpc_methods = true;
        self.grpc_methods_loaded = true;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let res = runtime.list_grpc_methods().await;
            let _ = view.update(cx, |view, cx| {
                view.loading_grpc_methods = false;
                if let Ok(methods) = res {
                    view.grpc_methods = methods;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_grpc_method_preset(
        &mut self,
        info: &ProtoMethodInfo,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(inputs) = &self.inputs {
            let full = format!("{}/{}", info.service, info.method);
            inputs
                .grpc_method
                .update(cx, |s, cx| s.set_value(full, window, cx));
            if !info.sample_request_json.trim().is_empty() {
                let sample = info.sample_request_json.clone();
                inputs
                    .grpc_body
                    .update(cx, |s, cx| s.set_value(sample, window, cx));
            }
        }
        cx.notify();
    }

    fn open_in_client(
        &mut self,
        exchange: &CapturedExchange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_grpc = exchange
            .protocol_tag
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case("grpc"))
            || extract_grpc_status(&[&exchange.response_headers, &exchange.response_trailers])
                .is_some()
            || exchange.request_headers.iter().any(|h| {
                h.name.eq_ignore_ascii_case("content-type")
                    && h.value.to_ascii_lowercase().contains("application/grpc")
            });

        if is_grpc {
            let req = GrpcClientRequest::from_exchange(exchange);
            if let Some(inputs) = &self.inputs {
                inputs
                    .grpc_endpoint
                    .update(cx, |s, cx| s.set_value(req.endpoint, window, cx));
                let method_path = if req.service.is_empty() {
                    req.method
                } else {
                    format!("{}/{}", req.service, req.method)
                };
                inputs
                    .grpc_method
                    .update(cx, |s, cx| s.set_value(method_path, window, cx));
                inputs.grpc_metadata.update(cx, |s, cx| {
                    s.set_value(format_headers_text(&req.headers), window, cx)
                });
                let body = exchange
                    .decoded_request_body
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(req.body_json);
                inputs
                    .grpc_body
                    .update(cx, |s, cx| s.set_value(body, window, cx));
            }
            self.client_mode = ClientMode::Grpc;
            if !self.grpc_methods_loaded {
                self.refresh_grpc_methods(cx);
            }
        } else {
            let req = ComposeRequest::from_exchange(exchange);
            self.client_http_method = req.method;
            if let Some(inputs) = &self.inputs {
                inputs
                    .client_url
                    .update(cx, |s, cx| s.set_value(req.url, window, cx));
                inputs.client_headers.update(cx, |s, cx| {
                    s.set_value(format_headers_text(&req.headers), window, cx)
                });
                inputs
                    .client_body
                    .update(cx, |s, cx| s.set_value(req.body, window, cx));
            }
            self.client_mode = ClientMode::Http;
        }
        self.client_response = Some(exchange.clone());
        self.client_response_tab = ClientResponseTab::Body;
        self.tab = CaptureTab::Client;
        cx.notify();
    }

    fn send_http_client(&mut self, cx: &mut Context<Self>) {
        if self.client_sending {
            return;
        }
        let Some(inputs) = &self.inputs else {
            return;
        };
        let method = if self.client_http_method.trim().is_empty() {
            "GET".to_owned()
        } else {
            self.client_http_method.trim().to_ascii_uppercase()
        };
        let url = inputs.client_url.read(cx).value().trim().to_owned();
        if url.is_empty() {
            return;
        }
        let headers = parse_headers_text(&inputs.client_headers.read(cx).value());
        let body = inputs.client_body.read(cx).value().to_string();
        let runtime = self.stores.runtime.clone();
        self.client_sending = true;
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
                view.client_sending = false;
                match result {
                    Ok(ex) => {
                        view.selected_id = Some(ex.id);
                        view.stores.push_success_toast(
                            format!("HTTP {} ({} ms)", ex.status.unwrap_or(0), ex.elapsed_ms),
                            cx,
                        );
                        view.client_response = Some(ex);
                    }
                    Err(err) => view.stores.push_error_toast(err.to_string(), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn send_grpc_client(&mut self, cx: &mut Context<Self>) {
        if self.client_sending {
            return;
        }
        let Some(inputs) = &self.inputs else {
            return;
        };
        let endpoint = inputs.grpc_endpoint.read(cx).value().trim().to_owned();
        let raw_method = inputs
            .grpc_method
            .read(cx)
            .value()
            .trim()
            .trim_start_matches('/')
            .to_owned();
        let Some((service, method)) = raw_method.split_once('/') else {
            self.stores
                .push_error_toast("Enter gRPC method as `package.Service/Method`.", cx);
            return;
        };
        if endpoint.is_empty() || service.trim().is_empty() || method.trim().is_empty() {
            return;
        }
        let headers = parse_headers_text(&inputs.grpc_metadata.read(cx).value());
        let body_json = inputs.grpc_body.read(cx).value().to_string();
        let req = GrpcClientRequest {
            endpoint,
            service: service.trim().to_owned(),
            method: method.trim().to_owned(),
            headers,
            body_json,
            timeout_ms: Some(15_000),
        };
        let runtime = self.stores.runtime.clone();
        self.client_sending = true;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = runtime.invoke_grpc_client(req).await;
            let _ = view.update(cx, |view, cx| {
                view.client_sending = false;
                match result {
                    Ok(ex) => {
                        view.selected_id = Some(ex.id);
                        let grpc_label =
                            extract_grpc_status(&[&ex.response_headers, &ex.response_trailers])
                                .map(|g| format!("gRPC {} {}", g.code, g.name))
                                .unwrap_or_else(|| format!("HTTP {}", ex.status.unwrap_or(0)));
                        view.stores
                            .push_success_toast(format!("{grpc_label} ({} ms)", ex.elapsed_ms), cx);
                        view.client_response = Some(ex);
                    }
                    Err(err) => view.stores.push_error_toast(err.to_string(), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn add_host_to_mitm(&self, host: String, cfg: CaptureConfig, cx: &mut App) {
        let host = host.trim().to_owned();
        if host.is_empty() {
            return;
        }
        let mut next_cfg = cfg;
        let already_present = next_cfg
            .mitm_hosts
            .iter()
            .any(|h| h.eq_ignore_ascii_case(&host));
        if !already_present {
            next_cfg.mitm_hosts.push(host.clone());
        }
        next_cfg.mitm_enabled = true;
        self.stores.update_capture_config(next_cfg, cx);
        self.stores.push_success_toast(
            if already_present {
                format!("MITM enabled for {host}.")
            } else {
                format!("Added {host} to MITM allowlist.")
            },
            cx,
        );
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
        let exchanges_for_session = snap.exchanges.clone();
        let weak_import = cx.weak_entity();
        let weak_export = cx.weak_entity();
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
                        if tab == CaptureTab::Client && !view.grpc_methods_loaded {
                            view.refresh_grpc_methods(cx);
                        }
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
        let top_bar = column().gap_1p5().flex_none().w_full().child(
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
                                                stores_enable.update_capture_config(next_cfg, cx);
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
                                        .child(div().size(px(6.)).rounded_full().bg(theme.success))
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
                        .when(self.tab == CaptureTab::Requests, |r| {
                            let (bottom_lbl, side_lbl) = match locale {
                                Locale::ZhCn => ("上下", "左右"),
                                Locale::En => ("Bottom", "Side"),
                            };
                            r.child(
                                segment_group(cx)
                                    .child(
                                        segment_tab(
                                            "capture-layout-bottom",
                                            bottom_lbl,
                                            self.split_layout == SplitLayout::Bottom,
                                            cx,
                                        )
                                        .on_click(
                                            cx.listener(|view, _, _, cx| {
                                                view.split_layout = SplitLayout::Bottom;
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(
                                        segment_tab(
                                            "capture-layout-side",
                                            side_lbl,
                                            self.split_layout == SplitLayout::Side,
                                            cx,
                                        )
                                        .on_click(
                                            cx.listener(|view, _, _, cx| {
                                                view.split_layout = SplitLayout::Side;
                                                cx.notify();
                                            }),
                                        ),
                                    ),
                            )
                        })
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
                                    Button::new("capture-import-menu")
                                        .small()
                                        .ghost()
                                        .h(height::CONTROL_SM)
                                        .rounded(radius::CONTROL)
                                        .text_size(text::COMPACT)
                                        .icon(IconName::Download)
                                        .label(t(locale, Text::Import))
                                        .disabled(self.session_busy)
                                        .dropdown_menu(move |menu, _, _| {
                                            let w_sess = weak_import.clone();
                                            let w_har = weak_import.clone();
                                            menu.item(
                                                PopupMenuItem::new(t(
                                                    locale,
                                                    Text::OpenSessionAction,
                                                ))
                                                .on_click(move |_, _, cx| {
                                                    let _ = w_sess.update(cx, |v, cx| {
                                                        v.import_session(cx);
                                                    });
                                                }),
                                            )
                                            .item(
                                                PopupMenuItem::new(t(
                                                    locale,
                                                    Text::ImportHarAction,
                                                ))
                                                .on_click(move |_, _, cx| {
                                                    let _ = w_har.update(cx, |v, cx| {
                                                        v.import_har(cx);
                                                    });
                                                }),
                                            )
                                        }),
                                )
                                .child(
                                    Button::new("capture-export-menu")
                                        .small()
                                        .ghost()
                                        .h(height::CONTROL_SM)
                                        .rounded(radius::CONTROL)
                                        .text_size(text::COMPACT)
                                        .icon(IconName::Upload)
                                        .label(t(locale, Text::ExportProfile))
                                        .disabled(
                                            self.exporting
                                                || self.session_busy
                                                || snap.exchanges.is_empty(),
                                        )
                                        .dropdown_menu(move |menu, _, _| {
                                            let ex_sess = exchanges_for_session.clone();
                                            let ex_har = exchanges_for_har.clone();
                                            let w_sess = weak_export.clone();
                                            let w_har = weak_export.clone();
                                            menu.item(
                                                PopupMenuItem::new(t(
                                                    locale,
                                                    Text::SaveSessionAction,
                                                ))
                                                .on_click(move |_, _, cx| {
                                                    let _ = w_sess.update(cx, |v, cx| {
                                                        v.export_session(ex_sess.clone(), cx);
                                                    });
                                                }),
                                            )
                                            .item(
                                                PopupMenuItem::new(t(locale, Text::ExportHar))
                                                    .on_click(move |_, _, cx| {
                                                        let _ = w_har.update(cx, |v, cx| {
                                                            v.export_har(ex_har.clone(), cx);
                                                        });
                                                    }),
                                            )
                                        }),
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
        );

        let body: AnyElement = match self.tab {
            CaptureTab::Requests => self
                .render_requests(&snap, locale, window, cx)
                .into_any_element(),
            CaptureTab::Client => self.render_client(locale, window, cx).into_any_element(),
            CaptureTab::Breakpoints => self
                .render_breakpoints(&snap, locale, window, cx)
                .into_any_element(),
            CaptureTab::MobileCa => self.render_mobile_ca(&snap, locale, cx).into_any_element(),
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
        let raw_query = search_input
            .as_ref()
            .map(|input| input.read(cx).value().trim().to_owned())
            .unwrap_or_default();

        let mut filter_error: Option<String> = None;
        let mut filtered: Vec<&CapturedExchange> = snap
            .exchanges
            .iter()
            .filter(|ex| self.action_filter.matches(ex))
            .filter(|ex| {
                if raw_query.is_empty() {
                    return true;
                }
                match matches_capture_search(
                    ex,
                    &raw_query,
                    self.regex_filter,
                    self.body_search_enabled,
                ) {
                    Ok(matched) => matched,
                    Err(err) => {
                        if filter_error.is_none() {
                            filter_error = Some(err);
                        }
                        false
                    }
                }
            })
            .collect();
        sort_exchanges(&mut filtered, self.sort);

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

        let is_bottom = self.split_layout == SplitLayout::Bottom;
        let query_for_rule = raw_query.clone();
        let can_save_as_rule = !raw_query.is_empty() && filter_error.is_none();
        let save_rule_label = match locale {
            Locale::ZhCn => "存为规则",
            Locale::En => "Save as Rule",
        };
        let search_row = search_input.map(|input| {
            row()
                .when(is_bottom, |r| r.flex_1().min_w(px(260.)))
                .when(!is_bottom, |r| r.w_full())
                .gap_1p5()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&input).small().cleanable(true)),
                )
                .child(
                    Button::new("capture-regex-toggle")
                        .small()
                        .when(self.regex_filter, |b| b.primary())
                        .when(!self.regex_filter, |b| b.outline())
                        .rounded(radius::CONTROL)
                        .label(".*")
                        .tooltip(t(locale, Text::RegexFilterTooltip))
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.regex_filter = !view.regex_filter;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("capture-body-search-toggle")
                        .small()
                        .when(self.body_search_enabled, |b| b.primary())
                        .when(!self.body_search_enabled, |b| b.outline())
                        .rounded(radius::CONTROL)
                        .label(t(locale, Text::BodySearchToggle))
                        .tooltip(t(locale, Text::BodySearchTooltip))
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.body_search_enabled = !view.body_search_enabled;
                            cx.notify();
                        })),
                )
                .when(can_save_as_rule, |r| {
                    r.child(
                        Button::new("capture-save-as-rule")
                            .small()
                            .outline()
                            .rounded(radius::CONTROL)
                            .icon(IconName::Plus)
                            .label(save_rule_label)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.save_filter_as_yaml_rule(query_for_rule.clone(), cx);
                            })),
                    )
                })
        });

        let left_toolbar = if is_bottom {
            column()
                .flex_none()
                .w_full()
                .px_3p5()
                .py_2()
                .gap_1p5()
                .border_b_1()
                .border_color(theme.border)
                .child(
                    row()
                        .w_full()
                        .flex_wrap()
                        .items_center()
                        .gap_2p5()
                        .when_some(search_row, |r, el| r.child(el))
                        .child(filter_pills),
                )
                .when_some(filter_error, |col, err| col.child(error_text(err, cx)))
        } else {
            column()
                .flex_none()
                .w_full()
                .px_3p5()
                .py_2p5()
                .gap_2()
                .border_b_1()
                .border_color(theme.border)
                .when_some(search_row, |col, el| col.child(el))
                .when_some(filter_error, |col, err| col.child(error_text(err, cx)))
                .child(filter_pills)
        };

        let current_sort = self.sort;
        let table_header =
            if is_bottom {
                Some(
                    row()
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
                                .id("capture-sort-status")
                                .w(px(56.))
                                .flex_none()
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .when(current_sort.column == CaptureSortColumn::Status, |d| {
                                    d.text_color(theme.primary)
                                })
                                .hover(|s| s.text_color(theme.foreground))
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.sort.toggle(CaptureSortColumn::Status);
                                    cx.notify();
                                }))
                                .child(format!(
                                    "{}{}",
                                    t(locale, Text::StatusLabel),
                                    current_sort.indicator(CaptureSortColumn::Status)
                                )),
                        )
                        .child(
                            div()
                                .w(px(62.))
                                .flex_none()
                                .whitespace_nowrap()
                                .child(t(locale, Text::MethodColumn)),
                        )
                        .child(div().w(px(76.)).flex_none().whitespace_nowrap().child(
                            match locale {
                                Locale::ZhCn => "协议",
                                Locale::En => "Protocol",
                            },
                        ))
                        .child(
                            div()
                                .id("capture-sort-url")
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .when(current_sort.column == CaptureSortColumn::Url, |d| {
                                    d.text_color(theme.primary)
                                })
                                .hover(|s| s.text_color(theme.foreground))
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.sort.toggle(CaptureSortColumn::Url);
                                    cx.notify();
                                }))
                                .child(format!(
                                    "{}{}",
                                    t(locale, Text::HostPathColumn),
                                    current_sort.indicator(CaptureSortColumn::Url)
                                )),
                        )
                        .child(div().w(px(110.)).flex_none().whitespace_nowrap().child(
                            match locale {
                                Locale::ZhCn => "进程",
                                Locale::En => "Process",
                            },
                        ))
                        .child(
                            div()
                                .id("capture-sort-size")
                                .w(px(74.))
                                .flex_none()
                                .text_right()
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .when(current_sort.column == CaptureSortColumn::Size, |d| {
                                    d.text_color(theme.primary)
                                })
                                .hover(|s| s.text_color(theme.foreground))
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.sort.toggle(CaptureSortColumn::Size);
                                    cx.notify();
                                }))
                                .child(format!(
                                    "{}{}",
                                    match locale {
                                        Locale::ZhCn => "大小",
                                        Locale::En => "Size",
                                    },
                                    current_sort.indicator(CaptureSortColumn::Size)
                                )),
                        )
                        .child(
                            div()
                                .id("capture-sort-duration")
                                .w(px(76.))
                                .flex_none()
                                .text_right()
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .when(current_sort.column == CaptureSortColumn::Duration, |d| {
                                    d.text_color(theme.primary)
                                })
                                .hover(|s| s.text_color(theme.foreground))
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.sort.toggle(CaptureSortColumn::Duration);
                                    cx.notify();
                                }))
                                .child(format!(
                                    "{}{}",
                                    t(locale, Text::TimeColumn),
                                    current_sort.indicator(CaptureSortColumn::Duration)
                                )),
                        ),
                )
            } else {
                None
            };

        let filtered_ids: Vec<u64> = filtered.iter().map(|ex| ex.id).collect();
        let nav_ids = filtered_ids.clone();
        let mut rows_col = column()
            .id("capture-exchange-list")
            .track_focus(&self.list_focus)
            .track_scroll(&self.list_scroll)
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _, cx| {
                let mods = &event.keystroke.modifiers;
                if mods.platform || mods.control || mods.alt {
                    return;
                }
                let delta = match event.keystroke.key.as_str() {
                    "up" => -1,
                    "down" => 1,
                    _ => return,
                };
                if let Some((idx, next_id)) = step_selection(&nav_ids, selected_id, delta) {
                    view.selected_id = Some(next_id);
                    view.expanded_frame_seq = None;
                    view.list_scroll.scroll_to_item(idx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .gap_0()
            .flex_1()
            .w_full()
            .min_h_0()
            .overflow_y_scroll();

        let plugins_snap = self.stores.settings.read(cx).snapshot.plugins.clone();
        let sse_plugin_enabled = plugins_snap.is_enabled(PLUGIN_SSE);
        let jwt_plugin_enabled = plugins_snap.is_enabled(PLUGIN_JWT);
        let graphql_plugin_enabled = plugins_snap.is_enabled(PLUGIN_GRAPHQL);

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
                let url_display = if self.privacy_mode {
                    redact_url(&format!("{}{}", ex.host, ex.path))
                } else {
                    format!("{}{}", ex.host, ex.path)
                };
                let size_text = bytes(ex.response_bytes as u64);
                let row_is_sse = is_sse_exchange(ex);
                let row_is_ws = ex.stream_kind == StreamKind::WebSocket;
                let gql_op = if graphql_plugin_enabled {
                    parse_graphql_exchange(ex)
                        .and_then(|g| g.operation_name)
                        .or_else(|| ex.graphql_operation())
                } else {
                    None
                };
                let has_jwt = jwt_plugin_enabled && exchange_has_jwt(ex);
                let ext_badge = external_plugin_badge(ex);
                let (proto_label, proto_color, proto_tinted): (String, Hsla, bool) =
                    if let Some(proto) = ex.protocol_tag.as_deref() {
                        (proto.to_owned(), theme.chart_2, true)
                    } else if row_is_ws {
                        ("WS".to_owned(), theme.primary, true)
                    } else if row_is_sse && sse_plugin_enabled {
                        ("SSE".to_owned(), theme.primary, true)
                    } else if graphql_plugin_enabled
                        && (gql_op.is_some() || parse_graphql_exchange(ex).is_some())
                    {
                        ("GraphQL".to_owned(), theme.warning, true)
                    } else if ex.method.eq_ignore_ascii_case("CONNECT")
                        || ex.action == CaptureAction::Tunnel
                    {
                        ("TLS".to_owned(), theme.muted_foreground, false)
                    } else if ex.url.starts_with("https://") {
                        ("HTTPS".to_owned(), theme.muted_foreground, false)
                    } else {
                        ("HTTP".to_owned(), theme.muted_foreground, false)
                    };

                let row_el = if is_bottom {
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
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.selected_id = Some(ex_id);
                            view.expanded_frame_seq = None;
                            window.focus(&view.list_focus, cx);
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
                                    .w(px(56.))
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
                                        .w(px(76.))
                                        .flex_none()
                                        .items_center()
                                        .overflow_hidden()
                                        .child(if proto_tinted {
                                            div()
                                                .flex_none()
                                                .px_1p5()
                                                .py(px(1.))
                                                .rounded(radius::BADGE)
                                                .bg(proto_color.opacity(0.16))
                                                .text_size(text::BADGE)
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(proto_color)
                                                .whitespace_nowrap()
                                                .child(proto_label.clone())
                                        } else {
                                            data_text(proto_label.clone(), cx)
                                                .flex_none()
                                                .text_size(text::CAPTION)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(proto_color)
                                                .whitespace_nowrap()
                                        }),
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
                                            data_text(url_display, cx)
                                                .flex_1()
                                                .min_w_0()
                                                .whitespace_nowrap()
                                                .truncate()
                                                .text_size(text::COMPACT)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme.foreground),
                                        )
                                        .when_some(gql_op.clone(), |r, op| {
                                            r.child(
                                                div()
                                                    .flex_none()
                                                    .px_1p5()
                                                    .py(px(1.))
                                                    .rounded(radius::BADGE)
                                                    .bg(theme.warning.opacity(0.14))
                                                    .text_size(text::BADGE)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme.warning)
                                                    .child(format!("GQL {op}")),
                                            )
                                        })
                                        .when(has_jwt, |r| {
                                            r.child(
                                                div()
                                                    .flex_none()
                                                    .px_1p5()
                                                    .py(px(1.))
                                                    .rounded(radius::BADGE)
                                                    .bg(theme.chart_1.opacity(0.16))
                                                    .text_size(text::BADGE)
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme.chart_1)
                                                    .child("JWT"),
                                            )
                                        })
                                        .when_some(ext_badge.clone(), |r, badge| {
                                            r.child(
                                                div()
                                                    .flex_none()
                                                    .px_1p5()
                                                    .py(px(1.))
                                                    .rounded(radius::BADGE)
                                                    .bg(theme.chart_3.opacity(0.16))
                                                    .text_size(text::BADGE)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme.chart_3)
                                                    .child(badge),
                                            )
                                        })
                                        .when(!ex.matched_rules.is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .flex_none()
                                                    .px_1()
                                                    .py(px(1.))
                                                    .rounded(radius::BADGE)
                                                    .bg(theme.chart_4.opacity(0.16))
                                                    .text_size(text::BADGE)
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme.chart_4)
                                                    .child(format!("⚡{}", ex.matched_rules.len())),
                                            )
                                        }),
                                )
                                .child(div().w(px(110.)).flex_none().overflow_hidden().child(
                                    if let Some(proc_name) = ex.client_process.clone() {
                                        div()
                                            .max_w_full()
                                            .px_1p5()
                                            .py(px(1.))
                                            .rounded(radius::BADGE)
                                            .bg(theme.muted)
                                            .text_size(text::BADGE)
                                            .text_color(theme.muted_foreground)
                                            .whitespace_nowrap()
                                            .truncate()
                                            .child(proc_name)
                                    } else {
                                        div()
                                            .text_size(text::CAPTION)
                                            .text_color(theme.muted_foreground.opacity(0.55))
                                            .child("—")
                                    },
                                ))
                                .child(
                                    data_text(size_text, cx)
                                        .w(px(74.))
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .text_right()
                                        .text_size(text::CAPTION)
                                        .text_color(theme.muted_foreground),
                                )
                                .child(
                                    data_text(format!("{} ms", ex.elapsed_ms), cx)
                                        .w(px(76.))
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .text_right()
                                        .text_size(text::COMPACT)
                                        .text_color(theme.muted_foreground),
                                ),
                        )
                } else {
                    // Spacious 2-line request card for Side-by-Side mode so URLs never get crushed by pills
                    row()
                        .id(("capture-row", ex.id))
                        .w_full()
                        .h(px(54.))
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
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.selected_id = Some(ex_id);
                            view.expanded_frame_seq = None;
                            window.focus(&view.list_focus, cx);
                            cx.notify();
                        }))
                        .child(div().w(px(3.)).flex_none().bg(if is_selected {
                            theme.primary
                        } else {
                            theme.transparent
                        }))
                        .child(
                            column()
                                .flex_1()
                                .min_w_0()
                                .justify_center()
                                .pl_3()
                                .pr_3()
                                .gap_1()
                                .overflow_hidden()
                                .child(
                                    row()
                                        .w_full()
                                        .min_w_0()
                                        .gap_1p5()
                                        .items_center()
                                        .child(
                                            div()
                                                .size(px(6.))
                                                .flex_none()
                                                .rounded_full()
                                                .bg(action_dot_color),
                                        )
                                        .child(
                                            data_text(ex.method.clone(), cx)
                                                .flex_none()
                                                .text_size(text::CAPTION)
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(method_color),
                                        )
                                        .child(
                                            data_text(url_display, cx)
                                                .flex_1()
                                                .min_w_0()
                                                .whitespace_nowrap()
                                                .truncate()
                                                .text_size(text::COMPACT)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme.foreground),
                                        )
                                        .child(
                                            data_text(
                                                ex.status
                                                    .map(|c| c.to_string())
                                                    .unwrap_or_else(|| "—".into()),
                                                cx,
                                            )
                                            .flex_none()
                                            .text_size(text::CAPTION)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(status_color),
                                        ),
                                )
                                .child(
                                    row()
                                        .w_full()
                                        .min_w_0()
                                        .justify_between()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            row()
                                                .flex_1()
                                                .min_w_0()
                                                .gap_1()
                                                .items_center()
                                                .overflow_hidden()
                                                .when(
                                                    row_is_ws || (row_is_sse && sse_plugin_enabled),
                                                    |r| {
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
                                                                .child(if row_is_ws {
                                                                    "WS"
                                                                } else {
                                                                    "SSE"
                                                                }),
                                                        )
                                                    },
                                                )
                                                .when_some(gql_op.clone(), |r, op| {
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
                                                .when(has_jwt, |r| {
                                                    r.child(
                                                        div()
                                                            .flex_none()
                                                            .px_1()
                                                            .py(px(1.))
                                                            .rounded(radius::BADGE)
                                                            .bg(theme.chart_1.opacity(0.16))
                                                            .text_size(text::BADGE)
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(theme.chart_1)
                                                            .child("JWT"),
                                                    )
                                                })
                                                .when_some(ext_badge.clone(), |r, badge| {
                                                    r.child(
                                                        div()
                                                            .flex_none()
                                                            .px_1()
                                                            .py(px(1.))
                                                            .rounded(radius::BADGE)
                                                            .bg(theme.chart_3.opacity(0.16))
                                                            .text_size(text::BADGE)
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(theme.chart_3)
                                                            .child(badge),
                                                    )
                                                })
                                                .when_some(ex.protocol_tag.clone(), |r, proto| {
                                                    r.child(
                                                        div()
                                                            .flex_none()
                                                            .px_1()
                                                            .py(px(1.))
                                                            .rounded(radius::BADGE)
                                                            .bg(theme.chart_2.opacity(0.18))
                                                            .text_size(text::BADGE)
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(theme.chart_2)
                                                            .child(proto),
                                                    )
                                                })
                                                .when(!ex.matched_rules.is_empty(), |r| {
                                                    r.child(
                                                        div()
                                                            .flex_none()
                                                            .px_1()
                                                            .py(px(1.))
                                                            .rounded(radius::BADGE)
                                                            .bg(theme.chart_4.opacity(0.18))
                                                            .text_size(text::BADGE)
                                                            .font_weight(FontWeight::BOLD)
                                                            .text_color(theme.chart_4)
                                                            .child(format!(
                                                                "⚡{}",
                                                                ex.matched_rules.len()
                                                            )),
                                                    )
                                                })
                                                .when_some(
                                                    ex.client_process.clone(),
                                                    |r, proc_name| {
                                                        r.child(
                                                            div()
                                                                .text_size(text::BADGE)
                                                                .text_color(theme.muted_foreground)
                                                                .truncate()
                                                                .child(proc_name),
                                                        )
                                                    },
                                                ),
                                        )
                                        .child(
                                            data_text(
                                                format!("{size_text} · {} ms", ex.elapsed_ms),
                                                cx,
                                            )
                                            .flex_none()
                                            .text_size(text::BADGE)
                                            .text_color(theme.muted_foreground),
                                        ),
                                ),
                        )
                };

                let ex_ctx = (*ex).clone();
                let cfg_ctx = snap.config.clone();
                let weak_ctx = cx.weak_entity();
                let replaying_ctx = self.replaying;
                let row_with_menu = row_el.context_menu(move |menu, _, _| {
                    let host = ex_ctx.host.clone();
                    let can_mitm = !host.trim().is_empty();
                    let can_replay =
                        !ex_ctx.method.eq_ignore_ascii_case("CONNECT") && !replaying_ctx;
                    let ex_client = ex_ctx.clone();
                    let w_client = weak_ctx.clone();
                    let cfg_m = cfg_ctx.clone();
                    let w_mitm = weak_ctx.clone();
                    let ex_yaml = ex_ctx.clone();
                    let w_yaml = weak_ctx.clone();
                    let ex_replay = ex_ctx.clone();
                    let w_replay = weak_ctx.clone();
                    let url_c = ex_ctx.url.clone();
                    let w_url = weak_ctx.clone();
                    let curl_c = ex_ctx.to_curl();
                    let w_curl = weak_ctx.clone();

                    menu.item(
                        PopupMenuItem::new(t(locale, Text::OpenInClient))
                            .disabled(ex_ctx.method.eq_ignore_ascii_case("CONNECT"))
                            .on_click(move |_, window, cx| {
                                let _ = w_client.update(cx, |v, cx| {
                                    v.open_in_client(&ex_client, window, cx);
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new(t(locale, Text::AddToMitm))
                            .disabled(!can_mitm)
                            .on_click(move |_, _, cx| {
                                let _ = w_mitm.update(cx, |v, cx| {
                                    v.add_host_to_mitm(host.clone(), cfg_m.clone(), cx);
                                });
                            }),
                    )
                    .item(
                        PopupMenuItem::new(t(locale, Text::CreateYamlRewrite)).on_click(
                            move |_, _, cx| {
                                let _ = w_yaml.update(cx, |v, cx| {
                                    v.selected_id = Some(ex_yaml.id);
                                    v.open_yaml_rule_from_exchange(&ex_yaml, cx);
                                });
                            },
                        ),
                    )
                    .item(
                        PopupMenuItem::new(t(locale, Text::ReplayAction))
                            .disabled(!can_replay)
                            .on_click(move |_, _, cx| {
                                let _ = w_replay.update(cx, |v, cx| {
                                    v.selected_id = Some(ex_replay.id);
                                    v.replay_exchange(ex_replay.clone(), cx);
                                });
                            }),
                    )
                    .separator()
                    .item(PopupMenuItem::new(t(locale, Text::CopyUrlAction)).on_click(
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(url_c.clone()));
                            let _ = w_url.update(cx, |v, cx| {
                                v.stores.push_success_toast("Copied URL.", cx);
                            });
                        },
                    ))
                    .item(
                        PopupMenuItem::new(t(locale, Text::CopyAsCurlAction)).on_click(
                            move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(curl_c.clone()));
                                let _ = w_curl.update(cx, |v, cx| {
                                    v.stores.push_success_toast("Copied as cURL.", cx);
                                });
                            },
                        ),
                    )
                });

                rows_col = rows_col.child(row_with_menu);
            }
        }

        let list_pane = column()
            .gap_0()
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(left_toolbar)
            .when_some(table_header, |col, hdr| col.child(hdr))
            .child(rows_col);

        // Inspector pane: Pinned Header + Subtabs + Scrollable Body
        let inspector_pane = if let Some(ex) = selected {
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

        let split: AnyElement = if is_bottom {
            let max_top = (window.viewport_size().height * 0.56).clamp(px(260.), px(480.));
            v_resizable("capture-requests-vsplit")
                .child(
                    resizable_panel()
                        .size(px(250.))
                        .size_range(px(150.)..max_top)
                        .child(list_pane),
                )
                .child(
                    resizable_panel()
                        .size_range(px(220.)..Pixels::MAX)
                        .child(inspector_pane),
                )
                .into_any_element()
        } else {
            let max_left = (window.viewport_size().width * 0.52).clamp(px(360.), px(580.));
            h_resizable("capture-requests-hsplit")
                .child(
                    resizable_panel()
                        .size(px(420.))
                        .size_range(px(300.)..max_left)
                        .child(list_pane),
                )
                .child(
                    resizable_panel()
                        .size_range(px(420.)..Pixels::MAX)
                        .child(inspector_pane),
                )
                .into_any_element()
        };

        card(cx)
            .p_0()
            .gap_0()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .child(split)
    }

    fn render_client(&mut self, locale: Locale, window: &Window, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let is_zh = matches!(locale, Locale::ZhCn);
        let dark = theme.mode.is_dark();
        let badge_alpha = if dark { 0.22 } else { 0.14 };
        let Some(inputs) = &self.inputs else {
            return card(cx).size_full();
        };
        let client_url = inputs.client_url.clone();
        let client_headers = inputs.client_headers.clone();
        let client_body = inputs.client_body.clone();
        let grpc_endpoint = inputs.grpc_endpoint.clone();
        let grpc_method = inputs.grpc_method.clone();
        let grpc_metadata = inputs.grpc_metadata.clone();
        let grpc_body = inputs.grpc_body.clone();

        let is_grpc = self.client_mode == ClientMode::Grpc;
        let can_send = if is_grpc {
            !self.client_sending
                && !grpc_endpoint.read(cx).value().trim().is_empty()
                && grpc_method.read(cx).value().contains('/')
        } else {
            !self.client_sending && !client_url.read(cx).value().trim().is_empty()
        };

        let mode_switch = segment_group(cx)
            .child(
                segment_tab("client-mode-http", "HTTP", !is_grpc, cx).on_click(cx.listener(
                    |view, _, _, cx| {
                        view.client_mode = ClientMode::Http;
                        cx.notify();
                    },
                )),
            )
            .child(
                segment_tab("client-mode-grpc", "gRPC", is_grpc, cx).on_click(cx.listener(
                    |view, _, _, cx| {
                        view.client_mode = ClientMode::Grpc;
                        if !view.grpc_methods_loaded {
                            view.refresh_grpc_methods(cx);
                        }
                        cx.notify();
                    },
                )),
            );

        let send_btn = Button::new("client-send-btn")
            .small()
            .primary()
            .h(height::CONTROL_SM)
            .rounded(radius::CONTROL)
            .icon(IconName::Play)
            .label(if self.client_sending {
                t(locale, Text::Working)
            } else if is_grpc {
                t(locale, Text::SendGrpcRequest)
            } else {
                t(locale, Text::SendRequest)
            })
            .disabled(!can_send)
            .on_click(cx.listener(move |view, _, _, cx| {
                if is_grpc {
                    view.send_grpc_client(cx);
                } else {
                    view.send_http_client(cx);
                }
            }));

        let builder_body = if is_grpc {
            let weak_methods = cx.weak_entity();
            let methods_for_menu = self.grpc_methods.clone();
            let current_method_val = grpc_method.read(cx).value().trim().to_owned();
            let matched_method = self
                .grpc_methods
                .iter()
                .find(|m| format!("{}/{}", m.service, m.method) == current_method_val)
                .cloned();

            let mut quick_chips = row().w_full().flex_wrap().gap_1p5();
            for (idx, info) in self.grpc_methods.iter().take(6).enumerate() {
                let full = format!("{}/{}", info.service, info.method);
                let active = full == current_method_val;
                let info_click = info.clone();
                quick_chips = quick_chips.child(
                    div()
                        .id(("grpc-method-chip", idx))
                        .px_2()
                        .py(px(2.))
                        .rounded(radius::CONTROL)
                        .bg(if active {
                            theme.primary.opacity(badge_alpha)
                        } else {
                            theme.muted
                        })
                        .border_1()
                        .border_color(if active {
                            theme.primary.opacity(0.55)
                        } else {
                            theme.border.opacity(0.6)
                        })
                        .text_size(text::BADGE)
                        .font_family(theme.mono_font_family.clone())
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active {
                            theme.primary
                        } else {
                            theme.foreground
                        })
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.list_hover))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.apply_grpc_method_preset(&info_click, window, cx);
                        }))
                        .child(info.method.clone()),
                );
            }

            column()
                .flex_1()
                .min_h_0()
                .w_full()
                .gap_3()
                .child(
                    column()
                        .w_full()
                        .gap_1()
                        .child(muted(
                            if is_zh {
                                "gRPC 端点 (HTTP/2 TLS 或 h2c)"
                            } else {
                                "gRPC Endpoint (HTTP/2 TLS or h2c)"
                            },
                            cx,
                        ))
                        .child(Input::new(&grpc_endpoint).small().cleanable(true)),
                )
                .child(
                    column()
                        .w_full()
                        .gap_1p5()
                        .child(
                            row()
                                .w_full()
                                .justify_between()
                                .items_center()
                                .child(muted(
                                    if is_zh {
                                        "服务 / 方法"
                                    } else {
                                        "Service / Method"
                                    },
                                    cx,
                                ))
                                .when_some(matched_method, |r, info| {
                                    r.child(
                                        data_text(
                                            format!("{} → {}", info.input_type, info.output_type),
                                            cx,
                                        )
                                        .text_size(text::BADGE)
                                        .text_color(theme.chart_2)
                                        .truncate(),
                                    )
                                }),
                        )
                        .child(
                            row()
                                .w_full()
                                .gap_1p5()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(Input::new(&grpc_method).small().cleanable(true)),
                                )
                                .child(
                                    Button::new("grpc-methods-picker")
                                        .small()
                                        .outline()
                                        .h(height::CONTROL_SM)
                                        .rounded(radius::CONTROL)
                                        .icon(IconName::FileCode)
                                        .label(if is_zh {
                                            format!("Proto ({})", self.grpc_methods.len())
                                        } else {
                                            format!("Methods ({})", self.grpc_methods.len())
                                        })
                                        .dropdown_menu(move |mut menu, _, _| {
                                            if methods_for_menu.is_empty() {
                                                menu = menu.item(
                                                    PopupMenuItem::new("No .proto methods loaded")
                                                        .disabled(true),
                                                );
                                            } else {
                                                for info in &methods_for_menu {
                                                    let info_c = info.clone();
                                                    let w = weak_methods.clone();
                                                    let label =
                                                        format!("{}/{}", info.service, info.method);
                                                    menu = menu.item(
                                                        PopupMenuItem::new(label).on_click(
                                                            move |_, window, cx| {
                                                                let _ = w.update(cx, |v, cx| {
                                                                    v.apply_grpc_method_preset(
                                                                        &info_c, window, cx,
                                                                    );
                                                                });
                                                            },
                                                        ),
                                                    );
                                                }
                                            }
                                            menu
                                        }),
                                )
                                .child(
                                    Button::new("grpc-methods-refresh")
                                        .small()
                                        .ghost()
                                        .h(height::CONTROL_SM)
                                        .rounded(radius::CONTROL)
                                        .icon(IconName::RefreshCw)
                                        .disabled(self.loading_grpc_methods)
                                        .on_click(cx.listener(|view, _, _, cx| {
                                            view.refresh_grpc_methods(cx);
                                        })),
                                ),
                        )
                        .when(!self.grpc_methods.is_empty(), |col| col.child(quick_chips)),
                )
                .child(
                    column()
                        .w_full()
                        .gap_1()
                        .child(muted(t(locale, Text::GrpcMetadataSection), cx))
                        .child(
                            div()
                                .w_full()
                                .h(px(86.))
                                .rounded(radius::PANEL)
                                .border_1()
                                .border_color(theme.border)
                                .overflow_hidden()
                                .child(Editor::new(&grpc_metadata).h_full()),
                        ),
                )
                .child(
                    column()
                        .flex_1()
                        .min_h(px(140.))
                        .w_full()
                        .gap_1()
                        .child(muted(t(locale, Text::GrpcBodySection), cx))
                        .child(
                            div()
                                .flex_1()
                                .min_h(px(120.))
                                .w_full()
                                .rounded(radius::PANEL)
                                .border_1()
                                .border_color(theme.border)
                                .overflow_hidden()
                                .child(Editor::new(&grpc_body).h_full()),
                        ),
                )
        } else {
            let method_cur = self.client_http_method.clone();
            let weak_method = cx.weak_entity();
            column()
                .flex_1()
                .min_h_0()
                .w_full()
                .gap_3()
                .child(
                    row()
                        .w_full()
                        .gap_1p5()
                        .child(
                            Button::new("client-http-method")
                                .small()
                                .outline()
                                .h(height::CONTROL_SM)
                                .rounded(radius::CONTROL)
                                .label(method_cur.clone())
                                .dropdown_menu(move |mut menu, _, _| {
                                    for m in HTTP_METHODS {
                                        let w = weak_method.clone();
                                        let m_str = m.to_owned();
                                        menu = menu.item(
                                            PopupMenuItem::new(m)
                                                .checked(method_cur.eq_ignore_ascii_case(m))
                                                .on_click(move |_, _, cx| {
                                                    let _ = w.update(cx, |v, cx| {
                                                        v.client_http_method = m_str.clone();
                                                        cx.notify();
                                                    });
                                                }),
                                        );
                                    }
                                    menu
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&client_url).small().cleanable(true)),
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
                                .h(px(110.))
                                .rounded(radius::PANEL)
                                .border_1()
                                .border_color(theme.border)
                                .overflow_hidden()
                                .child(Editor::new(&client_headers).h_full()),
                        ),
                )
                .child(
                    column()
                        .flex_1()
                        .min_h(px(160.))
                        .w_full()
                        .gap_1()
                        .child(muted(t(locale, Text::RequestBody), cx))
                        .child(
                            div()
                                .flex_1()
                                .min_h(px(140.))
                                .w_full()
                                .rounded(radius::PANEL)
                                .border_1()
                                .border_color(theme.border)
                                .overflow_hidden()
                                .child(Editor::new(&client_body).h_full()),
                        ),
                )
        };

        let left_pane = column()
            .size_full()
            .min_w_0()
            .min_h_0()
            .p_4()
            .gap_3()
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(mode_switch)
                    .child(send_btn),
            )
            .child(builder_body);

        let right_pane = if let Some(resp) = self.client_response.clone() {
            let status_color = status_code_color(resp.status, cx);
            let method_color = method_badge_color(&resp.method, cx);
            let grpc_status =
                extract_grpc_status(&[&resp.response_headers, &resp.response_trailers]);
            let resp_id = resp.id;
            let resp_headers_count = resp.response_headers.len() + resp.response_trailers.len();

            let resp_header = column()
                .flex_none()
                .w_full()
                .min_w_0()
                .px_4()
                .pt_3p5()
                .pb_2p5()
                .gap_2()
                .border_b_1()
                .border_color(theme.border)
                .child(
                    row()
                        .w_full()
                        .min_w_0()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(
                            row()
                                .flex_1()
                                .min_w_0()
                                .flex_wrap()
                                .items_center()
                                .gap_1p5()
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
                                        .child(resp.method.clone()),
                                )
                                .when_some(resp.status, |r, code| {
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
                                .when_some(resp.http_version.clone(), |r, ver| {
                                    r.child(
                                        div()
                                            .flex_none()
                                            .px_1p5()
                                            .py(px(2.))
                                            .rounded(radius::BADGE)
                                            .bg(theme.muted)
                                            .text_size(text::BADGE)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.muted_foreground)
                                            .child(ver),
                                    )
                                })
                                .when_some(grpc_status.clone(), |r, grpc| {
                                    let c = if grpc.is_ok() {
                                        theme.success
                                    } else {
                                        theme.danger
                                    };
                                    r.child(
                                        div()
                                            .flex_none()
                                            .px_1p5()
                                            .py(px(2.))
                                            .rounded(radius::BADGE)
                                            .bg(c.opacity(badge_alpha))
                                            .text_size(text::BADGE)
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(c)
                                            .child(format!("gRPC {} {}", grpc.code, grpc.name)),
                                    )
                                })
                                .child(
                                    data_text(
                                        format!(
                                            "{} ms · {}",
                                            resp.elapsed_ms,
                                            bytes(resp.response_bytes as u64)
                                        ),
                                        cx,
                                    )
                                    .flex_none()
                                    .text_size(text::CAPTION)
                                    .text_color(theme.muted_foreground),
                                ),
                        )
                        .child(
                            Button::new("client-open-in-requests")
                                .xsmall()
                                .ghost()
                                .rounded(radius::CONTROL)
                                .label(if is_zh {
                                    "在请求中查看"
                                } else {
                                    "Inspect"
                                })
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.selected_id = Some(resp_id);
                                    view.tab = CaptureTab::Requests;
                                    cx.notify();
                                })),
                        ),
                )
                .when_some(
                    grpc_status.and_then(|g| {
                        let ok = g.is_ok();
                        g.message.map(|m| (ok, m))
                    }),
                    |col, (ok, msg)| {
                        let c = if ok { theme.success } else { theme.danger };
                        col.child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded(radius::CONTROL)
                                .bg(c.opacity(badge_alpha))
                                .text_size(text::CAPTION)
                                .text_color(c)
                                .child(format!("grpc-message: {msg}")),
                        )
                    },
                )
                .child(
                    row()
                        .w_full()
                        .justify_between()
                        .items_center()
                        .child(
                            segment_group(cx)
                                .child(
                                    segment_tab(
                                        "client-resp-body",
                                        t(locale, Text::ResponseBody),
                                        self.client_response_tab == ClientResponseTab::Body,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |view, _, _, cx| {
                                            view.client_response_tab = ClientResponseTab::Body;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    segment_tab(
                                        "client-resp-headers",
                                        format!(
                                            "{} ({resp_headers_count})",
                                            t(locale, Text::HeadersTab)
                                        ),
                                        self.client_response_tab == ClientResponseTab::Headers,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |view, _, _, cx| {
                                            view.client_response_tab = ClientResponseTab::Headers;
                                            cx.notify();
                                        },
                                    )),
                                ),
                        )
                        .when_some(resp.decoded_response_type.clone(), |r, ty| {
                            r.child(
                                data_text(ty, cx)
                                    .px_1p5()
                                    .py(px(1.))
                                    .rounded(radius::BADGE)
                                    .bg(theme.chart_2.opacity(badge_alpha))
                                    .text_size(text::BADGE)
                                    .text_color(theme.chart_2)
                                    .truncate(),
                            )
                        }),
                );

            let resp_content: AnyElement = match self.client_response_tab {
                ClientResponseTab::Body => {
                    let body = resp.formatted_response_body();
                    let ct = header_value(&resp.response_headers, "content-type")
                        .unwrap_or("application/json")
                        .to_owned();
                    self.render_body_viewer(
                        "client-resp-body-view",
                        &ct,
                        resp.response_bytes,
                        &body,
                        locale,
                        cx,
                    )
                    .into_any_element()
                }
                ClientResponseTab::Headers => {
                    let resp_pairs: Vec<(String, String)> = resp
                        .response_headers
                        .iter()
                        .map(|h| (h.name.clone(), h.value.clone()))
                        .collect();
                    let trailer_pairs: Vec<(String, String)> = resp
                        .response_trailers
                        .iter()
                        .map(|h| (h.name.clone(), h.value.clone()))
                        .collect();
                    column()
                        .w_full()
                        .min_w_0()
                        .gap_4()
                        .child(render_kv_table(
                            "client-kv-resp-headers",
                            t(locale, Text::ResponseHeadersSection),
                            &resp_pairs,
                            locale,
                            cx,
                        ))
                        .when(!trailer_pairs.is_empty(), |col| {
                            col.child(render_kv_table(
                                "client-kv-resp-trailers",
                                t(locale, Text::ResponseTrailersSection),
                                &trailer_pairs,
                                locale,
                                cx,
                            ))
                        })
                        .into_any_element()
                }
            };

            column()
                .size_full()
                .min_w_0()
                .min_h_0()
                .overflow_hidden()
                .child(resp_header)
                .child(
                    column()
                        .id("capture-client-resp-scroll")
                        .flex_1()
                        .w_full()
                        .min_w_0()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p_4()
                        .child(resp_content),
                )
        } else {
            column()
                .size_full()
                .min_w_0()
                .items_center()
                .justify_center()
                .p_6()
                .gap_2()
                .child(
                    div()
                        .text_size(text::SECTION)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.foreground)
                        .child(if is_zh {
                            "HTTP & HTTP/2 gRPC 客户端"
                        } else {
                            "HTTP & HTTP/2 gRPC Client"
                        }),
                )
                .child(muted(
                    if is_zh {
                        "直接发送 HTTP 或基于 .proto 的 HTTP/2 gRPC 请求，响应与 Trailers 将自动记录到抓包列表。"
                    } else {
                        "Send HTTP or .proto-backed HTTP/2 gRPC unary calls; responses & trailers are recorded into Capture."
                    },
                    cx,
                ))
        };

        let max_left = (window.viewport_size().width * 0.56).clamp(px(380.), px(640.));
        card(cx)
            .p_0()
            .gap_0()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .child(
                h_resizable("capture-client-hsplit")
                    .child(
                        resizable_panel()
                            .size(px(480.))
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
        let fetch_cmd = ex.to_fetch();
        let python_cmd = ex.to_python_requests();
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
        let ex_for_yaml = ex.clone();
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
        let plugins_snap = self.stores.settings.read(cx).snapshot.plugins.clone();
        let sse_plugin_enabled = plugins_snap.is_enabled(PLUGIN_SSE);
        let jwt_plugin_enabled = plugins_snap.is_enabled(PLUGIN_JWT);
        let graphql_plugin_enabled = plugins_snap.is_enabled(PLUGIN_GRAPHQL);
        let toolbox_plugin_enabled = plugins_snap.is_enabled(PLUGIN_TOOLBOX);

        let has_rewrite_diff =
            ex.original_request_body.is_some() || ex.original_response_body.is_some();
        let has_resp_diff = ex.original_response_body.is_some();
        let grpc_status = extract_grpc_status(&[&ex.response_headers, &ex.response_trailers]);
        let is_sse = is_sse_exchange(ex);
        let is_ws = ex.stream_kind == StreamKind::WebSocket;
        let sse_parsed = if sse_plugin_enabled && is_sse {
            parse_sse_exchange(ex)
        } else {
            None
        };
        let llm_transcript = if sse_plugin_enabled && is_sse {
            parse_llm_sse_transcript(ex)
        } else {
            None
        };
        let show_frames_tab = is_ws || (sse_plugin_enabled && (is_sse || sse_parsed.is_some()));
        let jwt_findings = if jwt_plugin_enabled {
            extract_jwts_from_exchange(ex)
        } else {
            Vec::new()
        };
        let show_jwt_tab = !jwt_findings.is_empty();
        let graphql_parsed = if graphql_plugin_enabled {
            parse_graphql_exchange(ex)
        } else {
            None
        };
        let show_graphql_tab = graphql_parsed.is_some();
        let gql_header_label = if graphql_plugin_enabled {
            graphql_parsed
                .as_ref()
                .and_then(|g| g.operation_name.clone())
                .or_else(|| ex.graphql_operation())
                .or_else(|| graphql_parsed.as_ref().map(|g| g.operation_type.clone()))
        } else {
            None
        };
        let ext_plugin_badge = external_plugin_badge(ex);
        let show_strip = ex.protocol_tag.is_some()
            || ext_plugin_badge.is_some()
            || !ex.matched_rules.is_empty()
            || has_rewrite_diff
            || grpc_status.as_ref().is_some_and(|g| g.message.is_some());
        let weak_for_copy = cx.weak_entity();
        let weak_for_more = cx.weak_entity();

        // Decluttered pinned inspector header:
        // Line 1: Method + Status + Action + Full URL
        // Line 2: Metadata + 4 crisp actions (Replay, YAML Rule, Copy ▾, More ▾)
        // Line 3 (conditional): Single compact strip (Proto schema + Pipeline Trace + Before/After toggle)
        let inspector_header = column()
            .flex_none()
            .w_full()
            .min_w_0()
            .px_5()
            .pt_3()
            .pb_2()
            .gap_1p5()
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
                    .when_some(ex.http_version.clone(), |r, ver| {
                        r.child(
                            div()
                                .flex_none()
                                .px_1p5()
                                .py(px(2.))
                                .rounded(radius::BADGE)
                                .bg(theme.muted)
                                .text_size(text::BADGE)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.muted_foreground)
                                .child(ver),
                        )
                    })
                    .when_some(grpc_status.clone(), |r, grpc| {
                        let grpc_color = if grpc.is_ok() {
                            theme.success
                        } else {
                            theme.danger
                        };
                        r.child(
                            div()
                                .flex_none()
                                .px_1p5()
                                .py(px(2.))
                                .rounded(radius::BADGE)
                                .bg(grpc_color.opacity(badge_alpha))
                                .text_size(text::BADGE)
                                .font_weight(FontWeight::BOLD)
                                .text_color(grpc_color)
                                .child(format!("gRPC {} {}", grpc.code, grpc.name)),
                        )
                    })
                    .when(is_ws || (is_sse && sse_plugin_enabled), |r| {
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
                                .child(if is_ws { "WS" } else { "SSE" }),
                        )
                    })
                    .when(show_jwt_tab, |r| {
                        r.child(
                            div()
                                .flex_none()
                                .px_1p5()
                                .py(px(2.))
                                .rounded(radius::BADGE)
                                .bg(theme.chart_1.opacity(badge_alpha))
                                .text_size(text::BADGE)
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme.chart_1)
                                .child("JWT"),
                        )
                    })
                    .when_some(gql_header_label, |r, op| {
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
                    .when_some(ext_plugin_badge.clone(), |r, badge| {
                        r.child(
                            div()
                                .flex_none()
                                .px_1p5()
                                .py(px(2.))
                                .rounded(radius::BADGE)
                                .bg(theme.chart_3.opacity(badge_alpha))
                                .text_size(text::BADGE)
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme.chart_3)
                                .child(badge),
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
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        row()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .gap_2p5()
                            .text_size(text::CAPTION)
                            .text_color(theme.muted_foreground)
                            .child(
                                data_text(ex.source_label(), cx)
                                    .flex_none()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.foreground.opacity(0.8)),
                            )
                            .when(ex.client_process.is_some(), |r| {
                                r.child(
                                    data_text(
                                        if self.privacy_mode {
                                            "•••.•••.•••.•••".into()
                                        } else {
                                            ex.client_ip.clone()
                                        },
                                        cx,
                                    )
                                    .flex_none(),
                                )
                            })
                            .child(data_text(ex.local_time.clone(), cx).flex_none())
                            .child(data_text(format!("{} ms", ex.elapsed_ms), cx).flex_none())
                            .child(
                                data_text(
                                    format!(
                                        "↑ {}  ↓ {}",
                                        bytes(ex.request_bytes as u64),
                                        bytes(ex.response_bytes as u64)
                                    ),
                                    cx,
                                )
                                .flex_none(),
                            )
                            .when_some(ex.note.clone(), |r, note| {
                                r.child(
                                    data_text(format!("· {note}"), cx)
                                        .flex_1()
                                        .min_w_0()
                                        .text_color(badge_fg)
                                        .truncate(),
                                )
                            }),
                    )
                    .child(
                        row()
                            .flex_none()
                            .gap_1p5()
                            .items_center()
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
                                    Button::new("capture-to-yaml-rule-btn")
                                        .small()
                                        .outline()
                                        .h(height::CONTROL_SM)
                                        .rounded(radius::CONTROL)
                                        .icon(IconName::FileCode)
                                        .label(match locale {
                                            Locale::ZhCn => "YAML 规则",
                                            Locale::En => "YAML Rule",
                                        })
                                        .on_click(cx.listener(move |view, _, _, cx| {
                                            view.open_yaml_rule_from_exchange(&ex_for_yaml, cx);
                                        })),
                                )
                            })
                            .child(
                                Button::new("capture-copy-menu")
                                    .small()
                                    .ghost()
                                    .h(height::CONTROL_SM)
                                    .rounded(radius::CONTROL)
                                    .icon(IconName::Copy)
                                    .label(match locale {
                                        Locale::ZhCn => "复制",
                                        Locale::En => "Copy",
                                    })
                                    .dropdown_menu(move |menu, _, _| {
                                        let curl_c = curl_cmd.clone();
                                        let fetch_c = fetch_cmd.clone();
                                        let py_c = python_cmd.clone();
                                        let url_c = url_copy.clone();
                                        let ex_b = ex_for_bundle.clone();
                                        let mode_b = proxy_mode_label.clone();
                                        let w_fetch = weak_for_copy.clone();
                                        let w_py = weak_for_copy.clone();
                                        let w_bundle = weak_for_copy.clone();
                                        menu.item(
                                            PopupMenuItem::new(t(locale, Text::CopyAsCurl))
                                                .on_click(move |_, _, cx| {
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(curl_c.clone()),
                                                    );
                                                }),
                                        )
                                        .item(PopupMenuItem::new("Copy as Fetch").on_click(
                                            move |_, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    fetch_c.clone(),
                                                ));
                                                let _ = w_fetch.update(cx, |v, cx| {
                                                    v.stores.push_success_toast(
                                                        "Copied JavaScript fetch() snippet.",
                                                        cx,
                                                    );
                                                });
                                            },
                                        ))
                                        .item(PopupMenuItem::new("Copy as Python").on_click(
                                            move |_, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    py_c.clone(),
                                                ));
                                                let _ = w_py.update(cx, |v, cx| {
                                                    v.stores.push_success_toast(
                                                        "Copied Python requests snippet.",
                                                        cx,
                                                    );
                                                });
                                            },
                                        ))
                                        .item(
                                            PopupMenuItem::new(t(locale, Text::CopyUrl)).on_click(
                                                move |_, _, cx| {
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(url_c.clone()),
                                                    );
                                                },
                                            ),
                                        )
                                        .separator()
                                        .item(
                                            PopupMenuItem::new(t(locale, Text::CopyBundleAction))
                                                .on_click(move |_, _, cx| {
                                                    let (md, _) = build_incident_bundle(
                                                        &ex_b,
                                                        None,
                                                        &[],
                                                        &mode_b,
                                                    );
                                                    cx.write_to_clipboard(
                                                        ClipboardItem::new_string(md),
                                                    );
                                                    let _ = w_bundle.update(cx, |v, cx| {
                                                        v.stores.push_success_toast(
                                                            "Copied redacted diagnostic bundle.",
                                                            cx,
                                                        );
                                                    });
                                                }),
                                        )
                                    }),
                            )
                            .when(can_replay || has_diff_peer || show_add_mitm, |r| {
                                r.child(
                                    Button::new("capture-more-menu")
                                        .small()
                                        .ghost()
                                        .h(height::CONTROL_SM)
                                        .rounded(radius::CONTROL)
                                        .icon(IconName::Ellipsis)
                                        .dropdown_menu(move |mut menu, _, _| {
                                            if can_replay {
                                                let ex_c = ex_for_compose.clone();
                                                let w_c = weak_for_more.clone();
                                                menu = menu.item(
                                                    PopupMenuItem::new(t(
                                                        locale,
                                                        Text::ComposeAction,
                                                    ))
                                                    .on_click(move |_, window, cx| {
                                                        let _ = w_c.update(cx, |v, cx| {
                                                            v.open_compose(&ex_c, window, cx);
                                                        });
                                                    }),
                                                );
                                            }
                                            if has_diff_peer {
                                                let w_d = weak_for_more.clone();
                                                menu = menu.item(
                                                    PopupMenuItem::new(t(
                                                        locale,
                                                        Text::CompareAction,
                                                    ))
                                                    .on_click(move |_, _, cx| {
                                                        let _ = w_d.update(cx, |v, cx| {
                                                            if v.diff_target_id.is_none()
                                                                || v.diff_target_id == v.selected_id
                                                            {
                                                                v.diff_target_id =
                                                                    default_diff_peer;
                                                            }
                                                            v.inspector_tab = InspectorTab::Diff;
                                                            cx.notify();
                                                        });
                                                    }),
                                                );
                                            }
                                            if show_add_mitm {
                                                let cfg_m = cfg_for_mitm.clone();
                                                let host_m = host_to_mitm.clone();
                                                let stores_m = stores_mitm.clone();
                                                menu = menu.separator().item(
                                                    PopupMenuItem::new(t(locale, Text::AddToMitm))
                                                        .on_click(move |_, _, cx| {
                                                            let mut next_cfg = cfg_m.clone();
                                                            if !next_cfg.mitm_hosts.iter().any(
                                                                |h| h.eq_ignore_ascii_case(&host_m),
                                                            ) {
                                                                next_cfg
                                                                    .mitm_hosts
                                                                    .push(host_m.clone());
                                                                next_cfg.mitm_enabled = true;
                                                                stores_m.update_capture_config(
                                                                    next_cfg, cx,
                                                                );
                                                            }
                                                        }),
                                                );
                                            }
                                            menu
                                        }),
                                )
                            }),
                    ),
            )
            .when(show_strip, |col| {
                let mut left_items = row()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap_1p5();
                if let Some(badge) = ext_plugin_badge.as_deref() {
                    let decoded_ty = ex
                        .decoded_response_type
                        .as_deref()
                        .or(ex.decoded_request_type.as_deref());
                    let label = match decoded_ty {
                        Some(ty) if !ty.is_empty() => format!("{badge} · {ty}"),
                        _ => badge.to_owned(),
                    };
                    left_items = left_items.child(
                        div()
                            .flex_none()
                            .px_1p5()
                            .py(px(1.))
                            .rounded(radius::BADGE)
                            .bg(theme.chart_3.opacity(badge_alpha))
                            .text_size(text::BADGE)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.chart_3)
                            .child(label),
                    );
                }
                if let Some(proto) = ex.protocol_tag.as_deref() {
                    let proto_text = match ex
                        .decoded_response_type
                        .as_deref()
                        .or(ex.decoded_request_type.as_deref())
                    {
                        Some(ty) => format!("{proto} · {ty}"),
                        None => format!("{proto} · wire format"),
                    };
                    left_items = left_items.child(
                        div()
                            .flex_none()
                            .px_1p5()
                            .py(px(1.))
                            .rounded(radius::BADGE)
                            .bg(theme.chart_2.opacity(badge_alpha))
                            .text_size(text::BADGE)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.chart_2)
                            .child(proto_text),
                    );
                }
                if let Some(grpc) = grpc_status.as_ref()
                    && let Some(msg) = grpc.message.as_deref()
                {
                    let grpc_color = if grpc.is_ok() {
                        theme.success
                    } else {
                        theme.danger
                    };
                    left_items = left_items.child(
                        div()
                            .px_1p5()
                            .py(px(1.))
                            .rounded(radius::BADGE)
                            .bg(grpc_color.opacity(badge_alpha))
                            .text_size(text::BADGE)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(grpc_color)
                            .child(format!("grpc-message: {msg}")),
                    );
                }
                for hit in &ex.matched_rules {
                    let (stage_label, stage_color) = match hit.stage {
                        RuleHitStage::Request => ("REQ", theme.chart_1),
                        RuleHitStage::Mock => ("MOCK", theme.chart_3),
                        RuleHitStage::Response => ("RES", theme.chart_4),
                    };
                    let label = if hit.summary.is_empty() {
                        format!("{stage_label} {}/{}", hit.pack, hit.rule_id)
                    } else {
                        format!(
                            "{stage_label} {}/{} ({})",
                            hit.pack, hit.rule_id, hit.summary
                        )
                    };
                    left_items = left_items.child(
                        div()
                            .px_1p5()
                            .py(px(1.))
                            .rounded(radius::BADGE)
                            .bg(stage_color.opacity(badge_alpha))
                            .text_size(text::BADGE)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(stage_color)
                            .child(label),
                    );
                }
                let diff_active = self.show_rewrite_diff;
                col.child(
                    row()
                        .w_full()
                        .min_w_0()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .px_2p5()
                        .py_1()
                        .rounded(radius::CONTROL)
                        .bg(theme.muted.opacity(0.42))
                        .border_1()
                        .border_color(theme.border.opacity(0.75))
                        .child(left_items)
                        .when(has_rewrite_diff, |r| {
                            r.child(
                                Button::new("inspector-rewrite-diff-toggle")
                                    .xsmall()
                                    .when(diff_active, |b| b.primary())
                                    .when(!diff_active, |b| b.outline())
                                    .rounded(radius::CONTROL)
                                    .icon(IconName::ArrowLeftRight)
                                    .label(match locale {
                                        Locale::ZhCn => {
                                            if diff_active {
                                                "查看改写后"
                                            } else {
                                                "前后对比"
                                            }
                                        }
                                        Locale::En => {
                                            if diff_active {
                                                "Rewritten"
                                            } else {
                                                "Before / After"
                                            }
                                        }
                                    })
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.show_rewrite_diff = !view.show_rewrite_diff;
                                        if view.show_rewrite_diff
                                            && !matches!(
                                                view.inspector_tab,
                                                InspectorTab::ResponseBody
                                                    | InspectorTab::RequestBody
                                            )
                                        {
                                            view.inspector_tab = if has_resp_diff {
                                                InspectorTab::ResponseBody
                                            } else {
                                                InspectorTab::RequestBody
                                            };
                                        }
                                        cx.notify();
                                    })),
                            )
                        }),
                )
            });

        // Clean Apple underline inspector tabs
        let headers_count =
            ex.request_headers.len() + ex.response_headers.len() + ex.response_trailers.len();
        let mut inspector_tabs: Vec<(InspectorTab, String)> = vec![(
            InspectorTab::Headers,
            format!("{} ({headers_count})", t(locale, Text::HeadersTab)),
        )];
        if show_frames_tab {
            let tab_label = if is_sse {
                let count = sse_parsed
                    .as_ref()
                    .map(|(evs, _)| evs.len())
                    .unwrap_or(ex.frames.len());
                format!("{} ({count})", t(locale, Text::SseEventsTab))
            } else {
                format!("{} ({})", t(locale, Text::FramesTab), ex.frames.len())
            };
            inspector_tabs.push((InspectorTab::Frames, tab_label));
        }
        if show_jwt_tab {
            let label = if jwt_findings.len() > 1 {
                format!("{} ({})", t(locale, Text::JwtTab), jwt_findings.len())
            } else {
                t(locale, Text::JwtTab).to_owned()
            };
            inspector_tabs.push((InspectorTab::Jwt, label));
        }
        if show_graphql_tab {
            inspector_tabs.push((
                InspectorTab::GraphQl,
                t(locale, Text::GraphQlTab).to_owned(),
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
        let active_itab = match self.inspector_tab {
            InspectorTab::Frames if !show_frames_tab => InspectorTab::ResponseBody,
            InspectorTab::Jwt if !show_jwt_tab => InspectorTab::Headers,
            InspectorTab::GraphQl if !show_graphql_tab => InspectorTab::Headers,
            other => other,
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
                let trailer_pairs: Vec<(String, String)> = ex
                    .response_trailers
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
                    .when(!trailer_pairs.is_empty(), |col| {
                        col.child(render_kv_table(
                            "kv-resp-trailers",
                            t(locale, Text::ResponseTrailersSection),
                            &trailer_pairs,
                            locale,
                            cx,
                        ))
                    })
                    .into_any_element()
            }
            InspectorTab::Frames => self
                .render_stream_inspector(
                    ex,
                    sse_parsed.as_ref(),
                    llm_transcript.as_ref(),
                    locale,
                    cx,
                )
                .into_any_element(),
            InspectorTab::Jwt => self
                .render_jwt_inspector(&jwt_findings, toolbox_plugin_enabled, locale, cx)
                .into_any_element(),
            InspectorTab::GraphQl => {
                if let Some(gql) = graphql_parsed.as_ref() {
                    self.render_graphql_inspector(gql, locale, cx)
                        .into_any_element()
                } else {
                    muted(t(locale, Text::Empty), cx).into_any_element()
                }
            }
            InspectorTab::ResponseBody => {
                let raw_body = ex.formatted_response_body();
                let body = if self.privacy_mode {
                    redact_body(&raw_body)
                } else {
                    raw_body
                };
                let orig_resp = ex.original_response_body.as_deref().map(|s| {
                    if self.privacy_mode {
                        redact_body(s)
                    } else {
                        s.to_owned()
                    }
                });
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
                let show_diff = self.show_rewrite_diff && orig_resp.is_some();
                let resp_ext_attr = ext_plugin_badge
                    .as_ref()
                    .filter(|_| ex.decoded_response_body.is_some())
                    .map(|badge| (badge.clone(), ex.decoded_response_type.clone()));
                column()
                    .w_full()
                    .min_w_0()
                    .gap_3()
                    .when_some(resp_ext_attr, |col, (badge, dec_ty)| {
                        col.child(render_external_plugin_decode_banner(
                            &badge,
                            dec_ty.as_deref(),
                            locale,
                            cx,
                        ))
                    })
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
                    .child(
                        if let (true, Some(before)) = (show_diff, orig_resp.as_deref()) {
                            render_before_after_diff(before, &body, locale, cx)
                        } else {
                            self.render_body_viewer(
                                "resp-body",
                                &content_type,
                                ex.response_bytes,
                                &body,
                                locale,
                                cx,
                            )
                        },
                    )
                    .into_any_element()
            }
            InspectorTab::RequestBody => {
                let raw_body = ex.formatted_request_body();
                let body = if self.privacy_mode {
                    redact_body(&raw_body)
                } else {
                    raw_body
                };
                let orig_req = ex.original_request_body.as_deref().map(|s| {
                    if self.privacy_mode {
                        redact_body(s)
                    } else {
                        s.to_owned()
                    }
                });
                let content_type = header_value(&ex.request_headers, "content-type")
                    .unwrap_or("text/plain")
                    .to_owned();
                let form_fields = parse_form_fields(&content_type, &ex.request_body);
                let show_diff = self.show_rewrite_diff && orig_req.is_some();
                let req_ext_attr = ext_plugin_badge
                    .as_ref()
                    .filter(|_| ex.decoded_request_body.is_some())
                    .map(|badge| (badge.clone(), ex.decoded_request_type.clone()));
                column()
                    .w_full()
                    .min_w_0()
                    .gap_3()
                    .when_some(req_ext_attr, |col, (badge, dec_ty)| {
                        col.child(render_external_plugin_decode_banner(
                            &badge,
                            dec_ty.as_deref(),
                            locale,
                            cx,
                        ))
                    })
                    .when_some(form_fields, |col, pairs| {
                        col.child(render_kv_table(
                            "kv-form-fields",
                            t(locale, Text::FormDataSection),
                            &pairs,
                            locale,
                            cx,
                        ))
                    })
                    .child(
                        if let (true, Some(before)) = (show_diff, orig_req.as_deref()) {
                            render_before_after_diff(before, &body, locale, cx)
                        } else {
                            self.render_body_viewer(
                                "req-body",
                                &content_type,
                                ex.request_bytes,
                                &body,
                                locale,
                                cx,
                            )
                        },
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
            .unwrap_or_else(|| "http://vela.ca".to_owned());
        let ca_url_copy = ca_url.clone();
        let direct_lan_ca_url = format!("{proxy_url_display}/ca");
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
                                                                    .text_size(crate::tokens::text::BODY)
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
                                                                    .text_size(crate::tokens::text::COMPACT)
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
                                                            .text_size(crate::tokens::text::COMPACT)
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
                                    .child(muted(
                                        format!(
                                            "{} {direct_lan_ca_url}",
                                            t(locale, Text::MobileCaShortcutHint)
                                        ),
                                        cx,
                                    )),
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
                    .child(data_text(host.clone(), cx).text_size(crate::tokens::text::COMPACT))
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
                    .text_size(crate::tokens::text::SECTION)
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
                                .text_size(crate::tokens::text::COMPACT)
                                .font_weight(FontWeight::MEDIUM)
                                .truncate(),
                            )
                            .child(
                                data_text(phase_desc, cx)
                                    .text_size(text::CAPTION)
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
                            .text_size(crate::tokens::text::BODY)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t(locale, label)),
                    )
                    .child(
                        data_text(desc, cx)
                            .text_size(text::CAPTION)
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
                            .text_size(crate::tokens::text::SECTION)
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

    fn render_stream_inspector(
        &self,
        ex: &CapturedExchange,
        sse_parsed: Option<&(Vec<SseEvent>, SseSummary)>,
        llm_transcript: Option<&LlmTranscript>,
        locale: Locale,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
        let is_sse = is_sse_exchange(ex) || sse_parsed.is_some();
        let total_frame_bytes: u64 = ex.frames.iter().map(|f| f.bytes as u64).sum();
        let stream_label = if is_sse {
            "SSE"
        } else if ex.stream_kind == StreamKind::WebSocket {
            "WebSocket"
        } else {
            "Stream"
        };
        let duration_ms = ex
            .frames
            .last()
            .map(|f| f.offset_ms)
            .unwrap_or(ex.elapsed_ms);

        let has_ai_transcript =
            llm_transcript.is_some() || sse_parsed.is_some_and(|(_, s)| s.ai_transcript.is_some());

        let summary_text = if let Some((events, summary)) = sse_parsed {
            let mut parts = vec![format!("{} events", events.len())];
            if !summary.event_types.is_empty() {
                parts.push(summary.event_types.join(", "));
            }
            if summary.has_done_marker {
                parts.push("[DONE]".to_owned());
            }
            if total_frame_bytes > 0 {
                parts.push(bytes(total_frame_bytes));
            }
            parts.push(format!("{duration_ms} ms"));
            parts.join(" · ")
        } else {
            format!(
                "{} frames · {} · {} ms",
                ex.frames.len(),
                bytes(total_frame_bytes),
                duration_ms
            )
        };

        let header = row()
            .w_full()
            .flex_wrap()
            .justify_between()
            .items_center()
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
                            .bg(theme.primary.opacity(0.16))
                            .text_size(text::BADGE)
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme.primary)
                            .child(stream_label),
                    )
                    .child(
                        data_text(summary_text, cx)
                            .text_size(text::CAPTION)
                            .text_color(theme.muted_foreground),
                    ),
            )
            .when(has_ai_transcript, |r| {
                r.child(
                    segment_group(cx)
                        .child(
                            segment_tab(
                                "stream-mode-timeline",
                                if is_sse {
                                    t(locale, Text::SseEventsTab)
                                } else {
                                    t(locale, Text::FramesTimelineTab)
                                },
                                !self.sse_llm_view,
                                cx,
                            )
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.sse_llm_view = false;
                                cx.notify();
                            })),
                        )
                        .child(
                            segment_tab(
                                "stream-mode-llm",
                                t(locale, Text::LlmTranscriptTab),
                                self.sse_llm_view,
                                cx,
                            )
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.sse_llm_view = true;
                                cx.notify();
                            })),
                        ),
                )
            });

        let content = if self.sse_llm_view && has_ai_transcript {
            if let Some(transcript) = llm_transcript {
                render_llm_transcript(transcript, locale, cx)
            } else if let Some((_, summary)) = sse_parsed {
                render_sse_ai_summary(summary, locale, cx)
            } else {
                self.render_frames_timeline(ex, locale, cx)
            }
        } else if let Some((events, _)) = sse_parsed.filter(|(evs, _)| !evs.is_empty()) {
            self.render_sse_events_timeline(events, locale, cx)
        } else {
            self.render_frames_timeline(ex, locale, cx)
        };

        column()
            .w_full()
            .min_w_0()
            .gap_3()
            .child(header)
            .child(content)
    }

    fn render_sse_events_timeline(
        &self,
        events: &[SseEvent],
        locale: Locale,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
        let dark = theme.mode.is_dark();
        let badge_alpha = if dark { 0.22 } else { 0.14 };

        let mut list = column()
            .gap_0()
            .w_full()
            .min_w_0()
            .rounded(radius::PANEL)
            .border_1()
            .border_color(theme.border)
            .overflow_hidden();

        list = list.child(
            row()
                .w_full()
                .h(height::TABLE_HEADER)
                .px_3()
                .gap_2p5()
                .items_center()
                .bg(theme.muted.opacity(0.6))
                .border_b_1()
                .border_color(theme.border)
                .text_size(text::CAPTION)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(div().w(px(36.)).flex_none().child("#"))
                .child(div().w(px(120.)).flex_none().child(match locale {
                    Locale::ZhCn => "事件",
                    Locale::En => "Event",
                }))
                .child(div().w(px(88.)).flex_none().child("ID"))
                .child(div().flex_1().min_w_0().child("Data"))
                .child(div().w(px(28.)).flex_none()),
        );

        let last_idx = events.len().saturating_sub(1);
        for (idx, ev) in events.iter().enumerate() {
            let seq = ev.index as u64;
            let expanded = self.expanded_frame_seq == Some(seq);
            let display_data = ev.data_json.as_deref().unwrap_or(&ev.data);
            let copy_payload = display_data.to_owned();
            let ev_type = ev
                .event
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or("message");
            let is_done = ev.data.trim() == "[DONE]";
            let ev_color = if is_done {
                theme.success
            } else if ev.data_json.is_some() {
                theme.primary
            } else {
                theme.warning
            };
            let preview = if expanded {
                display_data.to_owned()
            } else {
                frame_payload_preview(&ev.data, 150)
            };
            let row_bg = if expanded {
                theme.accent.opacity(0.65)
            } else if idx % 2 == 1 {
                theme.muted.opacity(0.22)
            } else {
                theme.transparent
            };

            list = list.child(
                row()
                    .id(("sse-event-row", idx))
                    .w_full()
                    .min_w_0()
                    .px_3()
                    .py_2()
                    .gap_2p5()
                    .when(expanded, |r| r.items_start())
                    .when(!expanded, |r| r.items_center())
                    .bg(row_bg)
                    .when(idx < last_idx, |r| {
                        r.border_b_1().border_color(theme.border.opacity(0.45))
                    })
                    .cursor_pointer()
                    .hover(|s| {
                        s.bg(if expanded {
                            theme.accent.opacity(0.75)
                        } else {
                            theme.list_hover
                        })
                    })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.expanded_frame_seq = if view.expanded_frame_seq == Some(seq) {
                            None
                        } else {
                            Some(seq)
                        };
                        cx.notify();
                    }))
                    .child(
                        data_text(format!("#{}", ev.index), cx)
                            .w(px(36.))
                            .flex_none()
                            .text_size(text::CAPTION)
                            .text_color(theme.muted_foreground),
                    )
                    .child(
                        row()
                            .w(px(120.))
                            .flex_none()
                            .gap_1()
                            .items_center()
                            .overflow_hidden()
                            .child(
                                div()
                                    .px_1p5()
                                    .py(px(1.))
                                    .rounded(radius::BADGE)
                                    .bg(ev_color.opacity(badge_alpha))
                                    .text_size(text::BADGE)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(ev_color)
                                    .truncate()
                                    .child(ev_type.to_owned()),
                            ),
                    )
                    .child(div().w(px(88.)).flex_none().overflow_hidden().child(
                        if let Some(id) = ev.id.as_deref() {
                            data_text(id.to_owned(), cx)
                                .text_size(text::CAPTION)
                                .text_color(theme.foreground.opacity(0.85))
                                .truncate()
                        } else {
                            data_text("—", cx)
                                .text_size(text::CAPTION)
                                .text_color(theme.muted_foreground.opacity(0.5))
                        },
                    ))
                    .child(
                        column().flex_1().min_w_0().gap_1().child(
                            row()
                                .w_full()
                                .min_w_0()
                                .gap_1p5()
                                .items_start()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(text::COMPACT)
                                        .font_family(theme.mono_font_family.clone())
                                        .text_color(theme.foreground)
                                        .when(!expanded, |d| d.whitespace_nowrap().truncate())
                                        .child(preview),
                                )
                                .when(ev.data_json.is_some() && !expanded, |r| {
                                    r.child(
                                        div()
                                            .flex_none()
                                            .px_1()
                                            .py(px(1.))
                                            .rounded(radius::BADGE)
                                            .bg(theme.muted)
                                            .text_size(text::BADGE)
                                            .text_color(theme.muted_foreground)
                                            .child("JSON"),
                                    )
                                })
                                .when_some(ev.retry_ms, |r, ms| {
                                    r.child(
                                        data_text(format!("retry {ms}ms"), cx)
                                            .flex_none()
                                            .px_1()
                                            .py(px(1.))
                                            .rounded(radius::BADGE)
                                            .bg(theme.chart_2.opacity(badge_alpha))
                                            .text_size(text::BADGE)
                                            .text_color(theme.chart_2),
                                    )
                                }),
                        ),
                    )
                    .child(
                        Button::new(("sse-event-copy", idx))
                            .xsmall()
                            .ghost()
                            .icon(IconName::Copy)
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    copy_payload.clone(),
                                ));
                            }),
                    ),
            );
        }
        list
    }

    fn render_jwt_inspector(
        &self,
        findings: &[JwtFinding],
        toolbox_enabled: bool,
        locale: Locale,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
        let dark = theme.mode.is_dark();
        let badge_alpha = if dark { 0.22 } else { 0.14 };

        let mut container = column().w_full().min_w_0().gap_4();
        for (idx, finding) in findings.iter().enumerate() {
            let dec = &finding.decoded;
            let raw_copy = dec.raw_token.clone();
            let raw_toolbox = dec.raw_token.clone();
            let header_copy = dec.header_json.clone();
            let payload_copy = dec.payload_json.clone();
            let stores_toolbox = self.stores.clone();
            let stores_copy = self.stores.clone();

            let (exp_label, exp_color) = match dec.is_expired {
                Some(false) => (t(locale, Text::JwtValidBadge), theme.success),
                Some(true) => (t(locale, Text::JwtExpiredBadge), theme.danger),
                None => (t(locale, Text::JwtNoExpiryBadge), theme.muted_foreground),
            };

            let mut meta_pills = row()
                .flex_1()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(
                    div()
                        .flex_none()
                        .px_2()
                        .py(px(2.))
                        .rounded(radius::BADGE)
                        .bg(theme.chart_1.opacity(badge_alpha))
                        .text_size(text::CAPTION)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.chart_1)
                        .child(finding.source.clone()),
                )
                .child(
                    data_text(dec.algorithm.clone(), cx)
                        .flex_none()
                        .px_2()
                        .py(px(2.))
                        .rounded(radius::BADGE)
                        .bg(theme.muted)
                        .text_size(text::CAPTION)
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme.foreground),
                )
                .child(
                    div()
                        .flex_none()
                        .px_2()
                        .py(px(2.))
                        .rounded(radius::BADGE)
                        .bg(exp_color.opacity(badge_alpha))
                        .text_size(text::CAPTION)
                        .font_weight(FontWeight::BOLD)
                        .text_color(exp_color)
                        .child(exp_label),
                );

            if let Some(iat) = dec.issued_at {
                meta_pills = meta_pills.child(
                    data_text(format!("iat: {}", format_unix_iso_utc(iat)), cx)
                        .flex_none()
                        .text_size(text::CAPTION)
                        .text_color(theme.muted_foreground),
                );
            }
            if let Some(exp) = dec.expires_at {
                meta_pills = meta_pills.child(
                    data_text(format!("exp: {}", format_unix_iso_utc(exp)), cx)
                        .flex_none()
                        .text_size(text::CAPTION)
                        .text_color(exp_color),
                );
            }

            let json_panel = |panel_id: (&'static str, usize),
                              title: &str,
                              accent: Hsla,
                              content: &str,
                              copy_val: String| {
                let mut lines_box = column()
                    .flex_1()
                    .gap_0()
                    .w_full()
                    .min_w_0()
                    .p_3()
                    .rounded(radius::PANEL)
                    .bg(theme.muted.opacity(0.38))
                    .border_1()
                    .border_color(theme.border)
                    .overflow_hidden();
                for line in content.lines() {
                    lines_box = lines_box.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(text::COMPACT)
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.foreground)
                            .child(if line.is_empty() {
                                " ".to_owned()
                            } else {
                                line.to_owned()
                            }),
                    );
                }
                column()
                    .w_full()
                    .h_full()
                    .min_w_0()
                    .gap_1p5()
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_size(text::CAPTION)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(accent)
                                    .child(title.to_owned()),
                            )
                            .child(
                                Button::new(panel_id)
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::Copy)
                                    .label(t(locale, Text::Copy))
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_val.clone(),
                                        ));
                                    }),
                            ),
                    )
                    .child(lines_box)
            };

            container = container.child(
                column()
                    .w_full()
                    .min_w_0()
                    .p_3p5()
                    .gap_3()
                    .rounded(radius::CARD)
                    .bg(theme.group_box)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        row()
                            .w_full()
                            .min_w_0()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(meta_pills)
                            .child(
                                row()
                                    .flex_none()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        Button::new(("jwt-copy-raw", idx))
                                            .xsmall()
                                            .ghost()
                                            .rounded(radius::CONTROL)
                                            .icon(IconName::Copy)
                                            .label(t(locale, Text::Copy))
                                            .on_click(move |_, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    raw_copy.clone(),
                                                ));
                                                stores_copy.push_success_toast(
                                                    "Copied raw JWT token.",
                                                    cx,
                                                );
                                            }),
                                    )
                                    .when(toolbox_enabled, |r| {
                                        r.child(
                                            Button::new(("jwt-open-toolbox", idx))
                                                .xsmall()
                                                .primary()
                                                .rounded(radius::CONTROL)
                                                .icon(IconName::Command)
                                                .label(t(locale, Text::OpenInToolbox))
                                                .on_click(move |_, _, cx| {
                                                    stores_toolbox
                                                        .open_toolbox_jwt(raw_toolbox.clone(), cx);
                                                }),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .grid()
                            .grid_cols(2)
                            .gap_3()
                            .child(json_panel(
                                ("jwt-copy-hdr", idx),
                                t(locale, Text::JwtHeaderSection),
                                theme.chart_2,
                                &dec.header_json,
                                header_copy,
                            ))
                            .child(json_panel(
                                ("jwt-copy-pay", idx),
                                t(locale, Text::JwtPayloadSection),
                                theme.primary,
                                &dec.payload_json,
                                payload_copy,
                            )),
                    ),
            );
        }
        container
    }

    fn render_graphql_inspector(
        &self,
        gql: &GraphQlParsed,
        locale: Locale,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
        let dark = theme.mode.is_dark();
        let badge_alpha = if dark { 0.22 } else { 0.14 };
        let op_type_upper = gql.operation_type.to_ascii_uppercase();
        let op_color = match gql.operation_type.to_ascii_lowercase().as_str() {
            "mutation" => theme.warning,
            "subscription" => theme.chart_2,
            _ => theme.primary,
        };
        let query_copy = gql.formatted_query.clone();

        let mut fields_row = row().w_full().flex_wrap().items_center().gap_1p5();
        for field in &gql.fields {
            fields_row = fields_row.child(
                data_text(field.clone(), cx)
                    .flex_none()
                    .px_2()
                    .py(px(2.))
                    .rounded(radius::BADGE)
                    .bg(theme.muted)
                    .border_1()
                    .border_color(theme.border.opacity(0.75))
                    .text_size(text::CAPTION)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground),
            );
        }

        let summary_card = column()
            .w_full()
            .min_w_0()
            .p_3p5()
            .gap_2p5()
            .rounded(radius::PANEL)
            .bg(theme.muted.opacity(0.35))
            .border_1()
            .border_color(theme.border)
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_none()
                            .px_2()
                            .py(px(2.))
                            .rounded(radius::BADGE)
                            .bg(op_color.opacity(badge_alpha))
                            .text_size(text::CAPTION)
                            .font_weight(FontWeight::BOLD)
                            .text_color(op_color)
                            .child(op_type_upper),
                    )
                    .child(
                        div()
                            .text_size(text::BODY)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(
                                gql.operation_name
                                    .clone()
                                    .unwrap_or_else(|| "(anonymous)".to_owned()),
                            ),
                    ),
            )
            .when(!gql.fields.is_empty(), |col| {
                col.child(
                    column()
                        .w_full()
                        .gap_1()
                        .child(
                            div()
                                .text_size(text::CAPTION)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.muted_foreground)
                                .child(t(locale, Text::GraphQlFieldsSection)),
                        )
                        .child(fields_row),
                )
            });

        let mut query_lines = column()
            .gap_0()
            .w_full()
            .min_w_0()
            .rounded(radius::PANEL)
            .border_1()
            .border_color(theme.border)
            .bg(theme.muted.opacity(0.32))
            .overflow_hidden();
        for (idx, line) in gql.formatted_query.lines().enumerate() {
            query_lines = query_lines.child(
                row()
                    .w_full()
                    .min_w_0()
                    .child(
                        div()
                            .w(px(36.))
                            .flex_none()
                            .px_2()
                            .py(px(2.))
                            .border_r_1()
                            .border_color(theme.border.opacity(0.45))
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
                            .py(px(2.))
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

        let query_section = column()
            .w_full()
            .min_w_0()
            .gap_1p5()
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_size(text::COMPACT)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(t(locale, Text::GraphQlQuerySection)),
                    )
                    .child(
                        Button::new("gql-copy-query")
                            .xsmall()
                            .ghost()
                            .icon(IconName::Copy)
                            .label(t(locale, Text::Copy))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    query_copy.clone(),
                                ));
                            }),
                    ),
            )
            .child(query_lines);

        let mut out = column()
            .w_full()
            .min_w_0()
            .gap_4()
            .child(summary_card)
            .child(query_section);

        if let Some(vars) = gql.variables_json.as_deref() {
            out = out.child(
                column()
                    .w_full()
                    .min_w_0()
                    .gap_1p5()
                    .child(
                        div()
                            .text_size(text::COMPACT)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.foreground)
                            .child(t(locale, Text::GraphQlVariablesSection)),
                    )
                    .child(self.render_body_viewer(
                        "gql-variables",
                        "application/json",
                        vars.len(),
                        vars,
                        locale,
                        cx,
                    )),
            );
        }

        out
    }

    fn render_frames_timeline(
        &self,
        ex: &CapturedExchange,
        locale: Locale,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = cx.theme().clone();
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

        list = list.child(
            row()
                .w_full()
                .h(height::TABLE_HEADER)
                .px_3()
                .gap_2p5()
                .items_center()
                .bg(theme.muted.opacity(0.6))
                .border_b_1()
                .border_color(theme.border)
                .text_size(text::CAPTION)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(div().w(px(36.)).flex_none().child("#"))
                .child(div().w(px(110.)).flex_none().child(match locale {
                    Locale::ZhCn => "方向 / 事件",
                    Locale::En => "Event",
                }))
                .child(div().flex_1().min_w_0().child(t(locale, Text::Payload)))
                .child(
                    div()
                        .w(px(58.))
                        .flex_none()
                        .text_right()
                        .child(match locale {
                            Locale::ZhCn => "大小",
                            Locale::En => "Size",
                        }),
                )
                .child(
                    div()
                        .w(px(64.))
                        .flex_none()
                        .text_right()
                        .child(t(locale, Text::TimeColumn)),
                )
                .child(div().w(px(24.)).flex_none()),
        );

        let last_idx = ex.frames.len().saturating_sub(1);
        for (idx, frame) in ex.frames.iter().enumerate() {
            let seq = frame.seq;
            let expanded = self.expanded_frame_seq == Some(seq);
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
            let preview = if expanded {
                frame.payload.clone()
            } else {
                frame_payload_preview(&frame.payload, 140)
            };
            let row_bg = if expanded {
                theme.accent.opacity(0.65)
            } else if idx % 2 == 1 {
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
                    .when(expanded, |r| r.items_start())
                    .when(!expanded, |r| r.items_center())
                    .bg(row_bg)
                    .when(idx < last_idx, |r| {
                        r.border_b_1().border_color(theme.border.opacity(0.45))
                    })
                    .cursor_pointer()
                    .hover(|s| {
                        s.bg(if expanded {
                            theme.accent.opacity(0.75)
                        } else {
                            theme.list_hover
                        })
                    })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.expanded_frame_seq = if view.expanded_frame_seq == Some(seq) {
                            None
                        } else {
                            Some(seq)
                        };
                        cx.notify();
                    }))
                    .child(
                        data_text(format!("#{seq}"), cx)
                            .w(px(36.))
                            .flex_none()
                            .text_size(text::CAPTION)
                            .text_color(theme.muted_foreground),
                    )
                    .child(
                        row()
                            .w(px(110.))
                            .flex_none()
                            .gap_1()
                            .items_center()
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(text::COMPACT)
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(dir_color)
                                    .child(frame.direction.arrow()),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .py(px(1.))
                                    .rounded(radius::BADGE)
                                    .bg(dir_color.opacity(0.14))
                                    .text_size(text::BADGE)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(dir_color)
                                    .truncate()
                                    .child(label),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(text::COMPACT)
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.foreground)
                            .when(!expanded, |d| d.whitespace_nowrap().truncate())
                            .child(preview),
                    )
                    .child(
                        data_text(bytes(frame.bytes as u64), cx)
                            .w(px(58.))
                            .flex_none()
                            .text_right()
                            .text_size(text::CAPTION)
                            .text_color(theme.muted_foreground),
                    )
                    .child(
                        data_text(format!("+{}ms", frame.offset_ms), cx)
                            .w(px(64.))
                            .flex_none()
                            .text_right()
                            .text_size(text::CAPTION)
                            .text_color(theme.muted_foreground),
                    )
                    .child(
                        Button::new(("stream-frame-copy", idx))
                            .xsmall()
                            .ghost()
                            .icon(IconName::Copy)
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    payload_copy.clone(),
                                ));
                            }),
                    ),
            );
        }
        list
    }
}

fn render_external_plugin_decode_banner(
    badge: &str,
    decoded_type: Option<&str>,
    locale: Locale,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let dark = theme.mode.is_dark();
    let badge_alpha = if dark { 0.22 } else { 0.14 };
    let is_zh = matches!(locale, Locale::ZhCn);
    row()
        .w_full()
        .min_w_0()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .rounded(radius::CONTROL)
        .bg(theme.chart_3.opacity(if dark { 0.12 } else { 0.08 }))
        .border_1()
        .border_color(theme.chart_3.opacity(0.35))
        .child(
            div()
                .flex_none()
                .px_1p5()
                .py(px(1.))
                .rounded(radius::BADGE)
                .bg(theme.chart_3.opacity(badge_alpha))
                .text_size(text::BADGE)
                .font_weight(FontWeight::BOLD)
                .text_color(theme.chart_3)
                .child(badge.to_owned()),
        )
        .when_some(decoded_type.filter(|s| !s.is_empty()), |r, ty| {
            r.child(
                data_text(ty.to_owned(), cx)
                    .flex_none()
                    .px_1p5()
                    .py(px(1.))
                    .rounded(radius::BADGE)
                    .bg(theme.muted)
                    .text_size(text::BADGE)
                    .text_color(theme.foreground),
            )
        })
        .child(
            muted(
                if is_zh {
                    "由自定义外部插件通过 decode_payload 钩子解码"
                } else {
                    "Decoded by custom external plugin via decode_payload hook"
                },
                cx,
            )
            .flex_1()
            .min_w_0()
            .text_size(text::CAPTION)
            .truncate(),
        )
}

fn render_sse_ai_summary(summary: &SseSummary, locale: Locale, cx: &App) -> Div {
    let theme = cx.theme();
    let dark = theme.mode.is_dark();
    let badge_alpha = if dark { 0.22 } else { 0.14 };
    let transcript = summary.ai_transcript.clone().unwrap_or_default();
    let copy_val = transcript.clone();
    column()
        .w_full()
        .min_w_0()
        .gap_3()
        .child(
            row()
                .w_full()
                .justify_between()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .rounded(radius::PANEL)
                .bg(theme.muted.opacity(0.45))
                .border_1()
                .border_color(theme.border)
                .child(
                    row()
                        .flex_wrap()
                        .items_center()
                        .gap_1p5()
                        .when_some(summary.ai_provider.clone(), |r, provider| {
                            r.child(
                                div()
                                    .px_2()
                                    .py(px(2.))
                                    .rounded(radius::BADGE)
                                    .bg(theme.chart_2.opacity(badge_alpha))
                                    .text_size(text::BADGE)
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme.chart_2)
                                    .child(provider),
                            )
                        })
                        .when_some(summary.ai_model.clone(), |r, model| {
                            r.child(
                                data_text(model, cx)
                                    .px_2()
                                    .py(px(2.))
                                    .rounded(radius::BADGE)
                                    .bg(theme.muted)
                                    .text_size(text::CAPTION)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground),
                            )
                        })
                        .when_some(summary.ai_usage.clone(), |r, usage| {
                            r.child(
                                data_text(usage, cx)
                                    .px_2()
                                    .py(px(2.))
                                    .rounded(radius::BADGE)
                                    .bg(theme.primary.opacity(badge_alpha))
                                    .text_size(text::BADGE)
                                    .text_color(theme.primary),
                            )
                        }),
                )
                .when(!copy_val.is_empty(), |r| {
                    r.child(
                        Button::new("sse-ai-summary-copy")
                            .small()
                            .ghost()
                            .h(height::CONTROL_SM)
                            .rounded(radius::CONTROL)
                            .icon(IconName::Copy)
                            .label(t(locale, Text::CopyBody))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_val.clone()));
                            }),
                    )
                }),
        )
        .child(
            column()
                .w_full()
                .min_w_0()
                .gap_1p5()
                .p_3p5()
                .rounded(radius::PANEL)
                .bg(theme.group_box)
                .border_1()
                .border_color(theme.border)
                .child(
                    div()
                        .text_size(text::CAPTION)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.primary)
                        .child(t(locale, Text::LlmAssistantLabel)),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(text::BODY)
                        .text_color(theme.foreground)
                        .child(transcript),
                ),
        )
}

fn render_llm_transcript(transcript: &LlmTranscript, locale: Locale, cx: &App) -> Div {
    let theme = cx.theme();
    let dark = theme.mode.is_dark();
    let badge_alpha = if dark { 0.22 } else { 0.14 };

    let mut meta_pills = row()
        .flex_1()
        .min_w_0()
        .flex_wrap()
        .items_center()
        .gap_1p5()
        .child(
            div()
                .flex_none()
                .px_2()
                .py(px(2.))
                .rounded(radius::BADGE)
                .bg(theme.chart_2.opacity(badge_alpha))
                .text_size(text::BADGE)
                .font_weight(FontWeight::BOLD)
                .text_color(theme.chart_2)
                .child(transcript.provider),
        );

    if let Some(model) = transcript.model.as_deref() {
        meta_pills = meta_pills.child(
            data_text(model.to_owned(), cx)
                .flex_none()
                .px_2()
                .py(px(2.))
                .rounded(radius::BADGE)
                .bg(theme.muted)
                .text_size(text::CAPTION)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.foreground),
        );
    }

    meta_pills = meta_pills.child(
        data_text(format!("{} chunks", transcript.chunk_count), cx)
            .flex_none()
            .px_1p5()
            .py(px(2.))
            .rounded(radius::BADGE)
            .bg(theme.muted.opacity(0.65))
            .text_size(text::BADGE)
            .text_color(theme.muted_foreground),
    );

    if let Some(reason) = transcript.finish_reason.as_deref() {
        meta_pills = meta_pills.child(
            data_text(reason.to_owned(), cx)
                .flex_none()
                .px_1p5()
                .py(px(2.))
                .rounded(radius::BADGE)
                .bg(theme.success.opacity(badge_alpha))
                .text_size(text::BADGE)
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.success),
        );
    }

    if let Some(usage) = transcript.usage.as_ref() {
        let mut parts = Vec::new();
        if let Some(i) = usage.input_tokens {
            parts.push(format!("in {i}"));
        }
        if let Some(o) = usage.output_tokens {
            parts.push(format!("out {o}"));
        }
        if let Some(tot) = usage.total_tokens {
            parts.push(format!("total {tot}"));
        }
        if !parts.is_empty() {
            meta_pills = meta_pills.child(
                data_text(
                    format!("{}: {}", t(locale, Text::LlmUsageLabel), parts.join(" · ")),
                    cx,
                )
                .flex_none()
                .px_2()
                .py(px(2.))
                .rounded(radius::BADGE)
                .bg(theme.primary.opacity(badge_alpha))
                .text_size(text::BADGE)
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.primary),
            );
        }
    }

    let assistant_copy = transcript.assistant_text.clone();
    let summary_bar = row()
        .w_full()
        .min_w_0()
        .justify_between()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .rounded(radius::PANEL)
        .bg(theme.muted.opacity(0.45))
        .border_1()
        .border_color(theme.border)
        .child(meta_pills)
        .when(!assistant_copy.is_empty(), |r| {
            r.child(
                Button::new("llm-transcript-copy")
                    .small()
                    .ghost()
                    .h(height::CONTROL_SM)
                    .rounded(radius::CONTROL)
                    .icon(IconName::Copy)
                    .label(t(locale, Text::CopyBody))
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(assistant_copy.clone()));
                    }),
            )
        });

    let mut out = column().w_full().min_w_0().gap_3().child(summary_bar);

    if !transcript.thinking_text.is_empty() {
        out = out.child(
            column()
                .w_full()
                .min_w_0()
                .gap_1p5()
                .p_3()
                .rounded(radius::PANEL)
                .bg(theme.muted.opacity(0.32))
                .border_1()
                .border_color(theme.border.opacity(0.8))
                .child(
                    div()
                        .text_size(text::CAPTION)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted_foreground)
                        .child(t(locale, Text::LlmThinkingLabel)),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(text::COMPACT)
                        .text_color(theme.muted_foreground)
                        .child(transcript.thinking_text.clone()),
                ),
        );
    }

    if !transcript.assistant_text.is_empty() {
        out = out.child(
            column()
                .w_full()
                .min_w_0()
                .gap_1p5()
                .p_3p5()
                .rounded(radius::PANEL)
                .bg(theme.group_box)
                .border_1()
                .border_color(theme.border)
                .child(
                    div()
                        .text_size(text::CAPTION)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.primary)
                        .child(t(locale, Text::LlmAssistantLabel)),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(text::BODY)
                        .text_color(theme.foreground)
                        .child(transcript.assistant_text.clone()),
                ),
        );
    }

    if !transcript.tool_calls.is_empty() {
        let mut calls_col = column().w_full().min_w_0().gap_2().child(
            div()
                .text_size(text::CAPTION)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.foreground)
                .child(format!(
                    "{} ({})",
                    t(locale, Text::LlmToolCallsLabel),
                    transcript.tool_calls.len()
                )),
        );
        for (idx, tc) in transcript.tool_calls.iter().enumerate() {
            let args_copy = tc.arguments.clone();
            calls_col = calls_col.child(
                column()
                    .w_full()
                    .min_w_0()
                    .gap_1p5()
                    .p_3()
                    .rounded(radius::PANEL)
                    .bg(theme.muted.opacity(0.35))
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                row()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        data_text(
                                            if tc.name.is_empty() {
                                                format!("tool_{idx}")
                                            } else {
                                                tc.name.clone()
                                            },
                                            cx,
                                        )
                                        .px_2()
                                        .py(px(1.))
                                        .rounded(radius::BADGE)
                                        .bg(theme.warning.opacity(badge_alpha))
                                        .text_size(text::CAPTION)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.warning),
                                    )
                                    .when_some(tc.id.clone(), |r, id| {
                                        r.child(
                                            data_text(id, cx)
                                                .text_size(text::CAPTION)
                                                .text_color(theme.muted_foreground),
                                        )
                                    }),
                            )
                            .child(
                                Button::new(("llm-tool-copy", idx))
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::Copy)
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            args_copy.clone(),
                                        ));
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(text::COMPACT)
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.foreground)
                            .child(if tc.arguments.is_empty() {
                                "{}".to_owned()
                            } else {
                                tc.arguments.clone()
                            }),
                    ),
            );
        }
        out = out.child(calls_col);
    }

    out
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

fn render_before_after_diff(before: &str, after: &str, locale: Locale, cx: &App) -> Div {
    let theme = cx.theme();
    let before_title = match locale {
        Locale::ZhCn => "改写前 (Original)",
        Locale::En => "Before (Original)",
    };
    let after_title = match locale {
        Locale::ZhCn => "改写后 (Rewritten)",
        Locale::En => "After (Rewritten)",
    };
    let panel = |title: &str, accent: Hsla, text: &str| {
        let mut lines_box = column()
            .gap_0()
            .w_full()
            .min_w_0()
            .rounded(radius::PANEL)
            .border_1()
            .border_color(accent.opacity(0.35))
            .bg(theme.muted.opacity(0.3))
            .overflow_hidden();
        for (idx, line) in text.lines().take(200).enumerate() {
            lines_box = lines_box.child(
                row()
                    .w_full()
                    .min_w_0()
                    .child(
                        div()
                            .w(px(34.))
                            .flex_none()
                            .px_1p5()
                            .py(px(2.))
                            .border_r_1()
                            .border_color(theme.border.opacity(0.45))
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
                            .px_2p5()
                            .py(px(2.))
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
        column()
            .flex_1()
            .min_w_0()
            .gap_1p5()
            .child(
                div()
                    .text_size(text::CAPTION)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(accent)
                    .child(title.to_owned()),
            )
            .child(lines_box)
    };

    row()
        .w_full()
        .min_w_0()
        .items_start()
        .gap_3()
        .child(panel(before_title, theme.warning, before))
        .child(panel(after_title, theme.success, after))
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
