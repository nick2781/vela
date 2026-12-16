use super::{card, column, data_text, muted, row, segment_group, segment_tab, tabular_figures};
use crate::{
    i18n::Locale,
    stores::AppStores,
    tokens::{height, radius, text},
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        input::{Editor, EditorState, Input, InputEvent, InputState},
    },
    prelude::FluentBuilder as _,
    *,
};
use vela_domain::{
    JwtAlgorithm, TimestampInfo, base64_decode, base64_encode, decode_jwt, encode_jwt,
    format_unix_iso_utc, format_unix_millis_iso_utc, hmac_sha256_digest, hmac_sha512_digest,
    json_escape_string, json_minify, json_pretty, json_unescape_string, now_timestamp,
    parse_query_params, parse_timestamp_input, sha256_digest, sha512_digest, timestamp_from_unix,
    url_decode, url_encode_component, url_encode_uri, verify_jwt_hmac,
};

const SAMPLE_URL: &str = "https://api.example.com/v2/search?q=vela%20proxy&env=staging&redirect_uri=https%3A%2F%2Fapp.example.com%2Fcallback%3Fok%3D1&tag=%E7%BD%91%E7%BB%9C%E8%B0%83%E8%AF%95";
const SAMPLE_BASE64_TEXT: &str =
    "{\"service\":\"vela-proxy\",\"role\":\"inspector\",\"locale\":\"zh-CN\"}";
