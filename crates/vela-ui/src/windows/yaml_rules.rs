use super::{column, data_text, muted, row};
use crate::{
    i18n::{Locale, Text, t},
    stores::AppStores,
    tokens::{height, radius, text},
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Sizable,
        button::{Button, ButtonVariants},
        input::{Editor, EditorState, Input, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        resizable::{h_resizable, resizable_panel},
        switch::Switch,
    },
    prelude::FluentBuilder as _,
    *,
};
use vela_domain::{RulePackSource, RuleTestInput, RuleTestResult};

const DEFAULT_YAML_RULE_PACK: &str = r#"version: 1
name: api-rewrite-demo
description: Inject header & JSON-patch response body
enabled: true
priority: 50
rules:
  - id: inject-canary-header
    match:
      method: POST
      url: "/^https://api\\.example\\.com/v1//"
    request:
      set_headers:
        X-Vela-Canary: "1"
    response:
      json_patch:
        vela_patched: true
        feature_flags:
          dark_mode: true
"#;

const MAP_LOCAL_DELAY_YAML_RULE_PACK: &str = r#"version: 1
name: map-local-latency-demo
description: Serve a local fixture with simulated latency & response delay
enabled: true
priority: 40
rules:
  - id: map-local-feature-flags
    match:
      method: GET
      url: "*api.example.com/v1/feature-flags*"
    map_local:
      path: "./fixtures/feature-flags.json"
      status: 200
      content_type: "application/json"
      delay_ms: 350
      headers:
        X-Vela-Map-Local: "1"
  - id: slow-checkout-response
    match:
      method: POST
      url: "*api.example.com/v1/checkout*"
    response:
      delay_ms: 800
      set_headers:
        X-Vela-Latency: "800ms"
"#;

pub(super) struct YamlRulesView {
    stores: AppStores,
    selected_pack: Option<String>,
    filter_input: Option<Entity<InputState>>,
    yaml_editor: Option<Entity<EditorState>>,
    test_expanded: bool,
    test_method_input: Option<Entity<InputState>>,
    test_url_input: Option<Entity<InputState>>,
    test_body_input: Option<Entity<InputState>>,
    test_result: Option<RuleTestResult>,
    legacy_expanded: bool,
    busy: bool,
    _subscriptions: Vec<Subscription>,
}