const SAMPLE_JWT_SECRET: &str = "vela-dev-secret";
const SAMPLE_JSON_MINIFIED: &str = r#"{"service":"vela-proxy","version":"1.3.0","plugins":["vela.decoder.sse","vela.decoder.jwt","vela.decoder.graphql","vela.tools.codec"],"metrics":{"requests":1284,"p95_ms":18.4,"tls_mitm":true}}"#;
const SAMPLE_HASH_INPUT: &str = "vela-proxy-v1.3\n{\"event\":\"capture.ready\",\"ok\":true}";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToolboxTab {
    Url,
    Base64,
    Jwt,
    Json,
    HashTime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum UrlAction {
    Decode,
    EncodeComponent,
    EncodeUri,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JwtMode {
    Decode,
    Encode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TimestampUnit {
    Auto,
    Seconds,
    Millis,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TzPreset {
    label: &'static str,
    offset_minutes: i64,
}

const TZ_PRESETS: [TzPreset; 5] = [
    TzPreset {
        label: "UTC+8",
        offset_minutes: 8 * 60,
    },
    TzPreset {
        label: "UTC+9",
        offset_minutes: 9 * 60,
    },
    TzPreset {
        label: "UTC",
        offset_minutes: 0,
    },
    TzPreset {
        label: "UTC-5",
        offset_minutes: -5 * 60,
    },
    TzPreset {
        label: "UTC-8",
        offset_minutes: -8 * 60,
    },
];

struct ToolboxInputs {
    locale: Locale,
    // URL
    url_input: Entity<EditorState>,
    url_output: Entity<EditorState>,
    // Base64
    b64_input: Entity<EditorState>,
    b64_output: Entity<EditorState>,
    // JWT Decode
    jwt_token_input: Entity<EditorState>,
    jwt_decode_secret: Entity<InputState>,
    jwt_header_view: Entity<EditorState>,
    jwt_payload_view: Entity<EditorState>,
    // JWT Encode / Sign
    jwt_encode_secret: Entity<InputState>,
    jwt_encode_header: Entity<EditorState>,
    jwt_encode_payload: Entity<EditorState>,
    jwt_encode_output: Entity<EditorState>,
    // JSON
    json_input: Entity<EditorState>,
    json_output: Entity<EditorState>,
    // Hash & Time
    ts_input: Entity<InputState>,
    hash_input: Entity<EditorState>,
    hash_secret: Entity<InputState>,
}

pub(super) struct ToolboxView {
    stores: AppStores,
    tab: ToolboxTab,
    // URL state
    url_action: UrlAction,
    url_status: Option<String>,
    url_error: Option<String>,
    // Base64 state
    b64_url_safe: bool,
    b64_status: Option<String>,
    b64_error: Option<String>,
    // JWT state
    jwt_mode: JwtMode,
    jwt_encode_alg: JwtAlgorithm,
    synced_jwt_header: String,
    synced_jwt_payload: String,
    synced_jwt_encoded: String,
    // JSON state
    json_status: Option<String>,
    json_error: Option<String>,
    // Hash & Time state
    ts_unit: TimestampUnit,
    tz_index: usize,
    inputs: Option<ToolboxInputs>,
    _subscriptions: Vec<Subscription>,
}

impl ToolboxView {
    pub(super) fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![cx.observe(&stores.settings, |_, _, cx| cx.notify())];
        let env_tab = std::env::var("VELA_MOCK_TOOLBOX_TAB").unwrap_or_default();
        let (tab, jwt_mode) = parse_initial_tab(&env_tab);
        Self {
            stores,
            tab,
            url_action: UrlAction::Decode,
            url_status: None,
            url_error: None,
            b64_url_safe: false,
            b64_status: None,
            b64_error: None,
            jwt_mode,
            jwt_encode_alg: JwtAlgorithm::Hs256,
            synced_jwt_header: String::new(),
            synced_jwt_payload: String::new(),
            synced_jwt_encoded: String::new(),
            json_status: None,
            json_error: None,
            ts_unit: TimestampUnit::Auto,
            tz_index: 0,
            inputs: None,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn open_jwt(&mut self, token: String, window: &mut Window, cx: &mut Context<Self>) {
        let locale = self.stores.locale(cx);
        self.ensure_inputs(locale, window, cx);
        self.tab = ToolboxTab::Jwt;
        self.jwt_mode = JwtMode::Decode;
        if let Some(inputs) = &self.inputs {
            let token_input = inputs.jwt_token_input.clone();
            let secret_input = inputs.jwt_decode_secret.clone();
            token_input.update(cx, |ed, cx| ed.set_value(token, window, cx));
            secret_input.update(cx, |inp, cx| inp.set_value(String::new(), window, cx));
        }
        cx.notify();
    }

    pub(super) fn open_url(&mut self, value: String, window: &mut Window, cx: &mut Context<Self>) {
        let locale = self.stores.locale(cx);
        self.ensure_inputs(locale, window, cx);
        self.tab = ToolboxTab::Url;
        self.url_action = UrlAction::Decode;
        let decoded = url_decode(&value);
        if let Some(inputs) = &self.inputs {
            let url_in = inputs.url_input.clone();
            let url_out = inputs.url_output.clone();
            url_in.update(cx, |ed, cx| ed.set_value(value, window, cx));
            match decoded {
                Ok(out) => {
                    self.url_error = None;
                    self.url_status = Some(tr(locale, "Decoded", "已解码").to_owned());
                    url_out.update(cx, |ed, cx| ed.set_value(out, window, cx));
                }
                Err(err) => {
                    self.url_error = Some(err);
                    self.url_status = None;
                }
            }
        }
        cx.notify();
    }

    fn ensure_inputs(&mut self, locale: Locale, window: &mut Window, cx: &mut Context<Self>) {
        if self.inputs.is_none() {
            let now = now_timestamp();
            let sample_header = default_jwt_header(JwtAlgorithm::Hs256);
            let sample_payload = default_jwt_payload(now.unix_seconds);
            let sample_jwt = encode_jwt(
                &sample_header,
                &sample_payload,
                SAMPLE_JWT_SECRET,
                JwtAlgorithm::Hs256,
            )
            .unwrap_or_default();
            let sample_decoded = decode_jwt(&sample_jwt).ok();
            let initial_jwt_header = sample_decoded
                .as_ref()
                .map(|d| d.header_json.clone())
                .unwrap_or_default();
            let initial_jwt_payload = sample_decoded
                .as_ref()
                .map(|d| d.payload_json.clone())
                .unwrap_or_default();

            let initial_url_out = url_decode(SAMPLE_URL).unwrap_or_else(|_| SAMPLE_URL.to_owned());
            let initial_b64_out = base64_encode(SAMPLE_BASE64_TEXT, false);
            let initial_json_out = json_pretty(SAMPLE_JSON_MINIFIED)
                .unwrap_or_else(|_| SAMPLE_JSON_MINIFIED.to_owned());

            let url_input = make_live_editor(
                &mut self._subscriptions,
                window,
                cx,
                None,
                SAMPLE_URL.to_owned(),
            );
            let url_output =
                make_live_editor(&mut self._subscriptions, window, cx, None, initial_url_out);

            let b64_input = make_live_editor(
                &mut self._subscriptions,
                window,
                cx,
                None,
                SAMPLE_BASE64_TEXT.to_owned(),
            );
            let b64_output =
                make_live_editor(&mut self._subscriptions, window, cx, None, initial_b64_out);

            let jwt_token_input = make_live_editor(
                &mut self._subscriptions,
                window,
                cx,
                None,
                sample_jwt.clone(),
            );
            let jwt_decode_secret = make_live_input(
                &mut self._subscriptions,
                window,
                cx,
                SAMPLE_JWT_SECRET.to_owned(),
            );
            let jwt_header_view =
                make_readonly_editor(window, cx, Some("json"), initial_jwt_header.clone());
            let jwt_payload_view =
                make_readonly_editor(window, cx, Some("json"), initial_jwt_payload.clone());

            let jwt_encode_secret = make_live_input(
                &mut self._subscriptions,
                window,
                cx,
                SAMPLE_JWT_SECRET.to_owned(),
            );
            let jwt_encode_header = make_live_editor(
                &mut self._subscriptions,
                window,
                cx,
                Some("json"),
                sample_header,
            );
            let jwt_encode_payload = make_live_editor(
                &mut self._subscriptions,
                window,
                cx,
                Some("json"),
                sample_payload,
            );
            let jwt_encode_output = make_readonly_editor(window, cx, None, sample_jwt.clone());

            let json_input = make_live_editor(
                &mut self._subscriptions,
                window,
                cx,
                Some("json"),
                SAMPLE_JSON_MINIFIED.to_owned(),
            );
            let json_output = make_live_editor(
                &mut self._subscriptions,
                window,
                cx,
                Some("json"),
                initial_json_out,
            );

            let ts_input = make_live_input(
                &mut self._subscriptions,
                window,
                cx,
                now.unix_seconds.to_string(),
            );
            let hash_input = make_live_editor(
                &mut self._subscriptions,
                window,
                cx,
                None,
                SAMPLE_HASH_INPUT.to_owned(),
            );
            let hash_secret = make_live_input(
                &mut self._subscriptions,
                window,
                cx,
                SAMPLE_JWT_SECRET.to_owned(),
            );

            self.synced_jwt_header = initial_jwt_header;
            self.synced_jwt_payload = initial_jwt_payload;
            self.synced_jwt_encoded = sample_jwt;
            self.url_status = Some(tr(locale, "Decoded", "已解码").to_owned());
            self.b64_status = Some(tr(locale, "Encoded (Standard)", "已编码（标准）").to_owned());
            self.json_status = Some(tr(locale, "Pretty (2 spaces)", "已美化（2 空格）").to_owned());
            self.tz_index = if locale == Locale::ZhCn { 0 } else { 2 };

            self.inputs = Some(ToolboxInputs {
                locale: Locale::En,
                url_input,
                url_output,
                b64_input,
                b64_output,
                jwt_token_input,
                jwt_decode_secret,
                jwt_header_view,
                jwt_payload_view,
                jwt_encode_secret,
                jwt_encode_header,
                jwt_encode_payload,
                jwt_encode_output,
                json_input,
                json_output,
                ts_input,
                hash_input,
                hash_secret,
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
        inputs.jwt_decode_secret.update(cx, |s, cx| {
            s.set_placeholder(
                tr(
                    locale,
                    "Optional HMAC secret (HS256 / HS384 / HS512) to verify signature…",
                    "可选 HMAC 密钥（HS256 / HS384 / HS512）用于校验签名…",
                ),
                window,
                cx,
            );
        });
        inputs.jwt_encode_secret.update(cx, |s, cx| {
            s.set_placeholder(
                tr(locale, "HMAC signing secret…", "HMAC 签名密钥…"),
                window,
                cx,
            );
        });
        inputs.ts_input.update(cx, |s, cx| {
            s.set_placeholder(
                tr(
                    locale,
                    "Unix seconds, milliseconds, or ISO-8601 (e.g. 2026-12-15T12:00:00Z)…",
                    "输入 Unix 秒、毫秒或 ISO-8601 时间（如 2026-12-15T12:00:00Z）…",
                ),
                window,
                cx,
            );
        });
        inputs.hash_secret.update(cx, |s, cx| {
            s.set_placeholder(
                tr(locale, "Optional HMAC secret key…", "可选 HMAC 签名密钥…"),
                window,
                cx,
            );
        });
    }

    fn copy_text(&self, text_value: String, label: &str, locale: Locale, cx: &mut App) {
        if text_value.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text_value));
        let msg = match locale {
            Locale::En => format!("Copied {label}"),
            Locale::ZhCn => format!("已复制{label}"),
        };
        self.stores.push_success_toast(msg, cx);
    }

    fn render_url_tab(&mut self, locale: Locale, cx: &mut Context<Self>) -> AnyElement {
        let Some(inputs) = &self.inputs else {
            return div().into_any_element();
        };
        let url_in = inputs.url_input.clone();
        let url_out = inputs.url_output.clone();
        let raw_in = url_in.read(cx).value().to_string();
        let raw_out = url_out.read(cx).value().to_string();
        let params = parse_query_params(&raw_in);
        let theme = cx.theme().clone();

        let in_for_comp = url_in.clone();
        let out_for_comp = url_out.clone();
        let in_for_dec = url_in.clone();
        let out_for_dec = url_out.clone();
        let in_for_uri = url_in.clone();
        let out_for_uri = url_out.clone();
        let in_for_swap = url_in.clone();
        let out_for_swap = url_out.clone();
        let in_for_clear = url_in.clone();
        let out_for_clear = url_out.clone();
        let out_copy = raw_out.clone();

        let mut url_actions = segment_group(cx);
        for (action, id, label) in [
            (
                UrlAction::Decode,
                "tb-url-decode",
                tr(locale, "Decode", "解码"),
            ),
            (
                UrlAction::EncodeComponent,
                "tb-url-encode-component",
                tr(locale, "Encode Component", "组件编码"),
            ),
            (
                UrlAction::EncodeUri,
                "tb-url-encode-uri",
                tr(locale, "Encode URI", "完整 URI 编码"),
            ),
        ] {
            let in_ed = match action {
                UrlAction::Decode => in_for_dec.clone(),
                UrlAction::EncodeComponent => in_for_comp.clone(),
                UrlAction::EncodeUri => in_for_uri.clone(),
            };
            let out_ed = match action {
                UrlAction::Decode => out_for_dec.clone(),
                UrlAction::EncodeComponent => out_for_comp.clone(),
                UrlAction::EncodeUri => out_for_uri.clone(),
            };
            url_actions = url_actions.child(
                segment_tab(id, label, self.url_action == action, cx).on_click(cx.listener(
                    move |view, _, window, cx| {
                        let src = in_ed.read(cx).value().to_string();
                        view.url_action = action;
                        match action {
                            UrlAction::Decode => match url_decode(&src) {
                                Ok(decoded) => {
                                    out_ed.update(cx, |ed, cx| ed.set_value(decoded, window, cx));
                                    view.url_error = None;
                                    view.url_status =
                                        Some(tr(locale, "Decoded", "已解码").to_owned());
                                }
                                Err(err) => {
                                    view.url_error = Some(err);
                                    view.url_status = None;
                                }
                            },
                            UrlAction::EncodeComponent => {
                                let encoded = url_encode_component(&src);
                                out_ed.update(cx, |ed, cx| ed.set_value(encoded, window, cx));
                                view.url_error = None;
                                view.url_status =
                                    Some(tr(locale, "Component encoded", "已组件编码").to_owned());
                            }
                            UrlAction::EncodeUri => {
                                let encoded = url_encode_uri(&src);
                                out_ed.update(cx, |ed, cx| ed.set_value(encoded, window, cx));
                                view.url_error = None;
                                view.url_status =
                                    Some(tr(locale, "URI encoded", "已完整 URI 编码").to_owned());
                            }
                        }
                        cx.notify();
                    },
                )),
            );
        }

        let toolbar = row()
            .flex_none()
            .w_full()
            .flex_wrap()
            .justify_between()
            .gap_2()
            .child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(url_actions)
                    .when_some(self.url_error.clone(), |r, err| {
                        r.child(badge_pill(err, theme.danger, 0.14))
                    })
                    .when(self.url_error.is_none(), |r| {
                        r.when_some(self.url_status.clone(), |r2, st| {
                            r2.child(badge_pill(st, theme.success, 0.14))
                        })
                    }),
            )
            .child(
                row()
                    .gap_1p5()
                    .child(
                        Button::new("tb-url-swap")
                            .small()
                            .ghost()
                            .icon(IconName::ArrowLeftRight)
                            .label(tr(locale, "Swap", "交换"))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let a = in_for_swap.read(cx).value().to_string();
                                let b = out_for_swap.read(cx).value().to_string();
                                in_for_swap.update(cx, |ed, cx| ed.set_value(b, window, cx));
                                out_for_swap.update(cx, |ed, cx| ed.set_value(a, window, cx));
                                view.url_error = None;
                                view.url_status =
                                    Some(tr(locale, "Swapped", "已交换输入输出").to_owned());
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("tb-url-copy")
                            .small()
                            .ghost()
                            .icon(IconName::Copy)
                            .label(tr(locale, "Copy", "复制"))
                            .disabled(out_copy.is_empty())
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.copy_text(
                                    out_copy.clone(),
                                    tr(locale, "URL output", "URL 输出"),
                                    locale,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("tb-url-clear")
                            .small()
                            .ghost()
                            .icon(IconName::Trash)
                            .label(tr(locale, "Clear", "清空"))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                in_for_clear
                                    .update(cx, |ed, cx| ed.set_value(String::new(), window, cx));
                                out_for_clear
                                    .update(cx, |ed, cx| ed.set_value(String::new(), window, cx));
                                view.url_error = None;
                                view.url_status = None;
                                cx.notify();
                            })),
                    ),
            );

        let out_copy_card = raw_out.clone();
        let editors = row()
            .flex_1()
            .min_h(px(170.))
            .w_full()
            .items_stretch()
            .gap_3()
            .child(
                card(cx)
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .p_3()
                    .gap_2()
                    .child(
                        row()
                            .flex_none()
                            .min_h(px(24.))
                            .justify_between()
                            .child(section_label(tr(locale, "Input", "输入"), &theme))
                            .child(
                                muted(char_count_label(&raw_in, locale), cx).whitespace_nowrap(),
                            ),
                    )
                    .child(
                        div().flex_1().min_h(px(120.)).w_full().child(
                            Editor::new(&url_in)
                                .h_full()
                                .small()
                                .font_features(tabular_figures()),
                        ),
                    ),
            )
            .child(
                card(cx)
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .p_3()
                    .gap_2()
                    .child(
                        row()
                            .flex_none()
                            .min_h(px(24.))
                            .justify_between()
                            .child(section_label(tr(locale, "Output", "输出"), &theme))
                            .child(
                                row()
                                    .gap_2()
                                    .child(
                                        muted(char_count_label(&raw_out, locale), cx)
                                            .whitespace_nowrap(),
                                    )
                                    .child(
                                        Button::new("tb-url-output-copy")
                                            .xsmall()
                                            .ghost()
                                            .icon(IconName::Copy)
                                            .disabled(out_copy_card.is_empty())
                                            .on_click(cx.listener(move |view, _, _, cx| {
                                                view.copy_text(
                                                    out_copy_card.clone(),
                                                    tr(locale, "URL output", "URL 输出"),
                                                    locale,
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div().flex_1().min_h(px(120.)).w_full().child(
                            Editor::new(&url_out)
                                .h_full()
                                .small()
                                .font_features(tabular_figures()),
                        ),
                    ),
            );

        let mut kv_rows = column()
            .id("tb-url-kv-scroll")
            .w_full()
            .max_h(px(210.))
            .overflow_y_scroll()
            .gap_0();

        if params.is_empty() {
            kv_rows = kv_rows.child(
                div()
                    .px_3()
                    .py_3()
                    .child(muted(
                        tr(
                            locale,
                            "No query parameters found in Input. Paste a URL with `?key=value` or raw query string.",
                            "当前输入中未检测到查询参数，可粘贴含 `?key=value` 的完整 URL 或查询串。",
                        ),
                        cx,
                    )),
            );
        } else {
            for (idx, param) in params.iter().enumerate() {
                let row_bg = if idx % 2 == 1 {
                    theme.table_even
                } else {
                    theme.table
                };
                let val_copy = param.value.clone();
                let key_label = param.key.clone();
                kv_rows = kv_rows.child(
                    row()
                        .w_full()
                        .min_h(height::KV_ROW)
                        .px_3()
                        .py_1()
                        .gap_3()
                        .bg(row_bg)
                        .border_t_1()
                        .border_color(theme.table_row_border)
                        .child(
                            data_text(format!("{}", idx + 1), cx)
                                .w(px(28.))
                                .flex_none()
                                .whitespace_nowrap()
                                .text_size(text::CAPTION)
                                .text_color(theme.muted_foreground),
                        )
                        .child(
                            data_text(param.key.clone(), cx)
                                .w(px(190.))
                                .flex_none()
                                .truncate()
                                .text_size(text::COMPACT)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.primary),
                        )
                        .child(
                            data_text(
                                if param.value.is_empty() {
                                    tr(locale, "(empty)", "（空）").to_owned()
                                } else {
                                    param.value.clone()
                                },
                                cx,
                            )
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(text::COMPACT)
                            .text_color(if param.value.is_empty() {
                                theme.muted_foreground
                            } else {
                                theme.foreground
                            }),
                        )
                        .child(
                            Button::new(("tb-kv-copy", idx))
                                .xsmall()
                                .ghost()
                                .icon(IconName::Copy)
                                .disabled(val_copy.is_empty())
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.copy_text(
                                        val_copy.clone(),
                                        &format!("`{key_label}`"),
                                        locale,
                                        cx,
                                    );
                                })),
                        ),
                );
            }
        }

        let kv_card = card(cx)
            .flex_none()
            .w_full()
            .p_3()
            .gap_2()
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .child(
                        row()
                            .gap_2()
                            .child(section_label(
                                tr(locale, "Query Parameters", "查询参数"),
                                &theme,
                            ))
                            .child(badge_pill(
                                match locale {
                                    Locale::En => format!("{} params", params.len()),
                                    Locale::ZhCn => format!("{} 项", params.len()),
                                },
                                theme.primary,
                                0.14,
                            )),
                    )
                    .child(muted(
                        tr(locale, "Parsed live from Input URL", "实时解析左侧输入 URL"),
                        cx,
                    )),
            )
            .child(
                column()
                    .w_full()
                    .gap_0()
                    .rounded(radius::PANEL)
                    .border_1()
                    .border_color(theme.border)
                    .overflow_hidden()
                    .bg(theme.table)
                    .child(
                        row()
                            .w_full()
                            .h(height::TABLE_HEADER)
                            .px_3()
                            .gap_3()
                            .bg(theme.table_head)
                            .text_size(text::CAPTION)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.table_head_foreground)
                            .child(div().w(px(28.)).flex_none().child("#"))
                            .child(
                                div()
                                    .w(px(190.))
                                    .flex_none()
                                    .child(tr(locale, "Key", "参数名")),
                            )
                            .child(div().flex_1().min_w_0().child(tr(
                                locale,
                                "Decoded Value",
                                "解码值",
                            )))
                            .child(div().w(px(26.)).flex_none()),
                    )
                    .child(kv_rows),
            );

        column()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap_3()
            .child(toolbar)
            .child(editors)
            .child(kv_card)
            .into_any_element()
    }

    fn render_base64_tab(&mut self, locale: Locale, cx: &mut Context<Self>) -> AnyElement {
        let Some(inputs) = &self.inputs else {
            return div().into_any_element();
        };
        let b64_in = inputs.b64_input.clone();
        let b64_out = inputs.b64_output.clone();
        let raw_in = b64_in.read(cx).value().to_string();
        let raw_out = b64_out.read(cx).value().to_string();
        let url_safe = self.b64_url_safe;
        let theme = cx.theme().clone();

        let in_for_enc = b64_in.clone();
        let out_for_enc = b64_out.clone();
        let in_for_dec = b64_in.clone();
        let out_for_dec = b64_out.clone();
        let in_for_swap = b64_in.clone();
        let out_for_swap = b64_out.clone();
        let in_for_clear = b64_in.clone();
        let out_for_clear = b64_out.clone();
        let out_copy = raw_out.clone();
        let out_copy_card = raw_out.clone();

        let mode_toggle = segment_group(cx)
            .child(
                segment_tab("tb-b64-std", tr(locale, "Standard", "标准"), !url_safe, cx).on_click(
                    cx.listener(|view, _, _, cx| {
                        view.b64_url_safe = false;
                        cx.notify();
                    }),
                ),
            )
            .child(
                segment_tab(
                    "tb-b64-urlsafe",
                    tr(locale, "URL-Safe", "URL 安全"),
                    url_safe,
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.b64_url_safe = true;
                    cx.notify();
                })),
            );

        let toolbar = row()
            .flex_none()
            .w_full()
            .flex_wrap()
            .justify_between()
            .gap_2()
            .child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(mode_toggle)
                    .child(
                        Button::new("tb-b64-encode")
                            .small()
                            .primary()
                            .label(tr(locale, "Encode", "编码"))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let src = in_for_enc.read(cx).value().to_string();
                                let encoded = base64_encode(&src, view.b64_url_safe);
                                out_for_enc.update(cx, |ed, cx| ed.set_value(encoded, window, cx));
                                view.b64_error = None;
                                view.b64_status = Some(
                                    if view.b64_url_safe {
                                        tr(locale, "Encoded (URL-Safe)", "已编码（URL 安全）")
                                    } else {
                                        tr(locale, "Encoded (Standard)", "已编码（标准）")
                                    }
                                    .to_owned(),
                                );
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("tb-b64-decode")
                            .small()
                            .outline()
                            .label(tr(locale, "Decode", "解码"))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let src = in_for_dec.read(cx).value().to_string();
                                match base64_decode(&src, view.b64_url_safe) {
                                    Ok(decoded) => {
                                        out_for_dec
                                            .update(cx, |ed, cx| ed.set_value(decoded, window, cx));
                                        view.b64_error = None;
                                        view.b64_status = Some(
                                            tr(locale, "Decoded UTF-8", "已解码 UTF-8").to_owned(),
                                        );
                                    }
                                    Err(err) => {
                                        view.b64_error = Some(err);
                                        view.b64_status = None;
                                    }
                                }
                                cx.notify();
                            })),
                    )
                    .when_some(self.b64_error.clone(), |r, err| {
                        r.child(badge_pill(err, theme.danger, 0.14))
                    })
                    .when(self.b64_error.is_none(), |r| {
                        r.when_some(self.b64_status.clone(), |r2, st| {
                            r2.child(badge_pill(st, theme.success, 0.14))
                        })
                    }),
            )
            .child(
                row()
                    .gap_1p5()
                    .child(
                        Button::new("tb-b64-swap")
                            .small()
                            .ghost()
                            .icon(IconName::ArrowLeftRight)
                            .label(tr(locale, "Swap", "交换"))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let a = in_for_swap.read(cx).value().to_string();
                                let b = out_for_swap.read(cx).value().to_string();
                                in_for_swap.update(cx, |ed, cx| ed.set_value(b, window, cx));
                                out_for_swap.update(cx, |ed, cx| ed.set_value(a, window, cx));
                                view.b64_error = None;
                                view.b64_status =
                                    Some(tr(locale, "Swapped", "已交换输入输出").to_owned());
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("tb-b64-copy")
                            .small()
                            .ghost()
                            .icon(IconName::Copy)
                            .label(tr(locale, "Copy", "复制"))
                            .disabled(out_copy.is_empty())
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.copy_text(
                                    out_copy.clone(),
                                    tr(locale, "Base64 output", "Base64 输出"),
                                    locale,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("tb-b64-clear")
                            .small()
                            .ghost()
                            .icon(IconName::Trash)
                            .label(tr(locale, "Clear", "清空"))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                in_for_clear
                                    .update(cx, |ed, cx| ed.set_value(String::new(), window, cx));
                                out_for_clear
                                    .update(cx, |ed, cx| ed.set_value(String::new(), window, cx));
                                view.b64_error = None;
                                view.b64_status = None;
                                cx.notify();
                            })),
                    ),
            );

        let editors = row()
            .flex_1()
            .min_h(px(260.))
            .w_full()
            .items_stretch()
            .gap_3()
            .child(
                card(cx)
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .p_3()
                    .gap_2()
                    .child(
                        row()
                            .flex_none()
                            .min_h(px(24.))
                            .justify_between()
                            .child(section_label(tr(locale, "Input", "输入"), &theme))
                            .child(
                                muted(byte_count_label(&raw_in, locale), cx).whitespace_nowrap(),
                            ),
                    )
                    .child(
                        div().flex_1().min_h(px(200.)).w_full().child(
                            Editor::new(&b64_in)
                                .h_full()
                                .small()
                                .font_features(tabular_figures()),
                        ),
                    ),
            )
            .child(
                card(cx)
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .p_3()
                    .gap_2()
                    .child(
                        row()
                            .flex_none()
                            .min_h(px(24.))
                            .justify_between()
                            .child(section_label(tr(locale, "Output", "输出"), &theme))
                            .child(
                                row()
                                    .gap_2()
                                    .child(
                                        muted(byte_count_label(&raw_out, locale), cx)
                                            .whitespace_nowrap(),
                                    )
                                    .child(
                                        Button::new("tb-b64-out-copy")
                                            .xsmall()
                                            .ghost()
                                            .icon(IconName::Copy)
                                            .disabled(out_copy_card.is_empty())
                                            .on_click(cx.listener(move |view, _, _, cx| {
                                                view.copy_text(
                                                    out_copy_card.clone(),
                                                    tr(locale, "Base64 output", "Base64 输出"),
                                                    locale,
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div().flex_1().min_h(px(200.)).w_full().child(
                            Editor::new(&b64_out)
                                .h_full()
                                .small()
                                .font_features(tabular_figures()),
                        ),
                    ),
            );

        column()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap_3()
            .child(toolbar)
            .child(editors)
            .into_any_element()
    }

    fn render_jwt_tab(
        &mut self,
        locale: Locale,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mode = self.jwt_mode;
        let mode_bar = segment_group(cx)
            .child(
                segment_tab(
                    "tb-jwt-mode-decode",
                    tr(locale, "Decode & Verify", "解析与验签"),
                    mode == JwtMode::Decode,
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.jwt_mode = JwtMode::Decode;
                    cx.notify();
                })),
            )
            .child(
                segment_tab(
                    "tb-jwt-mode-encode",
                    tr(locale, "Encode & Sign", "生成与签名"),
                    mode == JwtMode::Encode,
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.jwt_mode = JwtMode::Encode;
                    cx.notify();
                })),
            );

        match mode {
            JwtMode::Decode => self.render_jwt_decode(mode_bar, locale, window, cx),
            JwtMode::Encode => self.render_jwt_encode(mode_bar, locale, window, cx),
        }
    }

    fn render_jwt_decode(
        &mut self,
        mode_bar: Div,
        locale: Locale,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(inputs) = &self.inputs else {
            return div().into_any_element();
        };
        let token_ed = inputs.jwt_token_input.clone();
        let secret_in = inputs.jwt_decode_secret.clone();
        let header_ed = inputs.jwt_header_view.clone();
        let payload_ed = inputs.jwt_payload_view.clone();

        let raw_token = token_ed.read(cx).value().to_string();
        let secret = secret_in.read(cx).value().to_string();
        let decoded_res = if raw_token.trim().is_empty() {
            Err(tr(
                locale,
                "Paste a JWT (or `Bearer <token>`) to inspect header, claims and signature.",
                "粘贴 JWT（支持带 `Bearer ` 前缀）即可实时解析 Header、Claims 与签名状态。",
            )
            .to_owned())
        } else {
            decode_jwt(&raw_token)
        };

        let (header_text, payload_text) = match &decoded_res {
            Ok(d) => (d.header_json.clone(), d.payload_json.clone()),
            Err(_) => (String::new(), String::new()),
        };
        if self.synced_jwt_header != header_text {
            self.synced_jwt_header = header_text.clone();
            header_ed.update(cx, |ed, cx| ed.set_value(header_text.clone(), window, cx));
        }
        if self.synced_jwt_payload != payload_text {
            self.synced_jwt_payload = payload_text.clone();
            payload_ed.update(cx, |ed, cx| ed.set_value(payload_text.clone(), window, cx));
        }

        let sig_status = match (&decoded_res, secret.is_empty()) {
            (Ok(_), false) => Some(verify_jwt_hmac(&raw_token, &secret)),
            _ => None,
        };

        let theme = cx.theme().clone();
        let token_for_sample = token_ed.clone();
        let secret_for_sample = secret_in.clone();
        let token_copy = raw_token.clone();

        let top_bar = row()
            .flex_none()
            .w_full()
            .flex_wrap()
            .justify_between()
            .gap_2()
            .child(mode_bar)
            .child(
                row()
                    .gap_1p5()
                    .child(
                        Button::new("tb-jwt-load-sample")
                            .small()
                            .ghost()
                            .icon(IconName::RefreshCw)
                            .label(tr(locale, "Sample Token", "载入示例"))
                            .on_click(cx.listener(move |_, _, window, cx| {
                                let now = now_timestamp();
                                let hdr = default_jwt_header(JwtAlgorithm::Hs256);
                                let pl = default_jwt_payload(now.unix_seconds);
                                if let Ok(tok) =
                                    encode_jwt(&hdr, &pl, SAMPLE_JWT_SECRET, JwtAlgorithm::Hs256)
                                {
                                    token_for_sample.update(cx, |ed, cx| {
                                        ed.set_value(tok, window, cx);
                                    });
                                    secret_for_sample.update(cx, |inp, cx| {
                                        inp.set_value(SAMPLE_JWT_SECRET.to_owned(), window, cx);
                                    });
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        Button::new("tb-jwt-copy-token")
                            .small()
                            .ghost()
                            .icon(IconName::Copy)
                            .label(tr(locale, "Copy Token", "复制令牌"))
                            .disabled(token_copy.trim().is_empty())
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.copy_text(
                                    token_copy.clone(),
                                    tr(locale, "JWT token", "JWT 令牌"),
                                    locale,
                                    cx,
                                );
                            })),
                    ),
            );

        // Status pills row
        let mut pills = row().flex_wrap().gap_1p5();
        match &decoded_res {
            Ok(decoded) => {
                pills = pills.child(badge_pill(
                    format!("alg: {}", decoded.algorithm),
                    theme.primary,
                    0.15,
                ));
                match decoded.is_expired {
                    Some(false) => {
                        pills = pills.child(badge_pill(
                            tr(locale, "Valid", "有效 · 未过期"),
                            theme.success,
                            0.16,
                        ));
                    }
                    Some(true) => {
                        pills = pills.child(badge_pill(
                            tr(locale, "Expired", "已过期"),
                            theme.danger,
                            0.16,
                        ));
                    }
                    None => {
                        pills = pills.child(badge_pill(
                            tr(locale, "No exp claim", "无 exp 字段"),
                            theme.muted_foreground,
                            0.14,
                        ));
                    }
                }
                match &sig_status {
                    Some(Ok(true)) => {
                        pills = pills.child(badge_pill(
                            tr(locale, "Signature OK", "签名验证通过"),
                            theme.success,
                            0.16,
                        ));
                    }
                    Some(Ok(false)) => {
                        pills = pills.child(badge_pill(
                            tr(locale, "Invalid Signature", "签名不匹配"),
                            theme.danger,
                            0.16,
                        ));
                    }
                    Some(Err(reason)) => {
                        pills = pills.child(badge_pill(reason.clone(), theme.warning, 0.16));
                    }
                    None => {
                        pills = pills.child(badge_pill(
                            tr(locale, "Unverified (no secret)", "未验签（未填密钥）"),
                            theme.muted_foreground,
                            0.12,
                        ));
                    }
                }
                if let Some(iat) = decoded.issued_at {
                    pills = pills.child(badge_pill(
                        format!("iat: {}", format_unix_iso_utc(iat)),
                        theme.muted_foreground,
                        0.12,
                    ));
                }
                if let Some(exp) = decoded.expires_at {
                    let now_s = now_timestamp().unix_seconds;
                    let rel = format_relative_delta(exp, now_s, locale);
                    pills = pills.child(badge_pill(
                        format!("exp: {} ({rel})", format_unix_iso_utc(exp)),
                        if decoded.is_expired == Some(true) {
                            theme.danger
                        } else {
                            theme.info
                        },
                        0.13,
                    ));
                }
            }
            Err(err) => {
                pills = pills.child(badge_pill(err.clone(), theme.danger, 0.14));
            }
        }

        let token_card = card(cx)
            .flex_none()
            .w_full()
            .p_3()
            .gap_2()
            .child(
                row()
                    .w_full()
                    .flex_wrap()
                    .justify_between()
                    .gap_2()
                    .child(section_label(
                        tr(locale, "Encoded JWT Token", "JWT 令牌输入"),
                        &theme,
                    ))
                    .child(pills),
            )
            .child(
                div().w_full().h(px(86.)).child(
                    Editor::new(&token_ed)
                        .h_full()
                        .small()
                        .font_features(tabular_figures()),
                ),
            )
            .child(
                row()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_none()
                            .text_size(text::COMPACT)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.muted_foreground)
                            .child(tr(locale, "HMAC Secret", "HMAC 验签密钥")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&secret_in).small().cleanable(true)),
                    ),
            );

        let header_copy = header_text.clone();
        let payload_copy = payload_text.clone();
        let cards_row = row()
            .flex_1()
            .min_h(px(220.))
            .w_full()
            .items_stretch()
            .gap_3()
            .child(
                card(cx)
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .p_3()
                    .gap_2()
                    .child(
                        row()
                            .flex_none()
                            .min_h(px(24.))
                            .justify_between()
                            .child(
                                row()
                                    .gap_2()
                                    .child(section_label(
                                        tr(locale, "Header", "Header · 头部"),
                                        &theme,
                                    ))
                                    .child(muted("JOSE", cx)),
                            )
                            .child(
                                Button::new("tb-jwt-copy-header")
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::Copy)
                                    .label(tr(locale, "Copy", "复制"))
                                    .disabled(header_copy.is_empty())
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.copy_text(
                                            header_copy.clone(),
                                            tr(locale, "JWT header", "JWT Header"),
                                            locale,
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        div().flex_1().min_h(px(160.)).w_full().child(
                            Editor::new(&header_ed)
                                .h_full()
                                .small()
                                .readonly(true)
                                .font_features(tabular_figures()),
                        ),
                    ),
            )
            .child(
                card(cx)
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .p_3()
                    .gap_2()
                    .child(
                        row()
                            .flex_none()
                            .min_h(px(24.))
                            .justify_between()
                            .child(
                                row()
                                    .gap_2()
                                    .child(section_label(
                                        tr(locale, "Payload Claims", "Payload · 声明载荷"),
                                        &theme,
                                    ))
                                    .child(muted("JSON", cx)),
                            )
                            .child(
                                Button::new("tb-jwt-copy-payload")
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::Copy)
                                    .label(tr(locale, "Copy", "复制"))
                                    .disabled(payload_copy.is_empty())
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.copy_text(
                                            payload_copy.clone(),
                                            tr(locale, "JWT payload", "JWT Payload"),
                                            locale,
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        div().flex_1().min_h(px(160.)).w_full().child(
                            Editor::new(&payload_ed)
                                .h_full()
                                .small()
                                .readonly(true)
                                .font_features(tabular_figures()),
                        ),
                    ),
            );

        column()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap_3()
            .child(top_bar)
            .child(token_card)
            .child(cards_row)
            .into_any_element()
    }

    fn render_jwt_encode(
        &mut self,
        mode_bar: Div,
        locale: Locale,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(inputs) = &self.inputs else {
            return div().into_any_element();
        };
        let alg = self.jwt_encode_alg;
        let secret_in = inputs.jwt_encode_secret.clone();
        let header_ed = inputs.jwt_encode_header.clone();
        let payload_ed = inputs.jwt_encode_payload.clone();
        let output_ed = inputs.jwt_encode_output.clone();

        let secret = secret_in.read(cx).value().to_string();
        let header_raw = header_ed.read(cx).value().to_string();
        let payload_raw = payload_ed.read(cx).value().to_string();

        let encoded_res = encode_jwt(&header_raw, &payload_raw, &secret, alg);
        let generated_token = encoded_res.as_ref().cloned().unwrap_or_default();
        if self.synced_jwt_encoded != generated_token {
            self.synced_jwt_encoded = generated_token.clone();
            output_ed.update(cx, |ed, cx| {
                ed.set_value(generated_token.clone(), window, cx);
            });
        }

        let theme = cx.theme().clone();
        let mut alg_picker = segment_group(cx);
        for (idx, candidate) in JwtAlgorithm::ALL.into_iter().enumerate() {
            let header_for_alg = header_ed.clone();
            alg_picker = alg_picker.child(
                segment_tab(
                    ("tb-jwt-alg", idx),
                    candidate.as_str(),
                    alg == candidate,
                    cx,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.jwt_encode_alg = candidate;
                    let updated_hdr = default_jwt_header(candidate);
                    header_for_alg.update(cx, |ed, cx| {
                        ed.set_value(updated_hdr, window, cx);
                    });
                    cx.notify();
                })),
            );
        }

        let tok_for_decode = generated_token.clone();
        let secret_for_decode = secret.clone();
        let tok_for_copy = generated_token.clone();

        let top_bar = row()
            .flex_none()
            .w_full()
            .flex_wrap()
            .justify_between()
            .gap_2()
            .child(mode_bar)
            .child(
                row().flex_wrap().gap_2().child(alg_picker).child(
                    Button::new("tb-jwt-send-to-decode")
                        .small()
                        .primary()
                        .icon(IconName::ArrowUpRight)
                        .label(tr(locale, "Send to Decode", "发送到解析"))
                        .disabled(tok_for_decode.is_empty())
                        .on_click(cx.listener(move |view, _, window, cx| {
                            let token = tok_for_decode.clone();
                            let sec = if view.jwt_encode_alg == JwtAlgorithm::None {
                                String::new()
                            } else {
                                secret_for_decode.clone()
                            };
                            view.tab = ToolboxTab::Jwt;
                            view.jwt_mode = JwtMode::Decode;
                            if let Some(ins) = &view.inputs {
                                let t_in = ins.jwt_token_input.clone();
                                let s_in = ins.jwt_decode_secret.clone();
                                t_in.update(cx, |ed, cx| ed.set_value(token, window, cx));
                                s_in.update(cx, |inp, cx| inp.set_value(sec, window, cx));
                            }
                            cx.notify();
                        })),
                ),
            );

        let secret_bar = card(cx).flex_none().w_full().p_3().gap_2().child(
            row()
                .w_full()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .flex_none()
                        .text_size(text::COMPACT)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.muted_foreground)
                        .child(tr(locale, "Signing Secret", "签名密钥")),
                )
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(&secret_in)
                            .small()
                            .cleanable(true)
                            .disabled(alg == JwtAlgorithm::None),
                    ),
                )
                .when(alg == JwtAlgorithm::None, |r| {
                    r.child(badge_pill(
                        tr(locale, "Unsigned (`alg: none`)", "无签名（`alg: none`）"),
                        theme.warning,
                        0.15,
                    ))
                }),
        );

        let payload_for_refresh = payload_ed.clone();
        let editors_row = row()
            .flex_1()
            .min_h(px(190.))
            .w_full()
            .items_stretch()
            .gap_3()
            .child(
                card(cx)
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .p_3()
                    .gap_2()
                    .child(
                        row()
                            .flex_none()
                            .min_h(px(24.))
                            .justify_between()
                            .child(section_label(
                                tr(locale, "Header JSON", "Header JSON"),
                                &theme,
                            ))
                            .child(badge_pill(alg.as_str(), theme.primary, 0.14)),
                    )
                    .child(
                        div().flex_1().min_h(px(140.)).w_full().child(
                            Editor::new(&header_ed)
                                .h_full()
                                .small()
                                .font_features(tabular_figures()),
                        ),
                    ),
            )
            .child(
                card(cx)
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .p_3()
                    .gap_2()
                    .child(
                        row()
                            .flex_none()
                            .min_h(px(24.))
                            .justify_between()
                            .child(section_label(
                                tr(locale, "Payload JSON", "Payload JSON"),
                                &theme,
                            ))
                            .child(
                                Button::new("tb-jwt-refresh-claims")
                                    .xsmall()
                                    .ghost()
                                    .icon(IconName::Clock)
                                    .label(tr(locale, "Reset +2h", "重置 +2h"))
                                    .on_click(cx.listener(move |_, _, window, cx| {
                                        let now = now_timestamp();
                                        let fresh = default_jwt_payload(now.unix_seconds);
                                        payload_for_refresh.update(cx, |ed, cx| {
                                            ed.set_value(fresh, window, cx);
                                        });
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        div().flex_1().min_h(px(140.)).w_full().child(
                            Editor::new(&payload_ed)
                                .h_full()
                                .small()
                                .font_features(tabular_figures()),
                        ),
                    ),
            );

        let output_card = card(cx)
            .flex_none()
            .w_full()
            .p_3()
            .gap_2()
            .child(
                row()
                    .w_full()
                    .flex_wrap()
                    .justify_between()
                    .gap_2()
                    .child(
                        row()
                            .gap_2()
                            .child(section_label(
                                tr(locale, "Generated JWT", "生成的 JWT"),
                                &theme,
                            ))
                            .child(match &encoded_res {
                                Ok(_) => badge_pill(
                                    match locale {
                                        Locale::En => format!("Signed · {}", alg.as_str()),
                                        Locale::ZhCn => format!("已生成 · {}", alg.as_str()),
                                    },
                                    theme.success,
                                    0.15,
                                ),
                                Err(err) => badge_pill(err.clone(), theme.danger, 0.14),
                            }),
                    )
                    .child(
                        Button::new("tb-jwt-copy-generated")
                            .xsmall()
                            .outline()
                            .icon(IconName::Copy)
                            .label(tr(locale, "Copy JWT", "复制 JWT"))
                            .disabled(tok_for_copy.is_empty())
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.copy_text(
                                    tok_for_copy.clone(),
                                    tr(locale, "generated JWT", "生成的 JWT"),
                                    locale,
                                    cx,
                                );
                            })),
                    ),
            )
            .child(
                div().w_full().h(px(84.)).child(
                    Editor::new(&output_ed)
                        .h_full()
                        .small()
                        .readonly(true)
                        .font_features(tabular_figures()),
                ),
            );

        column()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap_3()
            .child(top_bar)
            .child(secret_bar)
            .child(editors_row)
            .child(output_card)
            .into_any_element()
    }

    fn render_json_tab(&mut self, locale: Locale, cx: &mut Context<Self>) -> AnyElement {
        let Some(inputs) = &self.inputs else {
            return div().into_any_element();
        };
        let json_in = inputs.json_input.clone();
        let json_out = inputs.json_output.clone();
        let raw_in = json_in.read(cx).value().to_string();
        let raw_out = json_out.read(cx).value().to_string();
        let theme = cx.theme().clone();

        let validation = if raw_in.trim().is_empty() {
            None
        } else {
            Some(json_minify(&raw_in).map(|_| ()))
        };

        let in_pretty = json_in.clone();
        let out_pretty = json_out.clone();
        let in_min = json_in.clone();
        let out_min = json_out.clone();
        let in_esc = json_in.clone();
        let out_esc = json_out.clone();
        let in_unesc = json_in.clone();
        let out_unesc = json_out.clone();
        let in_swap = json_in.clone();
        let out_swap = json_out.clone();
        let in_clear = json_in.clone();
        let out_clear = json_out.clone();
        let out_copy = raw_out.clone();
        let out_copy_card = raw_out.clone();

        let toolbar = row()
            .flex_none()
            .w_full()
            .flex_wrap()
            .justify_between()
            .gap_2()
            .child(
                row()
                    .flex_wrap()
                    .gap_1p5()
                    .child(
                        Button::new("tb-json-pretty")
                            .small()
                            .primary()
                            .label(tr(locale, "Pretty (2sp)", "美化 (2空格)"))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let src = in_pretty.read(cx).value().to_string();
                                match json_pretty(&src) {
                                    Ok(pretty) => {
                                        out_pretty
                                            .update(cx, |ed, cx| ed.set_value(pretty, window, cx));
                                        view.json_error = None;
                                        view.json_status = Some(
                                            tr(locale, "Pretty (2 spaces)", "已美化（2 空格）")
                                                .to_owned(),
                                        );
                                    }
                                    Err(err) => {
                                        view.json_error = Some(err);
                                        view.json_status = None;
                                    }
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("tb-json-minify")
                            .small()
                            .outline()
                            .label(tr(locale, "Minify", "压缩"))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let src = in_min.read(cx).value().to_string();
                                match json_minify(&src) {
                                    Ok(min) => {
                                        out_min.update(cx, |ed, cx| ed.set_value(min, window, cx));
                                        view.json_error = None;
                                        view.json_status =
                                            Some(tr(locale, "Minified", "已压缩").to_owned());
                                    }
                                    Err(err) => {
                                        view.json_error = Some(err);
                                        view.json_status = None;
                                    }
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("tb-json-escape")
                            .small()
                            .outline()
                            .label(tr(locale, "Escape", "转义"))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let src = in_esc.read(cx).value().to_string();
                                let escaped = json_escape_string(&src);
                                out_esc.update(cx, |ed, cx| ed.set_value(escaped, window, cx));
                                view.json_error = None;
                                view.json_status =
                                    Some(tr(locale, "Escaped string", "已转义为字符串").to_owned());
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("tb-json-unescape")
                            .small()
                            .outline()
                            .label(tr(locale, "Unescape", "反转义"))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let src = in_unesc.read(cx).value().to_string();
                                match json_unescape_string(&src) {
                                    Ok(unescaped) => {
                                        out_unesc.update(cx, |ed, cx| {
                                            ed.set_value(unescaped, window, cx);
                                        });
                                        view.json_error = None;
                                        view.json_status =
                                            Some(tr(locale, "Unescaped", "已反转义").to_owned());
                                    }
                                    Err(err) => {
                                        view.json_error = Some(err);
                                        view.json_status = None;
                                    }
                                }
                                cx.notify();
                            })),
                    )
                    .child(match (&self.json_error, &validation) {
                        (Some(err), _) => badge_pill(err.clone(), theme.danger, 0.14),
                        (None, Some(Ok(()))) => {
                            badge_pill(tr(locale, "Valid JSON", "有效 JSON"), theme.success, 0.15)
                        }
                        (None, Some(Err(err))) => badge_pill(err.clone(), theme.danger, 0.14),
                        (None, None) => {
                            badge_pill(tr(locale, "Empty", "空输入"), theme.muted_foreground, 0.12)
                        }
                    })
                    .when(self.json_error.is_none(), |r| {
                        r.when_some(self.json_status.clone(), |r2, st| {
                            r2.child(badge_pill(st, theme.primary, 0.12))
                        })
                    }),
            )
            .child(
                row()
                    .gap_1p5()
                    .child(
                        Button::new("tb-json-swap")
                            .small()
                            .ghost()
                            .icon(IconName::ArrowLeftRight)
                            .label(tr(locale, "Swap", "交换"))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let a = in_swap.read(cx).value().to_string();
                                let b = out_swap.read(cx).value().to_string();
                                in_swap.update(cx, |ed, cx| ed.set_value(b, window, cx));
                                out_swap.update(cx, |ed, cx| ed.set_value(a, window, cx));
                                view.json_error = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("tb-json-copy")
                            .small()
                            .ghost()
                            .icon(IconName::Copy)
                            .label(tr(locale, "Copy", "复制"))
                            .disabled(out_copy.is_empty())
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.copy_text(
                                    out_copy.clone(),
                                    tr(locale, "JSON output", "JSON 输出"),
                                    locale,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        Button::new("tb-json-clear")
                            .small()
                            .ghost()
                            .icon(IconName::Trash)
                            .label(tr(locale, "Clear", "清空"))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                in_clear
                                    .update(cx, |ed, cx| ed.set_value(String::new(), window, cx));
                                out_clear
                                    .update(cx, |ed, cx| ed.set_value(String::new(), window, cx));
                                view.json_error = None;
                                view.json_status = None;
                                cx.notify();
                            })),
                    ),
            );

        let editors = row()
            .flex_1()
            .min_h(px(260.))
            .w_full()
            .items_stretch()
            .gap_3()
            .child(
                card(cx)
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .p_3()
                    .gap_2()
                    .child(
                        row()
                            .flex_none()
                            .min_h(px(24.))
                            .justify_between()
                            .child(section_label(tr(locale, "Input", "输入"), &theme))
                            .child(
                                muted(byte_count_label(&raw_in, locale), cx).whitespace_nowrap(),
                            ),
                    )
                    .child(
                        div().flex_1().min_h(px(200.)).w_full().child(
                            Editor::new(&json_in)
                                .h_full()
                                .small()
                                .font_features(tabular_figures()),
                        ),
                    ),
            )
            .child(
                card(cx)
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .p_3()
                    .gap_2()
                    .child(
                        row()
                            .flex_none()
                            .min_h(px(24.))
                            .justify_between()
                            .child(section_label(tr(locale, "Output", "输出"), &theme))
                            .child(
                                row()
                                    .gap_2()
                                    .child(
                                        muted(byte_count_label(&raw_out, locale), cx)
                                            .whitespace_nowrap(),
                                    )
                                    .child(
                                        Button::new("tb-json-out-copy")
                                            .xsmall()
                                            .ghost()
                                            .icon(IconName::Copy)
                                            .disabled(out_copy_card.is_empty())
                                            .on_click(cx.listener(move |view, _, _, cx| {
                                                view.copy_text(
                                                    out_copy_card.clone(),
                                                    tr(locale, "JSON output", "JSON 输出"),
                                                    locale,
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        div().flex_1().min_h(px(200.)).w_full().child(
                            Editor::new(&json_out)
                                .h_full()
                                .small()
                                .font_features(tabular_figures()),
                        ),
                    ),
            );

        column()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap_3()
            .child(toolbar)
            .child(editors)
            .into_any_element()
    }

    fn render_hash_time_tab(&mut self, locale: Locale, cx: &mut Context<Self>) -> AnyElement {
        let Some(inputs) = &self.inputs else {
            return div().into_any_element();
        };
        let ts_in = inputs.ts_input.clone();
        let hash_ed = inputs.hash_input.clone();
        let hash_sec = inputs.hash_secret.clone();

        let raw_ts = ts_in.read(cx).value().to_string();
        let ts_res = resolve_timestamp(&raw_ts, self.ts_unit);
        let tz = TZ_PRESETS
            .get(self.tz_index)
            .copied()
            .unwrap_or(TZ_PRESETS[0]);
        let theme = cx.theme().clone();

        let unit_picker = segment_group(cx)
            .child(
                segment_tab(
                    "tb-ts-auto",
                    tr(locale, "Auto", "自动"),
                    self.ts_unit == TimestampUnit::Auto,
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.ts_unit = TimestampUnit::Auto;
                    cx.notify();
                })),
            )
            .child(
                segment_tab(
                    "tb-ts-sec",
                    tr(locale, "Seconds (s)", "秒 (s)"),
                    self.ts_unit == TimestampUnit::Seconds,
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.ts_unit = TimestampUnit::Seconds;
                    cx.notify();
                })),
            )
            .child(
                segment_tab(
                    "tb-ts-ms",
                    tr(locale, "Millis (ms)", "毫秒 (ms)"),
                    self.ts_unit == TimestampUnit::Millis,
                    cx,
                )
                .on_click(cx.listener(|view, _, _, cx| {
                    view.ts_unit = TimestampUnit::Millis;
                    cx.notify();
                })),
            );

        let mut tz_picker = segment_group(cx);
        for (idx, preset) in TZ_PRESETS.into_iter().enumerate() {
            tz_picker = tz_picker.child(
                segment_tab(("tb-tz", idx), preset.label, self.tz_index == idx, cx).on_click(
                    cx.listener(move |view, _, _, cx| {
                        view.tz_index = idx;
                        cx.notify();
                    }),
                ),
            );
        }

        let ts_for_now = ts_in.clone();
        let ts_tiles = match &ts_res {
            Ok(info) => {
                let sec_str = info.unix_seconds.to_string();
                let ms_str = info.unix_millis.to_string();
                let utc_str = info.iso_utc.clone();
                let local_str = format_unix_with_offset(info.unix_millis, tz.offset_minutes);
                let rel =
                    format_relative_delta(info.unix_seconds, now_timestamp().unix_seconds, locale);

                column()
                    .w_full()
                    .gap_2()
                    .child(
                        row()
                            .w_full()
                            .gap_2p5()
                            .child(self.render_copy_tile(
                                "tb-ts-copy-s",
                                tr(locale, "Unix Seconds (s)", "Unix 时间戳（秒）"),
                                sec_str,
                                Some(rel),
                                locale,
                                &theme,
                                cx,
                            ))
                            .child(self.render_copy_tile(
                                "tb-ts-copy-ms",
                                tr(locale, "Unix Milliseconds (ms)", "Unix 时间戳（毫秒）"),
                                ms_str,
                                None,
                                locale,
                                &theme,
                                cx,
                            )),
                    )
                    .child(
                        row()
                            .w_full()
                            .gap_2p5()
                            .child(self.render_copy_tile(
                                "tb-ts-copy-utc",
                                tr(locale, "ISO-8601 (UTC)", "ISO-8601 (UTC)"),
                                utc_str,
                                None,
                                locale,
                                &theme,
                                cx,
                            ))
                            .child(self.render_copy_tile(
                                "tb-ts-copy-local",
                                match locale {
                                    Locale::En => format!("Zone Time ({})", tz.label),
                                    Locale::ZhCn => format!("目标时区（{}）", tz.label),
                                },
                                local_str,
                                None,
                                locale,
                                &theme,
                                cx,
                            )),
                    )
            }
            Err(err) => column().w_full().child(
                div()
                    .px_3()
                    .py_2()
                    .rounded(radius::PANEL)
                    .bg(theme.danger.opacity(0.1))
                    .border_1()
                    .border_color(theme.danger.opacity(0.3))
                    .text_size(text::COMPACT)
                    .text_color(theme.danger)
                    .child(err.clone()),
            ),
        };

        let timestamp_card = card(cx)
            .flex_none()
            .w_full()
            .p_3p5()
            .gap_2p5()
            .child(
                row()
                    .w_full()
                    .flex_wrap()
                    .justify_between()
                    .gap_2()
                    .child(
                        row()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(16.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        Icon::new(IconName::Clock)
                                            .small()
                                            .text_color(theme.primary),
                                    ),
                            )
                            .child(section_label(
                                tr(locale, "Timestamp Converter", "时间戳转换"),
                                &theme,
                            )),
                    )
                    .child(
                        row()
                            .flex_wrap()
                            .gap_2()
                            .child(unit_picker)
                            .child(tz_picker),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&ts_in).small().cleanable(true)),
                    )
                    .child(
                        Button::new("tb-ts-now")
                            .small()
                            .primary()
                            .icon(IconName::Clock)
                            .label(tr(locale, "Now", "当前时间"))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let now = now_timestamp();
                                let value = match view.ts_unit {
                                    TimestampUnit::Millis => now.unix_millis.to_string(),
                                    TimestampUnit::Auto | TimestampUnit::Seconds => {
                                        now.unix_seconds.to_string()
                                    }
                                };
                                ts_for_now.update(cx, |inp, cx| inp.set_value(value, window, cx));
                                cx.notify();
                            })),
                    ),
            )
            .child(ts_tiles);

        // Hash & HMAC section
        let hash_text = hash_ed.read(cx).value().to_string();
        let hmac_key = hash_sec.read(cx).value().to_string();
        let sha256 = sha256_digest(hash_text.as_bytes());
        let sha512 = sha512_digest(hash_text.as_bytes());
        let hmac256 = (!hmac_key.is_empty())
            .then(|| hmac_sha256_digest(hmac_key.as_bytes(), hash_text.as_bytes()));
        let hmac512 = (!hmac_key.is_empty())
            .then(|| hmac_sha512_digest(hmac_key.as_bytes(), hash_text.as_bytes()));

        let hash_rows = column()
            .w_full()
            .gap_0()
            .rounded(radius::PANEL)
            .border_1()
            .border_color(theme.border)
            .bg(theme.table)
            .overflow_hidden()
            .child(self.render_digest_row(0, "SHA-256", Some(&sha256), false, locale, &theme, cx))
            .child(self.render_digest_row(1, "SHA-512", Some(&sha512), true, locale, &theme, cx))
            .child(self.render_digest_row(
                2,
                "HMAC-SHA256",
                hmac256.as_ref(),
                true,
                locale,
                &theme,
                cx,
            ))
            .child(self.render_digest_row(
                3,
                "HMAC-SHA512",
                hmac512.as_ref(),
                true,
                locale,
                &theme,
                cx,
            ));

        let hash_card = card(cx)
            .flex_none()
            .w_full()
            .p_3p5()
            .gap_2p5()
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .child(
                        row()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(16.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        Icon::new(IconName::Shield)
                                            .small()
                                            .text_color(theme.primary),
                                    ),
                            )
                            .child(section_label(
                                tr(locale, "Hash & HMAC", "哈希与 HMAC"),
                                &theme,
                            )),
                    )
                    .child(muted(byte_count_label(&hash_text, locale), cx).whitespace_nowrap()),
            )
            .child(
                div().w_full().h(px(88.)).child(
                    Editor::new(&hash_ed)
                        .h_full()
                        .small()
                        .font_features(tabular_figures()),
                ),
            )
            .child(
                row()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_none()
                            .text_size(text::COMPACT)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.muted_foreground)
                            .child(tr(locale, "HMAC Secret", "HMAC 密钥")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&hash_sec).small().cleanable(true)),
                    ),
            )
            .child(hash_rows);

        column()
            .id("tb-hash-time-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .gap_3()
            .pr_1()
            .child(timestamp_card)
            .child(hash_card)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_copy_tile(
        &self,
        id: &'static str,
        title: impl Into<SharedString>,
        value: String,
        subtitle: Option<String>,
        locale: Locale,
        theme: &gpui_kit::component::theme::Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let title_shared: SharedString = title.into();
        let copy_label = title_shared.to_string();
        let copy_val = value.clone();
        column()
            .flex_1()
            .min_w_0()
            .gap_1()
            .px_3()
            .py_2()
            .rounded(radius::PANEL)
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .child(
                row()
                    .w_full()
                    .min_h(px(20.))
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_size(text::CAPTION)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.muted_foreground)
                            .whitespace_nowrap()
                            .child(title_shared),
                    )
                    .when_some(subtitle, |r, sub| {
                        r.child(badge_pill(sub, theme.info, 0.13))
                    }),
            )
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .gap_2()
                    .child(
                        data_text(value, cx)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(text::BODY)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.foreground),
                    )
                    .child(
                        Button::new(id)
                            .xsmall()
                            .ghost()
                            .icon(IconName::Copy)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.copy_text(copy_val.clone(), &copy_label, locale, cx);
                            })),
                    ),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_digest_row(
        &self,
        idx: usize,
        algo: &'static str,
        digest: Option<&vela_domain::HashDigest>,
        border_top: bool,
        locale: Locale,
        theme: &gpui_kit::component::theme::Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let bg = if idx % 2 == 1 {
            theme.table_even
        } else {
            theme.table
        };
        let mut container = column()
            .w_full()
            .px_3()
            .py_2()
            .gap_1p5()
            .bg(bg)
            .when(border_top, |d| {
                d.border_t_1().border_color(theme.table_row_border)
            });

        if let Some(d) = digest {
            let hex_copy = d.hex.clone();
            let b64_copy = d.base64.clone();
            let hex_label = div()
                .flex_none()
                .w(px(38.))
                .py_0p5()
                .rounded(radius::BADGE)
                .bg(theme.secondary)
                .flex()
                .items_center()
                .justify_center()
                .text_size(text::BADGE)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child("HEX");
            let b64_label = div()
                .flex_none()
                .w(px(38.))
                .py_0p5()
                .rounded(radius::BADGE)
                .bg(theme.secondary)
                .flex()
                .items_center()
                .justify_center()
                .text_size(text::BADGE)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child("B64");
            container = container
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
                                    data_text(algo, cx)
                                        .w(px(108.))
                                        .flex_none()
                                        .text_size(text::COMPACT)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.primary),
                                )
                                .child(hex_label)
                                .child(
                                    data_text(d.hex.clone(), cx)
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(text::CAPTION)
                                        .text_color(theme.foreground),
                                ),
                        )
                        .child(
                            Button::new(("tb-digest-hex", idx))
                                .xsmall()
                                .ghost()
                                .icon(IconName::Copy)
                                .tooltip(tr(locale, "Copy HEX digest", "复制 HEX 摘要"))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.copy_text(
                                        hex_copy.clone(),
                                        &format!("{algo} (HEX)"),
                                        locale,
                                        cx,
                                    );
                                })),
                        ),
                )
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
                                .child(div().w(px(108.)).flex_none())
                                .child(b64_label)
                                .child(
                                    data_text(d.base64.clone(), cx)
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(text::CAPTION)
                                        .text_color(theme.muted_foreground),
                                ),
                        )
                        .child(
                            Button::new(("tb-digest-b64", idx))
                                .xsmall()
                                .ghost()
                                .icon(IconName::Copy)
                                .tooltip(tr(locale, "Copy Base64 digest", "复制 Base64 摘要"))
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.copy_text(
                                        b64_copy.clone(),
                                        &format!("{algo} (B64)"),
                                        locale,
                                        cx,
                                    );
                                })),
                        ),
                );
        } else {
            container = container.child(
                row()
                    .w_full()
                    .gap_2()
                    .child(
                        data_text(algo, cx)
                            .w(px(108.))
                            .flex_none()
                            .text_size(text::COMPACT)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.muted_foreground),
                    )
                    .child(muted(
                        tr(
                            locale,
                            "Enter an HMAC secret above to compute signature.",
                            "在上方输入 HMAC 密钥后实时计算签名。",
                        ),
                        cx,
                    )),
            );
        }

        container
    }
}

impl Render for ToolboxView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        self.ensure_inputs(locale, window, cx);
        let theme = cx.theme().clone();

        let mut tabs = segment_group(cx);
        for (tab, id, label) in [
            (ToolboxTab::Url, "tb-tab-url", tr(locale, "URL", "URL")),
            (
                ToolboxTab::Base64,
                "tb-tab-base64",
                tr(locale, "Base64", "Base64"),
            ),
            (ToolboxTab::Jwt, "tb-tab-jwt", tr(locale, "JWT", "JWT")),
            (ToolboxTab::Json, "tb-tab-json", tr(locale, "JSON", "JSON")),
            (
                ToolboxTab::HashTime,
                "tb-tab-hash-time",
                tr(locale, "Hash & Time", "哈希与时间"),
            ),
        ] {
            tabs = tabs.child(
                segment_tab(id, label, self.tab == tab, cx).on_click(cx.listener(
                    move |view, _, _, cx| {
                        view.tab = tab;
                        cx.notify();
                    },
                )),
            );
        }

        let header = row()
            .flex_none()
            .w_full()
            .flex_wrap()
            .justify_between()
            .gap_2()
            .child(tabs)
            .child(
                row()
                    .gap_1p5()
                    .px_2p5()
                    .py_1()
                    .rounded(radius::CONTROL)
                    .bg(theme.secondary)
                    .child(
                        Icon::new(IconName::Shield)
                            .xsmall()
                            .text_color(theme.success),
                    )
                    .child(
                        div()
                            .text_size(text::CAPTION)
                            .text_color(theme.muted_foreground)
                            .child(tr(locale, "Local · Offline", "纯本地计算 · 离线可用")),
                    ),
            );

        let body = match self.tab {
            ToolboxTab::Url => self.render_url_tab(locale, cx),
            ToolboxTab::Base64 => self.render_base64_tab(locale, cx),
            ToolboxTab::Jwt => self.render_jwt_tab(locale, window, cx),
            ToolboxTab::Json => self.render_json_tab(locale, cx),
            ToolboxTab::HashTime => self.render_hash_time_tab(locale, cx),
        };

        column()
            .size_full()
            .min_h_0()
            .gap_3()
            .child(header)
            .child(body)
    }
}