impl YamlRulesView {
    pub(super) fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.capture, |_, _, cx| cx.notify()),
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
            cx.observe(&stores.bridge, |_, _, cx| cx.notify()),
        ];
        Self {
            stores,
            selected_pack: None,
            filter_input: None,
            yaml_editor: None,
            test_expanded: true,
            test_method_input: None,
            test_url_input: None,
            test_body_input: None,
            test_result: None,
            legacy_expanded: false,
            busy: false,
            _subscriptions: subscriptions,
        }
    }

    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.filter_input.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter rule packs…"));
            self.filter_input = Some(input);
        }
        if self.yaml_editor.is_none() {
            let initial = self
                .stores
                .capture
                .read(cx)
                .0
                .rule_packs
                .first()
                .map(|p| {
                    self.selected_pack = Some(p.name.clone());
                    p.raw_yaml.clone()
                })
                .unwrap_or_else(|| DEFAULT_YAML_RULE_PACK.to_owned());
            let editor = cx.new(|cx| {
                EditorState::new(window, cx)
                    .language("yaml")
                    .default_value(initial)
            });
            self.yaml_editor = Some(editor);
        }
        if self.test_method_input.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).default_value("POST"));
            self.test_method_input = Some(input);
        }
        if self.test_url_input.is_none() {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value("https://rpc.example.test/user.v1.UserService/GetProfile")
                    .placeholder("https://api.example.com/v1/...")
            });
            self.test_url_input = Some(input);
        }
        if self.test_body_input.is_none() {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(r#"{"uid":"u_1024","isVip":false}"#)
                    .placeholder("Sample JSON response body…")
            });
            self.test_body_input = Some(input);
        }
    }

    fn consume_pending_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = self
            .stores
            .bridge
            .update(cx, |b, _| b.pending_yaml_draft.take());
        if let Some(yaml) = draft {
            if let Some(editor) = self.yaml_editor.clone() {
                editor.update(cx, |ed, cx| ed.set_value(yaml, window, cx));
            }
            self.selected_pack = None;
            self.stores.push_success_toast(
                "Loaded generated YAML draft — review & click Save Pack or Apply (15m TTL).",
                cx,
            );
            self.test_result = None;
        }
    }

    fn load_pack(
        &mut self,
        name: String,
        raw_yaml: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_pack = Some(name);
        self.test_result = None;
        if let Some(editor) = self.yaml_editor.clone() {
            editor.update(cx, |ed, cx| ed.set_value(raw_yaml, window, cx));
        }
        cx.notify();
    }

    fn load_template(&mut self, yaml: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_pack = None;
        self.test_result = None;
        if let Some(editor) = self.yaml_editor.clone() {
            editor.update(cx, |ed, cx| ed.set_value(yaml.to_owned(), window, cx));
        }
        cx.notify();
    }

    fn new_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_template(DEFAULT_YAML_RULE_PACK, window, cx);
    }

    fn validate_yaml(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.yaml_editor.as_ref() else {
            return;
        };
        let raw = editor.read(cx).value().to_string();
        match vela_runtime::validate_rule_pack_yaml(&raw) {
            Ok(pack) => {
                self.stores.push_success_toast(
                    format!(
                        "Valid YAML pack `{}` · {} rule(s) · priority {}",
                        pack.name,
                        pack.rules.len(),
                        pack.priority
                    ),
                    cx,
                );
            }
            Err(err) => {
                self.stores.push_error_toast(err.to_string(), cx);
            }
        }
        cx.notify();
    }

    fn apply_yaml(&mut self, ephemeral: bool, ttl_secs: Option<u64>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(editor) = self.yaml_editor.as_ref() else {
            return;
        };
        let raw = editor.read(cx).value().to_string();
        self.busy = true;
        cx.notify();
        let runtime = self.stores.runtime.clone();
        cx.spawn(async move |this, cx| {
            let res = runtime.apply_rule_pack_yaml(raw, ephemeral, ttl_secs).await;
            let _ = this.update(cx, |view, cx| {
                view.busy = false;
                match res {
                    Ok(summary) => {
                        view.selected_pack = Some(summary.name.clone());
                        view.stores.push_success_toast(
                            if ephemeral {
                                format!(
                                    "Applied ephemeral pack `{}` ({} rules · 15m TTL)",
                                    summary.name, summary.rule_count
                                )
                            } else {
                                format!(
                                    "Saved persistent pack `{}` ({} rules)",
                                    summary.name, summary.rule_count
                                )
                            },
                            cx,
                        );
                    }
                    Err(err) => view.stores.push_error_toast(err.to_string(), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn run_dry_test(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.yaml_editor.as_ref() else {
            return;
        };
        let raw = editor.read(cx).value().to_string();
        let method = self
            .test_method_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "GET".into());
        let url = self
            .test_url_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_owned())
            .unwrap_or_default();
        let response_body = self
            .test_body_input
            .as_ref()
            .map(|i| i.read(cx).value().to_string())
            .unwrap_or_default();
        let input = RuleTestInput {
            method,
            url,
            status: Some(200),
            response_body,
            ..Default::default()
        };
        self.busy = true;
        self.test_expanded = true;
        cx.notify();
        let runtime = self.stores.runtime.clone();
        cx.spawn(async move |this, cx| {
            let res = runtime.test_rule_pack_yaml(raw, input).await;
            let _ = this.update(cx, |view, cx| {
                view.busy = false;
                match res {
                    Ok(result) => {
                        if let Some(err) = result.errors.first().cloned() {
                            view.stores.push_error_toast(err, cx);
                        }
                        view.test_result = Some(result);
                    }
                    Err(err) => view.stores.push_error_toast(err.to_string(), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_pack(&mut self, name: String, enabled: bool, cx: &mut Context<Self>) {
        let runtime = self.stores.runtime.clone();
        cx.spawn(async move |this, cx| {
            let res = runtime.set_rule_pack_enabled(name, enabled).await;
            if let Err(err) = res {
                let _ = this.update(cx, |view, cx| {
                    view.stores.push_error_toast(err.to_string(), cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn remove_pack(&mut self, name: String, cx: &mut Context<Self>) {
        let runtime = self.stores.runtime.clone();
        cx.spawn(async move |this, cx| {
            let res = runtime.remove_rule_pack(name.clone()).await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(_) => {
                        if view.selected_pack.as_deref() == Some(name.as_str()) {
                            view.selected_pack = None;
                        }
                        view.stores
                            .push_success_toast(format!("Removed rule pack `{name}`"), cx);
                    }
                    Err(err) => view.stores.push_error_toast(err.to_string(), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_ephemeral(&mut self, cx: &mut Context<Self>) {
        let runtime = self.stores.runtime.clone();
        cx.spawn(async move |this, cx| {
            let res = runtime.clear_ephemeral_rule_packs().await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(count) => {
                        view.stores.push_success_toast(
                            format!("Cleared {count} ephemeral Agent rule pack(s)"),
                            cx,
                        );
                    }
                    Err(err) => view.stores.push_error_toast(err.to_string(), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn reload_packs(&mut self, cx: &mut Context<Self>) {
        let runtime = self.stores.runtime.clone();
        cx.spawn(async move |this, cx| {
            let res = runtime.reload_rule_packs().await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(count) => view
                        .stores
                        .push_success_toast(format!("Reloaded {count} YAML pack(s) from disk"), cx),
                    Err(err) => view.stores.push_error_toast(err.to_string(), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for YamlRulesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_inputs(window, cx);
        self.consume_pending_draft(window, cx);

        let locale = self.stores.locale(cx);
        let is_zh = matches!(locale, Locale::ZhCn);
        let capture = self.stores.capture.read(cx).0.clone();
        let plugins_snap = self.stores.settings.read(cx).snapshot.plugins.clone();
        let yaml_plugin_enabled = plugins_snap.is_enabled(vela_domain::PLUGIN_YAML_RULES);
        let filter_query = self
            .filter_input
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_ascii_lowercase())
            .unwrap_or_default();

        let ephemeral_count = capture
            .rule_packs
            .iter()
            .filter(|p| matches!(p.source, RulePackSource::AgentEphemeral))
            .count();

        let filtered_packs: Vec<_> = capture
            .rule_packs
            .iter()
            .filter(|p| {
                filter_query.is_empty()
                    || p.name.to_ascii_lowercase().contains(&filter_query)
                    || p.description
                        .as_deref()
                        .is_some_and(|d| d.to_ascii_lowercase().contains(&filter_query))
            })
            .cloned()
            .collect();

        // ── LEFT PANE: Rule Pack List ─────────────────────────────────────────────
        let mut pack_list = column()
            .id("yaml-packs-scroll")
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .gap_2()
            .overflow_y_scroll();

        if filtered_packs.is_empty() {
            pack_list = pack_list.child(
                div()
                    .flex_none()
                    .w_full()
                    .p_4()
                    .rounded(radius::PANEL)
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().group_box)
                    .child(
                        muted(
                            if is_zh {
                                "暂无 YAML 规则包，点击右上角「新建」或从抓包详情一键生成。"
                            } else {
                                "No YAML rule packs loaded. Click + New or generate one from any captured request."
                            },
                            cx,
                        )
                        .text_size(text::COMPACT),
                    ),
            );
        } else {
            for (idx, pack) in filtered_packs.iter().enumerate() {
                let is_selected = self.selected_pack.as_deref() == Some(pack.name.as_str());
                let is_ephemeral = matches!(pack.source, RulePackSource::AgentEphemeral);
                let pack_name_select = pack.name.clone();
                let pack_yaml_select = pack.raw_yaml.clone();
                let pack_name_toggle = pack.name.clone();
                let pack_name_remove = pack.name.clone();

                let card_bg = if is_selected {
                    cx.theme().primary.opacity(0.08)
                } else {
                    cx.theme().group_box
                };
                let card_border = if is_selected {
                    cx.theme().primary.opacity(0.55)
                } else {
                    cx.theme().border
                };

                pack_list = pack_list.child(
                    div()
                        .id(("yaml-pack-card", idx))
                        .flex_none()
                        .w_full()
                        .p_3()
                        .rounded(radius::PANEL)
                        .bg(card_bg)
                        .border_1()
                        .border_color(card_border)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.load_pack(
                                pack_name_select.clone(),
                                pack_yaml_select.clone(),
                                window,
                                cx,
                            );
                        }))
                        .child(
                            column()
                                .w_full()
                                .min_w_0()
                                .gap_1p5()
                                .child(
                                    row()
                                        .w_full()
                                        .min_w_0()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(text::BODY)
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(cx.theme().foreground)
                                                .child(pack.name.clone()),
                                        )
                                        .child(
                                            Switch::new(("pack-toggle", idx))
                                                .small()
                                                .checked(pack.enabled)
                                                .on_click(cx.listener(
                                                    move |this, checked, _, cx| {
                                                        this.toggle_pack(
                                                            pack_name_toggle.clone(),
                                                            *checked,
                                                            cx,
                                                        );
                                                    },
                                                )),
                                        ),
                                )
                                .when_some(pack.description.clone(), |col, desc| {
                                    col.child(
                                        muted(desc, cx)
                                            .w_full()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(text::CAPTION),
                                    )
                                })
                                .child(
                                    row()
                                        .w_full()
                                        .justify_between()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            row()
                                                .gap_1()
                                                .flex_wrap()
                                                .child(
                                                    data_text(
                                                        if is_ephemeral {
                                                            "Agent TTL"
                                                        } else {
                                                            "YAML"
                                                        },
                                                        cx,
                                                    )
                                                    .flex_none()
                                                    .whitespace_nowrap()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded(radius::BADGE)
                                                    .text_size(text::BADGE)
                                                    .bg(if is_ephemeral {
                                                        cx.theme().warning.opacity(0.16)
                                                    } else {
                                                        cx.theme().secondary
                                                    })
                                                    .text_color(if is_ephemeral {
                                                        cx.theme().warning
                                                    } else {
                                                        cx.theme().muted_foreground
                                                    }),
                                                )
                                                .child(
                                                    data_text(format!("P{}", pack.priority), cx)
                                                        .flex_none()
                                                        .whitespace_nowrap()
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .rounded(radius::BADGE)
                                                        .text_size(text::BADGE)
                                                        .bg(cx.theme().secondary)
                                                        .text_color(cx.theme().muted_foreground),
                                                )
                                                .child(
                                                    data_text(
                                                        format!("{} rules", pack.rule_count),
                                                        cx,
                                                    )
                                                    .flex_none()
                                                    .whitespace_nowrap()
                                                    .text_size(text::CAPTION)
                                                    .text_color(cx.theme().muted_foreground),
                                                )
                                                .when(pack.hit_count > 0, |r| {
                                                    r.child(
                                                        data_text(
                                                            format!("⚡{}", pack.hit_count),
                                                            cx,
                                                        )
                                                        .flex_none()
                                                        .whitespace_nowrap()
                                                        .px_1p5()
                                                        .py_0p5()
                                                        .rounded(radius::BADGE)
                                                        .text_size(text::BADGE)
                                                        .bg(cx.theme().primary.opacity(0.15))
                                                        .text_color(cx.theme().primary),
                                                    )
                                                }),
                                        )
                                        .child(
                                            Button::new(("pack-del", idx))
                                                .xsmall()
                                                .ghost()
                                                .icon(IconName::Trash)
                                                .tooltip(if is_zh {
                                                    "删除规则包"
                                                } else {
                                                    "Delete pack"
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.remove_pack(pack_name_remove.clone(), cx);
                                                })),
                                        ),
                                ),
                        ),
                );
            }
        }

        let legacy_mocks = capture.config.mock_rules.len();
        let legacy_rewrites = capture.config.rewrite_rules.len();
        let has_legacy = legacy_mocks + legacy_rewrites > 0;

        let left_pane = column()
            .size_full()
            .gap_2p5()
            .pr_3()
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(
                        row()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_size(text::SECTION)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child(if is_zh { "YAML 规则包" } else { "YAML Rule Packs" }),
                            )
                            .child(
                                data_text(capture.rule_packs.len().to_string(), cx)
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(radius::BADGE)
                                    .text_size(text::BADGE)
                                    .bg(cx.theme().secondary)
                                    .text_color(cx.theme().muted_foreground),
                            ),
                    )
                    .child(
                        row()
                            .gap_1()
                            .child(
                                Button::new("yaml-new-pack")
                                    .small()
                                    .outline()
                                    .rounded(radius::CONTROL)
                                    .icon(IconName::Plus)
                                    .label(if is_zh { "新建" } else { "New" })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.new_draft(window, cx);
                                    })),
                            )
                            .child(
                                Button::new("yaml-reload-packs")
                                    .small()
                                    .ghost()
                                    .rounded(radius::CONTROL)
                                    .icon(IconName::RefreshCw)
                                    .tooltip(if is_zh { "从磁盘重载" } else { "Reload from disk" })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.reload_packs(cx);
                                    })),
                            ),
                    ),
            )
            .when_some(self.filter_input.clone(), |col, input| {
                col.child(Input::new(&input).small().cleanable(true))
            })
            .when(ephemeral_count > 0, |col| {
                col.child(
                    row()
                        .w_full()
                        .justify_between()
                        .px_2p5()
                        .py_1p5()
                        .rounded(radius::CONTROL)
                        .bg(cx.theme().warning.opacity(0.12))
                        .border_1()
                        .border_color(cx.theme().warning.opacity(0.35))
                        .child(
                            div()
                                .text_size(text::CAPTION)
                                .text_color(cx.theme().warning)
                                .child(if is_zh {
                                    format!("{ephemeral_count} 个临时 Agent 规则包生效中")
                                } else {
                                    format!("{ephemeral_count} ephemeral Agent pack(s) active")
                                }),
                        )
                        .child(
                            Button::new("yaml-clear-ephemeral")
                                .xsmall()
                                .ghost()
                                .label(if is_zh { "清空" } else { "Clear" })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.clear_ephemeral(cx);
                                })),
                        ),
                )
            })
            .child(pack_list)
            .when(has_legacy, |col| {
                let expanded = self.legacy_expanded;
                col.child(
                    column()
                        .flex_none()
                        .w_full()
                        .gap_1p5()
                        .pt_2()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .child(
                            Button::new("toggle-legacy-rules")
                                .small()
                                .ghost()
                                .w_full()
                                .icon(if expanded {
                                    IconName::ChevronDown
                                } else {
                                    IconName::ChevronRight
                                })
                                .label(if is_zh {
                                    format!("旧版快速规则 ({legacy_mocks} Mock · {legacy_rewrites} 改写)")
                                } else {
                                    format!("Legacy Quick Rules ({legacy_mocks} mock · {legacy_rewrites} rewrite)")
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.legacy_expanded = !this.legacy_expanded;
                                    cx.notify();
                                })),
                        )
                        .when(expanded, |inner| {
                            let mut items = column()
                                .id("legacy-rules-scroll")
                                .gap_1()
                                .max_h(px(140.))
                                .overflow_y_scroll();
                            for (i, m) in capture.config.mock_rules.iter().enumerate() {
                                let stores = self.stores.clone();
                                let base_cfg = capture.config.clone();
                                let id = m.id.clone();
                                items = items.child(
                                    row()
                                        .flex_none()
                                        .w_full()
                                        .justify_between()
                                        .px_2()
                                        .py_1()
                                        .rounded(radius::CONTROL)
                                        .bg(cx.theme().group_box)
                                        .child(
                                            data_text(
                                                format!("MOCK {} · {}", m.status_code, m.url_pattern),
                                                cx,
                                            )
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(text::CAPTION),
                                        )
                                        .child(
                                            Button::new(("del-legacy-mock", i))
                                                .xsmall()
                                                .ghost()
                                                .icon(IconName::Trash)
                                                .on_click(move |_, _, cx| {
                                                    let mut next_cfg = base_cfg.clone();
                                                    next_cfg.mock_rules.retain(|r| r.id != id);
                                                    stores.update_capture_config(next_cfg, cx);
                                                }),
                                        ),
                                );
                            }
                            for (i, r) in capture.config.rewrite_rules.iter().enumerate() {
                                let stores = self.stores.clone();
                                let base_cfg = capture.config.clone();
                                let id = r.id.clone();
                                items = items.child(
                                    row()
                                        .flex_none()
                                        .w_full()
                                        .justify_between()
                                        .px_2()
                                        .py_1()
                                        .rounded(radius::CONTROL)
                                        .bg(cx.theme().group_box)
                                        .child(
                                            data_text(
                                                format!("REWRITE · {}", r.url_pattern),
                                                cx,
                                            )
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(text::CAPTION),
                                        )
                                        .child(
                                            Button::new(("del-legacy-rw", i))
                                                .xsmall()
                                                .ghost()
                                                .icon(IconName::Trash)
                                                .on_click(move |_, _, cx| {
                                                    let mut next_cfg = base_cfg.clone();
                                                    next_cfg.rewrite_rules.retain(|x| x.id != id);
                                                    stores.update_capture_config(next_cfg, cx);
                                                }),
                                        ),
                                );
                            }
                            inner.child(items)
                        }),
                )
            });

        // ── RIGHT PANE: Full-Height YAML Editor + Collapsible Test Bench ──────────
        let active_title = self.selected_pack.clone().unwrap_or_else(|| {
            if is_zh {
                "新建规则草稿".into()
            } else {
                "New Rule Pack Draft".into()
            }
        });

        let test_bench = column()
            .flex_none()
            .w_full()
            .gap_2()
            .pt_2()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(
                        Button::new("yaml-toggle-test-bench")
                            .small()
                            .ghost()
                            .icon(if self.test_expanded {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .label(if is_zh {
                                "规则干跑测试台 (Dry-Run)"
                            } else {
                                "Dry-Run Test Bench"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.test_expanded = !this.test_expanded;
                                cx.notify();
                            })),
                    )
                    .child(
                        row()
                            .gap_2()
                            .when_some(self.test_result.as_ref(), |r, res| {
                                let count = res.matched_hits.len();
                                let color = if count > 0 {
                                    cx.theme().success
                                } else {
                                    cx.theme().muted_foreground
                                };
                                r.child(
                                    data_text(
                                        if count > 0 {
                                            format!("{count} hit(s)")
                                        } else {
                                            "No match".into()
                                        },
                                        cx,
                                    )
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .px_2()
                                    .py_0p5()
                                    .rounded(radius::BADGE)
                                    .text_size(text::BADGE)
                                    .bg(color.opacity(0.14))
                                    .text_color(color),
                                )
                            })
                            .child(
                                Button::new("yaml-run-test")
                                    .small()
                                    .outline()
                                    .rounded(radius::CONTROL)
                                    .icon(IconName::Play)
                                    .label(if is_zh { "运行测试" } else { "Run Test" })
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.run_dry_test(cx);
                                    })),
                            ),
                    ),
            )
            .when(self.test_expanded, |col| {
                col.child(
                    row()
                        .w_full()
                        .gap_2()
                        .when_some(self.test_method_input.clone(), |r, inp| {
                            r.child(div().w(px(80.)).flex_none().child(Input::new(&inp).small()))
                        })
                        .when_some(self.test_url_input.clone(), |r, inp| {
                            r.child(div().flex_1().min_w_0().child(Input::new(&inp).small()))
                        })
                        .when_some(self.test_body_input.clone(), |r, inp| {
                            r.child(
                                div()
                                    .w(px(240.))
                                    .flex_none()
                                    .child(Input::new(&inp).small()),
                            )
                        }),
                )
                .when_some(self.test_result.clone(), |inner, res| {
                    let mut result_box = column()
                        .w_full()
                        .gap_1()
                        .p_2p5()
                        .rounded(radius::CONTROL)
                        .bg(cx.theme().group_box)
                        .border_1()
                        .border_color(cx.theme().border);
                    if res.matched_hits.is_empty() {
                        result_box = result_box.child(
                            muted(
                                if is_zh {
                                    "当前输入未命中此规则包中的任何规则。"
                                } else {
                                    "No rules in this pack matched the test input."
                                },
                                cx,
                            )
                            .text_size(text::CAPTION),
                        );
                    } else {
                        for hit in &res.matched_hits {
                            result_box = result_box.child(
                                row()
                                    .gap_2()
                                    .child(
                                        data_text(format!("{:?}", hit.stage), cx)
                                            .min_w(px(72.))
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .whitespace_nowrap()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(radius::BADGE)
                                            .text_size(text::BADGE)
                                            .bg(cx.theme().primary.opacity(0.15))
                                            .text_color(cx.theme().primary),
                                    )
                                    .child(
                                        data_text(
                                            format!(
                                                "{}/{} — {}",
                                                hit.pack, hit.rule_id, hit.summary
                                            ),
                                            cx,
                                        )
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(text::CAPTION),
                                    ),
                            );
                        }
                        if !res.final_response_body.is_empty() {
                            result_box = result_box.child(
                                data_text(
                                    format!(
                                        "Output ({}): {}",
                                        res.final_status.or(res.mock_status).unwrap_or(200),
                                        res.final_response_body
                                            .chars()
                                            .take(180)
                                            .collect::<String>()
                                    ),
                                    cx,
                                )
                                .text_size(text::CAPTION)
                                .text_color(cx.theme().muted_foreground)
                                .truncate(),
                            );
                        }
                    }
                    inner.child(result_box)
                })
            });

        let right_pane = column()
            .size_full()
            .pl_3()
            .gap_2p5()
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        row()
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .child(
                                div()
                                    .w(px(16.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        Icon::new(IconName::FileCode)
                                            .small()
                                            .text_color(cx.theme().primary),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(text::SECTION)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(cx.theme().foreground)
                                    .child(active_title),
                            ),
                    )
                    .child(
                        row()
                            .flex_none()
                            .gap_1p5()
                            .child({
                                let weak_tpl = cx.weak_entity();
                                Button::new("yaml-btn-template")
                                    .small()
                                    .outline()
                                    .h(height::CONTROL_SM)
                                    .rounded(radius::CONTROL)
                                    .label(t(locale, Text::TemplatesLabel))
                                    .dropdown_menu(move |menu, _, _| {
                                        let w_default = weak_tpl.clone();
                                        let w_map = weak_tpl.clone();
                                        menu.item(
                                            PopupMenuItem::new(t(
                                                locale,
                                                Text::TemplateHeaderPatch,
                                            ))
                                            .on_click(move |_, window, cx| {
                                                let _ = w_default.update(cx, |this, cx| {
                                                    this.load_template(
                                                        DEFAULT_YAML_RULE_PACK,
                                                        window,
                                                        cx,
                                                    );
                                                });
                                            }),
                                        )
                                        .item(
                                            PopupMenuItem::new(t(
                                                locale,
                                                Text::TemplateMapLocalDelay,
                                            ))
                                            .on_click(move |_, window, cx| {
                                                let _ = w_map.update(cx, |this, cx| {
                                                    this.load_template(
                                                        MAP_LOCAL_DELAY_YAML_RULE_PACK,
                                                        window,
                                                        cx,
                                                    );
                                                });
                                            }),
                                        )
                                    })
                            })
                            .child(
                                Button::new("yaml-btn-validate")
                                    .small()
                                    .outline()
                                    .h(height::CONTROL_SM)
                                    .rounded(radius::CONTROL)
                                    .icon(IconName::Check)
                                    .label(if is_zh { "校验" } else { "Validate" })
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.validate_yaml(cx);
                                    })),
                            )
                            .child(
                                Button::new("yaml-btn-ephemeral")
                                    .small()
                                    .outline()
                                    .h(height::CONTROL_SM)
                                    .rounded(radius::CONTROL)
                                    .icon(IconName::Zap)
                                    .label(if is_zh { "临时生效 (15m)" } else { "Apply (15m TTL)" })
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.apply_yaml(true, Some(900), cx);
                                    })),
                            )
                            .child(
                                Button::new("yaml-btn-save")
                                    .small()
                                    .primary()
                                    .h(height::CONTROL_SM)
                                    .rounded(radius::CONTROL)
                                    .icon(IconName::Save)
                                    .label(if is_zh { "保存规则包" } else { "Save Pack" })
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.apply_yaml(false, None, cx);
                                    })),
                            ),
                    ),
            )
            .when(!yaml_plugin_enabled, |col| {
                let runtime = self.stores.runtime.clone();
                col.child(
                    row()
                        .w_full()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .rounded(radius::CONTROL)
                        .bg(cx.theme().warning.opacity(0.14))
                        .border_1()
                        .border_color(cx.theme().warning.opacity(0.4))
                        .child(
                            div()
                                .text_size(text::COMPACT)
                                .text_color(cx.theme().warning)
                                .child(if is_zh {
                                    "声明式 YAML 规则插件当前已停用，保存的规则不会参与改写。"
                                } else {
                                    "Declarative YAML Rules plugin is disabled; rules will not execute until enabled."
                                }),
                        )
                        .child(
                            Button::new("yaml-enable-plugin")
                                .xsmall()
                                .outline()
                                .label(if is_zh { "立即启用" } else { "Enable Plugin" })
                                .on_click(move |_, _, cx| {
                                    let rt = runtime.clone();
                                    cx.spawn(async move |_| {
                                        let _ = rt
                                            .set_plugin_enabled(
                                                vela_domain::PLUGIN_YAML_RULES.into(),
                                                true,
                                            )
                                            .await;
                                    })
                                    .detach();
                                }),
                        ),
                )
            })
            .when_some(self.yaml_editor.clone(), |col, editor| {
                col.child(
                    div()
                        .flex_1()
                        .min_h(px(200.))
                        .w_full()
                        .rounded(radius::PANEL)
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().group_box)
                        .overflow_hidden()
                        .child(Editor::new(&editor).h_full()),
                )
            })
            .child(test_bench);

        div().flex_1().min_h(px(0.)).w_full().child(
            h_resizable("yaml-rules-ide-split")
                .child(
                    resizable_panel()
                        .size(px(300.))
                        .size_range(px(240.)..px(420.))
                        .child(left_pane),
                )
                .child(resizable_panel().child(right_pane)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_YAML_RULE_PACK, MAP_LOCAL_DELAY_YAML_RULE_PACK};

    #[test]
    fn yaml_templates_are_valid_rule_packs() -> Result<(), String> {
        let default_pack = vela_runtime::validate_rule_pack_yaml(DEFAULT_YAML_RULE_PACK)
            .map_err(|e| format!("default template invalid: {e}"))?;
        assert_eq!(default_pack.name, "api-rewrite-demo");
        assert_eq!(default_pack.rules.len(), 1);

        let map_pack = vela_runtime::validate_rule_pack_yaml(MAP_LOCAL_DELAY_YAML_RULE_PACK)
            .map_err(|e| format!("map_local + delay_ms template invalid: {e}"))?;
        assert_eq!(map_pack.name, "map-local-latency-demo");
        assert_eq!(map_pack.rules.len(), 2);
        Ok(())
    }
}