fn make_live_editor(
    subscriptions: &mut Vec<Subscription>,
    window: &mut Window,
    cx: &mut Context<ToolboxView>,
    lang: Option<&str>,
    initial: String,
) -> Entity<EditorState> {
    let entity = cx.new(|cx| {
        let st = EditorState::new(window, cx).default_value(initial);
        if let Some(l) = lang {
            st.language(l)
        } else {
            st
        }
    });
    subscriptions.push(cx.subscribe(&entity, |view, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            view.url_error = None;
            view.b64_error = None;
            view.json_error = None;
            cx.notify();
        }
    }));
    entity
}

fn make_live_input(
    subscriptions: &mut Vec<Subscription>,
    window: &mut Window,
    cx: &mut Context<ToolboxView>,
    initial: String,
) -> Entity<InputState> {
    let entity = cx.new(|cx| InputState::new(window, cx).default_value(initial));
    subscriptions.push(cx.subscribe(&entity, |_, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    }));
    entity
}

fn make_readonly_editor(
    window: &mut Window,
    cx: &mut Context<ToolboxView>,
    lang: Option<&str>,
    initial: String,
) -> Entity<EditorState> {
    cx.new(|cx| {
        let st = EditorState::new(window, cx).default_value(initial);
        if let Some(l) = lang {
            st.language(l)
        } else {
            st
        }
    })
}

fn tr(locale: Locale, en: &'static str, zh: &'static str) -> &'static str {
    match locale {
        Locale::En => en,
        Locale::ZhCn => zh,
    }
}

fn section_label(label: &'static str, theme: &gpui_kit::component::theme::Theme) -> Div {
    div()
        .text_size(text::SECTION)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.foreground)
        .child(label)
}

fn badge_pill(label: impl Into<SharedString>, color: Hsla, bg_opacity: f32) -> Div {
    div()
        .flex_none()
        .px_2()
        .py_0p5()
        .rounded(radius::BADGE)
        .bg(color.opacity(bg_opacity))
        .text_size(text::BADGE)
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .whitespace_nowrap()
        .child(label.into())
}

fn char_count_label(s: &str, locale: Locale) -> String {
    let chars = s.chars().count();
    match locale {
        Locale::En => format!("{chars} chars"),
        Locale::ZhCn => format!("{chars} 字符"),
    }
}

fn byte_count_label(s: &str, locale: Locale) -> String {
    let bytes = s.len();
    match locale {
        Locale::En => format!("{bytes} bytes"),
        Locale::ZhCn => format!("{bytes} 字节"),
    }
}

fn parse_initial_tab(raw: &str) -> (ToolboxTab, JwtMode) {
    match raw.trim().to_ascii_lowercase().as_str() {
        "jwt" | "jwt-decode" => (ToolboxTab::Jwt, JwtMode::Decode),
        "jwt-sign" | "jwt-encode" | "sign" => (ToolboxTab::Jwt, JwtMode::Encode),
        "base64" | "b64" => (ToolboxTab::Base64, JwtMode::Decode),
        "json" => (ToolboxTab::Json, JwtMode::Decode),
        "hash" | "hmac" | "time" | "timestamp" | "hash-time" => {
            (ToolboxTab::HashTime, JwtMode::Decode)
        }
        _ => (ToolboxTab::Url, JwtMode::Decode),
    }
}

fn default_jwt_header(alg: JwtAlgorithm) -> String {
    format!(
        "{{\n  \"alg\": \"{}\",\n  \"typ\": \"JWT\"\n}}",
        alg.as_str()
    )
}

fn default_jwt_payload(now_secs: i64) -> String {
    let iat = now_secs.saturating_sub(300);
    let exp = now_secs.saturating_add(7200);
    format!(
        "{{\n  \"sub\": \"usr_vela_01\",\n  \"name\": \"Vela Developer\",\n  \"role\": \"admin\",\n  \"scope\": \"capture:read rules:write\",\n  \"iss\": \"https://auth.vela.dev\",\n  \"iat\": {iat},\n  \"exp\": {exp}\n}}"
    )
}

fn resolve_timestamp(raw: &str, unit: TimestampUnit) -> Result<TimestampInfo, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Enter a Unix timestamp or ISO-8601 date string".to_owned());
    }
    match unit {
        TimestampUnit::Auto => parse_timestamp_input(trimmed),
        TimestampUnit::Seconds => {
            if let Ok(num) = trimmed.parse::<i64>() {
                Ok(timestamp_from_unix(num, false))
            } else {
                parse_timestamp_input(trimmed)
            }
        }
        TimestampUnit::Millis => {
            if let Ok(num) = trimmed.parse::<i64>() {
                Ok(timestamp_from_unix(num, true))
            } else {
                parse_timestamp_input(trimmed)
            }
        }
    }
}

fn format_unix_with_offset(unix_millis: i64, offset_minutes: i64) -> String {
    if offset_minutes == 0 {
        return format_unix_millis_iso_utc(unix_millis);
    }
    let shifted = unix_millis.saturating_add(offset_minutes.saturating_mul(60_000));
    let base = format_unix_millis_iso_utc(shifted);
    let trimmed = base.strip_suffix('Z').unwrap_or(&base);
    let sign = if offset_minutes >= 0 { '+' } else { '-' };
    let abs_mins = offset_minutes.unsigned_abs();
    let hours = abs_mins / 60;
    let mins = abs_mins % 60;
    format!("{trimmed}{sign}{hours:02}:{mins:02}")
}

fn format_relative_delta(target_secs: i64, now_secs: i64, locale: Locale) -> String {
    let diff = target_secs.saturating_sub(now_secs);
    let abs = diff.unsigned_abs();
    if abs < 5 {
        return tr(locale, "just now", "刚刚").to_owned();
    }
    let span = if abs < 60 {
        format!("{abs}s")
    } else if abs < 3600 {
        format!("{}m {}s", abs / 60, abs % 60)
    } else if abs < 86_400 {
        format!("{}h {}m", abs / 3600, (abs % 3600) / 60)
    } else {
        format!("{}d {}h", abs / 86_400, (abs % 86_400) / 3600)
    };
    if diff >= 0 {
        match locale {
            Locale::En => format!("in {span}"),
            Locale::ZhCn => format!("{span} 后"),
        }
    } else {
        match locale {
            Locale::En => format!("{span} ago"),
            Locale::ZhCn => format!("{span} 前"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        JwtMode, SAMPLE_JWT_SECRET, TimestampUnit, ToolboxTab, default_jwt_header,
        default_jwt_payload, format_relative_delta, format_unix_with_offset, parse_initial_tab,
        resolve_timestamp,
    };
    use crate::i18n::Locale;
    use vela_domain::{JwtAlgorithm, encode_jwt, verify_jwt_hmac};

    #[test]
    fn initial_tab_env_parsing() {
        assert_eq!(parse_initial_tab("jwt"), (ToolboxTab::Jwt, JwtMode::Decode));
        assert_eq!(
            parse_initial_tab("jwt-sign"),
            (ToolboxTab::Jwt, JwtMode::Encode)
        );
        assert_eq!(
            parse_initial_tab("base64"),
            (ToolboxTab::Base64, JwtMode::Decode)
        );
        assert_eq!(
            parse_initial_tab("JSON"),
            (ToolboxTab::Json, JwtMode::Decode)
        );
        assert_eq!(
            parse_initial_tab("hash"),
            (ToolboxTab::HashTime, JwtMode::Decode)
        );
        assert_eq!(parse_initial_tab(""), (ToolboxTab::Url, JwtMode::Decode));
    }

    #[test]
    fn sample_jwt_round_trips_and_verifies() {
        let now = 1_765_800_000i64;
        let header = default_jwt_header(JwtAlgorithm::Hs256);
        let payload = default_jwt_payload(now);
        let token = encode_jwt(&header, &payload, SAMPLE_JWT_SECRET, JwtAlgorithm::Hs256);
        assert!(token.is_ok());
        if let Ok(tok) = token {
            let decoded = vela_domain::decode_jwt_at(&tok, now);
            assert!(decoded.is_ok());
            if let Ok(info) = decoded {
                assert_eq!(info.algorithm, "HS256");
                assert_eq!(info.is_expired, Some(false));
                assert_eq!(info.issued_at, Some(now - 300));
                assert_eq!(info.expires_at, Some(now + 7200));
            }
            assert_eq!(verify_jwt_hmac(&tok, SAMPLE_JWT_SECRET), Ok(true));
            assert_eq!(verify_jwt_hmac(&tok, "wrong-secret"), Ok(false));
        }
    }

    #[test]
    fn timestamp_unit_and_offset_formatting() {
        let sec = resolve_timestamp("1700000000", TimestampUnit::Seconds);
        assert!(sec.is_ok());
        if let Ok(info) = sec {
            assert_eq!(info.unix_seconds, 1_700_000_000);
            assert_eq!(info.unix_millis, 1_700_000_000_000);
            assert_eq!(info.iso_utc, "2023-11-14T22:13:20.000Z");
            assert_eq!(
                format_unix_with_offset(info.unix_millis, 8 * 60),
                "2023-11-15T06:13:20.000+08:00"
            );
            assert_eq!(
                format_unix_with_offset(info.unix_millis, -5 * 60),
                "2023-11-14T17:13:20.000-05:00"
            );
        }
        let ms = resolve_timestamp("1700000000500", TimestampUnit::Millis);
        assert!(ms.is_ok());
        if let Ok(info) = ms {
            assert_eq!(info.unix_seconds, 1_700_000_000);
            assert_eq!(info.unix_millis, 1_700_000_000_500);
        }
    }

    #[test]
    fn relative_delta_formatting_bilingual() {
        assert_eq!(format_relative_delta(1002, 1000, Locale::En), "just now");
        assert_eq!(format_relative_delta(4600, 1000, Locale::En), "in 1h 0m");
        assert_eq!(format_relative_delta(1000, 4600, Locale::ZhCn), "1h 0m 前");
    }
}
