use super::{column, data_text, muted, row, segment_group, segment_tab};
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
        resizable::{h_resizable, resizable_panel},
        switch::Switch,
    },
    prelude::FluentBuilder as _,
    *,
};
use vela_domain::{PluginHealth, PluginInfo, PluginKind, PluginOrigin};

const DEFAULT_PROTOBUF_TEMPLATE: &str = r#"# Vela Protobuf / RPC Schema Configuration
# Standard gRPC paths (/<package>.<Service>/<Method>) are auto-resolved from compiled .proto files.
# Add explicit mappings below for HTTP+Protobuf endpoints.
include_dirs: []
#  - ~/work/my-service/proto
files: []
mappings: []
#  - id: user-profile
#    match:
#      method: POST
#      url: "*/api/v1/user/profile"
#    request_type: "user.v1.GetProfileRequest"
#    response_type: "user.v1.GetProfileResponse"
"#;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PluginsTab {
    Plugins,
    Protobuf,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SchemaInventoryTab {
    Services,
    Messages,
}

struct OfficialCatalogEntry {
    slug: &'static str,
    name_en: &'static str,
    name_zh: &'static str,
    desc_en: &'static str,
    desc_zh: &'static str,
    icon: IconName,
}

const OFFICIAL_CATALOG: [OfficialCatalogEntry; 3] = [
    OfficialCatalogEntry {
        slug: "llm-sse-decoder",
        name_en: "LLM SSE Decoder",
        name_zh: "LLM SSE 解码器",
        desc_en: "Aggregates OpenAI, Anthropic & Gemini SSE streams into structured transcripts and token usage.",
        desc_zh: "将 OpenAI、Anthropic 与 Gemini SSE 流聚合为结构化对话、工具调用与 Token 用量。",
        icon: IconName::SquareTerminal,
    },
    OfficialCatalogEntry {
        slug: "jwt-inspector",
        name_en: "JWT Inspector",
        name_zh: "JWT 检查器",
        desc_en: "Detects JWT tokens in Bearer headers and JSON bodies, decoding header, claims & expiry.",
        desc_zh: "自动识别 Bearer 头与 JSON 中的 JWT，解析 Header、Claims 与过期状态。",
        icon: IconName::Shield,
    },
    OfficialCatalogEntry {
        slug: "graphql-inspector",
        name_en: "GraphQL Inspector",
        name_zh: "GraphQL 检查器",
        desc_en: "Extracts GraphQL operation name, type, top-level fields, variables and formatted queries.",
        desc_zh: "提取 GraphQL 操作名、请求类型、查询字段、变量并格式化查询语句。",
        icon: IconName::FileCode,
    },
];

pub(super) struct PluginsView {
    stores: AppStores,
    tab: PluginsTab,
    inventory_tab: SchemaInventoryTab,
    schema_search: Option<Entity<InputState>>,
    proto_editor: Option<Entity<EditorState>>,
    expanded_diag_plugin: Option<String>,
    installing_official: Option<String>,
    busy: bool,
    _subscriptions: Vec<Subscription>,
}

impl PluginsView {
    pub(super) fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![cx.observe(&stores.settings, |_, _, cx| cx.notify())];
        let initial_tab = match std::env::var("VELA_MOCK_PLUGINS_TAB")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "proto" | "protobuf" | "schemas" => PluginsTab::Protobuf,
            _ => PluginsTab::Plugins,
        };
        Self {
            stores,
            tab: initial_tab,
            inventory_tab: SchemaInventoryTab::Services,
            schema_search: None,
            proto_editor: None,
            expanded_diag_plugin: None,
            installing_official: None,
            busy: false,
            _subscriptions: subscriptions,
        }
    }

    fn ensure_proto_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.schema_search.is_none() {
            let inp = cx.new(|cx| {
                InputState::new(window, cx).placeholder("Filter RPC services or message types…")
            });
            self.schema_search = Some(inp);
        }
        if self.proto_editor.is_none() {
            let cfg = self
                .stores
                .settings
                .read(cx)
                .snapshot
                .plugins
                .protobuf_config
                .clone();
            let initial =
                if cfg.include_dirs.is_empty() && cfg.files.is_empty() && cfg.mappings.is_empty() {
                    DEFAULT_PROTOBUF_TEMPLATE.to_owned()
                } else {
                    vela_runtime::serialize_protobuf_config_yaml(&cfg)
                };
            let editor = cx.new(|cx| {
                EditorState::new(window, cx)
                    .language("yaml")
                    .default_value(initial)
            });
            self.proto_editor = Some(editor);
        }
    }

    fn toggle_plugin(&mut self, id: String, enabled: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        cx.notify();
        let runtime = self.stores.runtime.clone();
        cx.spawn(async move |this, cx| {
            let res = runtime.set_plugin_enabled(id, enabled).await;
            let _ = this.update(cx, |view, cx| {
                view.busy = false;
                if let Err(err) = res {
                    view.stores.push_error_toast(err.to_string(), cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn reload_plugins(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        cx.notify();
        let runtime = self.stores.runtime.clone();
        cx.spawn(async move |this, cx| {
            let res = runtime.reload_plugins().await;
            let _ = this.update(cx, |view, cx| {
                view.busy = false;
                match res {
                    Ok(snap) => {
                        view.stores.push_success_toast(
                            format!(
                                "Reloaded {} plugins ({} .proto files · {} RPCs · {} messages)",
                                snap.plugins.len(),
                                snap.protobuf_loaded_files,
                                snap.protobuf_services.len(),
                                snap.protobuf_message_types
                            ),
                            cx,
                        );
                        if let Some(err) = snap.protobuf_error {
                            view.stores.push_error_toast(err, cx);
                        }
                    }
                    Err(err) => view.stores.push_error_toast(err.to_string(), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn install_official_plugin(&mut self, slug: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.installing_official = Some(slug.clone());
        cx.notify();
        let runtime = self.stores.runtime.clone();
        cx.spawn(async move |this, cx| {
            let res = runtime.install_official_plugin(slug.clone()).await;
            let _ = this.update(cx, |view, cx| {
                view.busy = false;
                view.installing_official = None;
                match res {
                    Ok((info, _)) => {
                        view.stores.push_success_toast(
                            format!("Installed official plugin `{}` ({})", info.id, info.name),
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

    fn install_external_plugin(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select a plugin folder containing plugin.toml".into()),
        });
        let runtime = self.stores.runtime.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let res = runtime.install_external_plugin(dir, false).await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok((info, _)) => {
                        view.stores.push_success_toast(
                            format!("Installed external plugin `{}` ({})", info.id, info.name),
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

    fn test_external_plugin(&mut self, id: String, cx: &mut Context<Self>) {
        self.busy = true;
        cx.notify();
        let runtime = self.stores.runtime.clone();
        cx.spawn(async move |this, cx| {
            let res = runtime.test_external_plugin_sample(id.clone()).await;
            let _ = this.update(cx, |view, cx| {
                view.busy = false;
                match res {
                    Ok(ms) => {
                        view.stores.push_success_toast(
                            format!("Plugin `{id}` responded OK in {ms} ms"),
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

    fn remove_external_plugin(&mut self, id: String, cx: &mut Context<Self>) {
        self.busy = true;
        cx.notify();
        let runtime = self.stores.runtime.clone();
        cx.spawn(async move |this, cx| {
            let res = runtime.remove_external_plugin(id.clone()).await;
            let _ = this.update(cx, |view, cx| {
                view.busy = false;
                match res {
                    Ok((true, _)) => view
                        .stores
                        .push_success_toast(format!("Removed external plugin `{id}`"), cx),
                    Ok((false, _)) => view
                        .stores
                        .push_error_toast(format!("Plugin `{id}` was not found"), cx),
                    Err(err) => view.stores.push_error_toast(err.to_string(), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save_protobuf_yaml(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.proto_editor.clone() else {
            return;
        };
        let yaml = editor.read(cx).value().to_string();
        self.busy = true;
        cx.notify();
        let runtime = self.stores.runtime.clone();
        cx.spawn(async move |this, cx| {
            let res = runtime.save_protobuf_yaml(yaml).await;
            let _ = this.update(cx, |view, cx| {
                view.busy = false;
                match res {
                    Ok(snap) => {
                        if let Some(err) = snap.protobuf_error {
                            view.stores.push_error_toast(err, cx);
                        } else {
                            view.stores.push_success_toast(
                                format!(
                                    "Compiled {} .proto files · {} RPCs · {} message types",
                                    snap.protobuf_loaded_files,
                                    snap.protobuf_services.len(),
                                    snap.protobuf_message_types
                                ),
                                cx,
                            );
                        }
                    }
                    Err(err) => view.stores.push_error_toast(err.to_string(), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn add_proto_dir(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_proto_inputs(window, cx);
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select a directory containing .proto source files".into()),
        });
        let runtime = self.stores.runtime.clone();
        let editor = self.proto_editor.clone();
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            let res = runtime
                .protobuf_add_dir(dir.to_string_lossy().into_owned())
                .await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(snap) => {
                        let new_yaml =
                            vela_runtime::serialize_protobuf_config_yaml(&snap.protobuf_config);
                        if let Some(ed) = editor {
                            let _ = window_handle.update(cx, |_, window, cx| {
                                ed.update(cx, |e, cx| e.set_value(new_yaml, window, cx));
                            });
                        }
                        if let Some(err) = snap.protobuf_error {
                            view.stores.push_error_toast(err, cx);
                        } else {
                            view.stores.push_success_toast(
                                format!(
                                    "Compiled {} .proto files · {} RPCs · {} message types",
                                    snap.protobuf_loaded_files,
                                    snap.protobuf_services.len(),
                                    snap.protobuf_message_types
                                ),
                                cx,
                            );
                        }
                    }
                    Err(err) => view.stores.push_error_toast(err.to_string(), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn remove_proto_dir(&mut self, dir: String, window: &mut Window, cx: &mut Context<Self>) {
        let runtime = self.stores.runtime.clone();
        let editor = self.proto_editor.clone();
        let window_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = runtime.protobuf_remove_dir(dir).await;
            let _ = this.update(cx, |view, cx| {
                match res {
                    Ok(snap) => {
                        let new_yaml =
                            vela_runtime::serialize_protobuf_config_yaml(&snap.protobuf_config);
                        if let Some(ed) = editor {
                            let _ = window_handle.update(cx, |_, window, cx| {
                                ed.update(cx, |e, cx| e.set_value(new_yaml, window, cx));
                            });
                        }
                        if let Some(err) = snap.protobuf_error {
                            view.stores.push_error_toast(err, cx);
                        } else {
                            view.stores.push_success_toast(
                                format!(
                                    "Updated schemas: {} .proto files · {} messages",
                                    snap.protobuf_loaded_files, snap.protobuf_message_types
                                ),
                                cx,
                            );
                        }
                    }
                    Err(err) => view.stores.push_error_toast(err.to_string(), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn render_plugin_card(
        &self,
        plugin: &PluginInfo,
        idx: usize,
        locale: Locale,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_zh = matches!(locale, Locale::ZhCn);
        let plugin_id = plugin.id.clone();
        let plugin_id_test = plugin.id.clone();
        let plugin_id_remove = plugin.id.clone();
        let plugin_id_diag = plugin.id.clone();
        let is_proto = plugin.id == vela_domain::PLUGIN_PROTOBUF;
        let is_external = plugin.origin == PluginOrigin::External;
        let has_diag = plugin.last_error.is_some() || plugin.last_stderr.is_some();
        let diag_expanded = self.expanded_diag_plugin.as_deref() == Some(plugin.id.as_str());
        let theme = cx.theme().clone();
        let (status_label, status_color) = match &plugin.health {
            PluginHealth::Active => (if is_zh { "已启用" } else { "Active" }, theme.success),
            PluginHealth::Disabled => (
                if is_zh { "已停用" } else { "Disabled" },
                theme.muted_foreground,
            ),
            PluginHealth::Error { .. } => (if is_zh { "异常" } else { "Error" }, theme.danger),
        };
        let (icon, icon_accent) = match plugin.kind {
            PluginKind::Capture => (IconName::Bug, theme.chart_1),
            PluginKind::Routing => (IconName::Waypoints, theme.chart_3),
            PluginKind::Diagnostics => (IconName::Radar, theme.chart_2),
            PluginKind::RuleEngine => (IconName::FileCode, theme.chart_4),
            PluginKind::ProtocolDecoder => (IconName::LayoutGrid, theme.chart_2),
            PluginKind::External => (IconName::SquareTerminal, theme.primary),
        };
        let icon_fg = if plugin.enabled {
            icon_accent
        } else {
            theme.muted_foreground
        };
        let icon_bg = if plugin.enabled {
            icon_accent.opacity(if theme.mode.is_dark() { 0.18 } else { 0.11 })
        } else {
            theme.secondary
        };

        column()
            .w_full()
            .h_full()
            .min_w_0()
            .p_4()
            .gap_3()
            .justify_between()
            .rounded(radius::CARD)
            .bg(theme.group_box)
            .border_1()
            .border_color(theme.border)
            .child(
                column()
                    .w_full()
                    .gap_2p5()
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
                                    .items_center()
                                    .gap_2p5()
                                    .child(
                                        div()
                                            .flex_none()
                                            .size(px(34.))
                                            .rounded(radius::PANEL)
                                            .bg(icon_bg)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(Icon::new(icon).small().text_color(icon_fg)),
                                    )
                                    .child(
                                        column()
                                            .flex_1()
                                            .min_w_0()
                                            .gap_0()
                                            .child(
                                                div()
                                                    .text_size(text::BODY)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme.foreground)
                                                    .truncate()
                                                    .child(plugin.name.clone()),
                                            )
                                            .child(
                                                data_text(plugin.id.clone(), cx)
                                                    .text_size(text::BADGE)
                                                    .text_color(theme.muted_foreground)
                                                    .truncate(),
                                            ),
                                    ),
                            )
                            .child(
                                Switch::new(("plugin-page-switch", idx))
                                    .small()
                                    .checked(plugin.enabled)
                                    .disabled(!plugin.toggleable || self.busy)
                                    .on_click(cx.listener(move |this, checked, _, cx| {
                                        this.toggle_plugin(plugin_id.clone(), *checked, cx);
                                    })),
                            ),
                    )
                    .child(
                        muted(plugin.description.clone(), cx)
                            .text_size(text::COMPACT)
                            .line_height(px(18.)),
                    )
                    .when_some(
                        match &plugin.health {
                            PluginHealth::Error { message } => Some(message.clone()),
                            _ => None,
                        },
                        |col, err_msg| {
                            col.child(
                                div()
                                    .text_size(text::CAPTION)
                                    .text_color(theme.danger)
                                    .child(err_msg),
                            )
                        },
                    )
                    .when(
                        is_external
                            && (plugin.invocations > 0
                                || plugin.last_duration_ms.is_some()
                                || has_diag),
                        |col| {
                            col.child(
                                row()
                                    .w_full()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_1p5()
                                    .when(plugin.invocations > 0, |r| {
                                        r.child(
                                            data_text(
                                                format!(
                                                    "{} {}",
                                                    plugin.invocations,
                                                    t(locale, Text::PluginInvocations)
                                                ),
                                                cx,
                                            )
                                            .px_1p5()
                                            .py(px(1.))
                                            .rounded(radius::BADGE)
                                            .bg(theme.primary.opacity(0.14))
                                            .text_size(text::BADGE)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.primary),
                                        )
                                    })
                                    .when_some(plugin.last_duration_ms, |r, ms| {
                                        r.child(
                                            data_text(format!("{ms} ms"), cx)
                                                .px_1p5()
                                                .py(px(1.))
                                                .rounded(radius::BADGE)
                                                .bg(theme.secondary)
                                                .text_size(text::BADGE)
                                                .text_color(theme.muted_foreground),
                                        )
                                    })
                                    .when(has_diag, |r| {
                                        let has_err = plugin.last_error.is_some();
                                        r.child(
                                            Button::new(("plugin-diag-toggle", idx))
                                                .xsmall()
                                                .ghost()
                                                .rounded(radius::CONTROL)
                                                .icon(if diag_expanded {
                                                    IconName::ChevronDown
                                                } else {
                                                    IconName::ChevronRight
                                                })
                                                .label(if has_err {
                                                    if is_zh { "错误日志" } else { "Error Log" }
                                                } else {
                                                    t(locale, Text::PluginDiagnostics)
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.expanded_diag_plugin =
                                                        if this.expanded_diag_plugin.as_deref()
                                                            == Some(plugin_id_diag.as_str())
                                                        {
                                                            None
                                                        } else {
                                                            Some(plugin_id_diag.clone())
                                                        };
                                                    cx.notify();
                                                })),
                                        )
                                    }),
                            )
                        },
                    )
                    .when(is_external && diag_expanded && has_diag, |col| {
                        col.child(
                            column()
                                .w_full()
                                .min_w_0()
                                .gap_1()
                                .p_2()
                                .rounded(radius::CONTROL)
                                .bg(theme.muted.opacity(0.5))
                                .border_1()
                                .border_color(theme.border)
                                .when_some(plugin.last_error.clone(), |inner, err| {
                                    inner.child(
                                        data_text(format!("error: {err}"), cx)
                                            .text_size(text::BADGE)
                                            .text_color(theme.danger),
                                    )
                                })
                                .when_some(plugin.last_stderr.clone(), |inner, stderr| {
                                    inner.child(
                                        data_text(stderr, cx)
                                            .text_size(text::BADGE)
                                            .text_color(theme.muted_foreground),
                                    )
                                }),
                        )
                    }),
            )
            .child(
                row()
                    .w_full()
                    .min_w_0()
                    .pt_2()
                    .border_t_1()
                    .border_color(theme.border.opacity(0.55))
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        row()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .size(px(6.))
                                    .flex_none()
                                    .rounded_full()
                                    .bg(status_color),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(text::CAPTION)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(status_color)
                                    .child(status_label),
                            )
                            .when(!plugin.hooks.is_empty(), |r| {
                                r.child(
                                    data_text(format!("· {}", plugin.hooks.join(" · ")), cx)
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(text::BADGE)
                                        .text_color(theme.muted_foreground.opacity(0.85))
                                        .truncate(),
                                )
                            }),
                    )
                    .when(is_proto || is_external, |r| {
                        r.child(
                            row()
                                .flex_none()
                                .gap_1()
                                .items_center()
                                .when(is_proto, |r| {
                                    r.child(
                                        Button::new(("plugin-open-proto", idx))
                                            .xsmall()
                                            .outline()
                                            .rounded(radius::CONTROL)
                                            .icon(IconName::FileCode)
                                            .label(if is_zh { "配置协议" } else { "Schemas" })
                                            .disabled(!plugin.enabled)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.tab = PluginsTab::Protobuf;
                                                cx.notify();
                                            })),
                                    )
                                })
                                .when(is_external, |r| {
                                    r.child(
                                        Button::new(("plugin-test-ext", idx))
                                            .xsmall()
                                            .outline()
                                            .rounded(radius::CONTROL)
                                            .icon(IconName::Play)
                                            .label(if is_zh { "测试" } else { "Test" })
                                            .disabled(self.busy)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.test_external_plugin(
                                                    plugin_id_test.clone(),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new(("plugin-rm-ext", idx))
                                            .xsmall()
                                            .ghost()
                                            .rounded(radius::CONTROL)
                                            .icon(IconName::Trash)
                                            .tooltip(if is_zh {
                                                "卸载插件"
                                            } else {
                                                "Remove plugin"
                                            })
                                            .disabled(self.busy)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.remove_external_plugin(
                                                    plugin_id_remove.clone(),
                                                    cx,
                                                );
                                            })),
                                    )
                                }),
                        )
                    }),
            )
    }

    fn render_plugins_tab(&self, locale: Locale, cx: &mut Context<Self>) -> AnyElement {
        let is_zh = matches!(locale, Locale::ZhCn);
        let snap = self.stores.settings.read(cx).snapshot.plugins.clone();
        let theme = cx.theme().clone();
        let builtin: Vec<_> = snap
            .plugins
            .iter()
            .enumerate()
            .filter(|(_, p)| p.origin == PluginOrigin::BuiltIn)
            .collect();
        let external: Vec<_> = snap
            .plugins
            .iter()
            .enumerate()
            .filter(|(_, p)| p.origin == PluginOrigin::External)
            .collect();

        let section_header = |title: &str, subtitle: &str, cx: &App| {
            row()
                .flex_none()
                .w_full()
                .justify_between()
                .items_center()
                .pt_1()
                .child(
                    div()
                        .text_size(text::SECTION)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(cx.theme().foreground)
                        .child(title.to_owned()),
                )
                .child(
                    muted(subtitle.to_owned(), cx)
                        .text_size(text::CAPTION)
                        .truncate(),
                )
        };

        let mut builtin_grid = div().flex_none().w_full().grid().grid_cols(3).gap_3();
        for (i, p) in builtin {
            builtin_grid = builtin_grid.child(self.render_plugin_card(p, i, locale, cx));
        }

        let dark = theme.mode.is_dark();
        let icon_alpha = if dark { 0.18 } else { 0.11 };
        let mut official_grid = div().flex_none().w_full().grid().grid_cols(3).gap_3();
        for (idx, item) in OFFICIAL_CATALOG.iter().enumerate() {
            let ext_id = format!("ext.{}", item.slug);
            let installed = snap
                .plugins
                .iter()
                .any(|p| p.id == ext_id || p.id == item.slug);
            let installing = self.installing_official.as_deref() == Some(item.slug);
            let accent = match idx {
                0 => theme.chart_1,
                1 => theme.chart_2,
                _ => theme.chart_3,
            };
            let slug = item.slug.to_owned();
            official_grid = official_grid.child(
                column()
                    .w_full()
                    .h_full()
                    .min_w_0()
                    .p_3p5()
                    .gap_2p5()
                    .justify_between()
                    .rounded(radius::CARD)
                    .bg(theme.group_box)
                    .border_1()
                    .border_color(if installed {
                        theme.success.opacity(0.45)
                    } else {
                        theme.border
                    })
                    .child(
                        column()
                            .w_full()
                            .gap_2()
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
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .size(px(30.))
                                                    .rounded(radius::PANEL)
                                                    .bg(accent.opacity(icon_alpha))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(
                                                        Icon::new(item.icon)
                                                            .small()
                                                            .text_color(accent),
                                                    ),
                                            )
                                            .child(
                                                column()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap_0()
                                                    .child(
                                                        div()
                                                            .text_size(text::BODY)
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(theme.foreground)
                                                            .truncate()
                                                            .child(if is_zh {
                                                                item.name_zh
                                                            } else {
                                                                item.name_en
                                                            }),
                                                    )
                                                    .child(
                                                        data_text(item.slug, cx)
                                                            .text_size(text::BADGE)
                                                            .text_color(theme.muted_foreground)
                                                            .truncate(),
                                                    ),
                                            ),
                                    )
                                    .child(if installed {
                                        div()
                                            .flex_none()
                                            .px_2()
                                            .py(px(2.))
                                            .rounded(radius::BADGE)
                                            .bg(theme.success.opacity(0.16))
                                            .text_size(text::BADGE)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.success)
                                            .child(t(locale, Text::InstalledBadge))
                                            .into_any_element()
                                    } else {
                                        Button::new(("official-plugin-install", idx))
                                            .xsmall()
                                            .primary()
                                            .rounded(radius::CONTROL)
                                            .icon(IconName::Download)
                                            .label(if installing {
                                                t(locale, Text::Working)
                                            } else {
                                                t(locale, Text::InstallOfficialPlugin)
                                            })
                                            .disabled(self.busy)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.install_official_plugin(slug.clone(), cx);
                                            }))
                                            .into_any_element()
                                    }),
                            )
                            .child(
                                muted(if is_zh { item.desc_zh } else { item.desc_en }, cx)
                                    .text_size(text::COMPACT)
                                    .line_height(px(18.)),
                            ),
                    )
                    .child(
                        row()
                            .w_full()
                            .pt_1p5()
                            .border_t_1()
                            .border_color(theme.border.opacity(0.5))
                            .justify_between()
                            .items_center()
                            .child(
                                data_text("Python 3 · JSON-RPC · decode_payload", cx)
                                    .text_size(text::BADGE)
                                    .text_color(theme.muted_foreground.opacity(0.85)),
                            ),
                    ),
            );
        }

        let scaffold_cmd = "vela plugin new my-decoder --lang python --install --link";
        let scaffold_copy = scaffold_cmd.to_owned();

        let mut scroll = column()
            .id("plugins-catalog-scroll")
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .gap_3()
            .overflow_y_scroll()
            .child(section_header(
                if is_zh {
                    "内置插件"
                } else {
                    "Built-in Plugins"
                },
                if is_zh {
                    "Vela 官方内置插件，按需开启或停用对应能力与页面入口"
                } else {
                    "Official plugins bundled with Vela — toggle to enable or hide their capabilities"
                },
                cx,
            ))
            .child(builtin_grid)
            .child(section_header(
                if is_zh {
                    "自定义插件"
                } else {
                    "Custom Plugins"
                },
                &snap.plugins_dir,
                cx,
            ))
            .child(
                column()
                    .flex_none()
                    .w_full()
                    .gap_2()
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
                                    .child(t(locale, Text::OfficialPluginsTitle)),
                            )
                            .child(
                                muted(t(locale, Text::OfficialPluginsHint), cx)
                                    .text_size(text::CAPTION)
                                    .truncate(),
                            ),
                    )
                    .child(official_grid),
            );

        if external.is_empty() {
            scroll = scroll.child(
                div()
                    .flex_none()
                    .w_full()
                    .p_4()
                    .rounded(radius::CARD)
                    .bg(theme.group_box)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_4()
                            .child(
                                column()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_size(text::BODY)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.foreground)
                                            .child(if is_zh {
                                                "支持任意语言的 JSON-RPC 插件"
                                            } else {
                                                "Extend Vela with JSON-RPC plugins in any language"
                                            }),
                                    )
                                    .child(
                                        muted(
                                            if is_zh {
                                                "使用 Python、Node、Shell 或 Go 编写自定义协议解码器与请求/响应改写钩子。"
                                            } else {
                                                "Write custom protocol decoders or request/response rewriters in Python, Node, Shell, or Go."
                                            },
                                            cx,
                                        )
                                        .text_size(text::COMPACT),
                                    )
                                    .child(
                                        row()
                                            .mt_0p5()
                                            .items_center()
                                            .gap_1p5()
                                            .px_2p5()
                                            .py_1()
                                            .rounded(radius::CONTROL)
                                            .bg(theme.muted.opacity(0.65))
                                            .border_1()
                                            .border_color(theme.border.opacity(0.75))
                                            .child(
                                                data_text(scaffold_cmd, cx)
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(text::CAPTION)
                                                    .text_color(theme.foreground)
                                                    .truncate(),
                                            )
                                            .child(
                                                Button::new("plugins-copy-scaffold")
                                                    .xsmall()
                                                    .ghost()
                                                    .icon(IconName::Copy)
                                                    .on_click(move |_, _, cx| {
                                                        cx.write_to_clipboard(
                                                            ClipboardItem::new_string(
                                                                scaffold_copy.clone(),
                                                            ),
                                                        );
                                                    }),
                                            ),
                                    ),
                            )
                            .child(
                                Button::new("plugins-empty-install")
                                    .small()
                                    .outline()
                                    .rounded(radius::CONTROL)
                                    .icon(IconName::FolderOpen)
                                    .label(if is_zh {
                                        "安装插件目录…"
                                    } else {
                                        "Install Folder…"
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.install_external_plugin(cx);
                                    })),
                            ),
                    ),
            );
        } else {
            let mut ext_grid = div().flex_none().w_full().grid().grid_cols(3).gap_3();
            for (i, p) in external {
                ext_grid = ext_grid.child(self.render_plugin_card(p, i, locale, cx));
            }
            scroll = scroll.child(ext_grid);
        }

        scroll.into_any_element()
    }

    fn render_protobuf_tab(
        &mut self,
        window: &mut Window,
        is_zh: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ensure_proto_inputs(window, cx);
        let snap = self.stores.settings.read(cx).snapshot.plugins.clone();
        let filter = self
            .schema_search
            .as_ref()
            .map(|i| i.read(cx).value().trim().to_ascii_lowercase())
            .unwrap_or_default();

        let filtered_services: Vec<_> = snap
            .protobuf_services
            .iter()
            .filter(|s| filter.is_empty() || s.to_ascii_lowercase().contains(&filter))
            .cloned()
            .collect();
        let filtered_messages: Vec<_> = snap
            .protobuf_messages
            .iter()
            .filter(|m| filter.is_empty() || m.to_ascii_lowercase().contains(&filter))
            .cloned()
            .collect();

        let active_items = match self.inventory_tab {
            SchemaInventoryTab::Services => filtered_services,
            SchemaInventoryTab::Messages => filtered_messages,
        };

        let mut dirs_box = column().flex_none().w_full().gap_1p5();
        if snap.protobuf_config.include_dirs.is_empty() {
            dirs_box = dirs_box.child(
                muted(
                    if is_zh {
                        "未添加 .proto 源目录，点击「添加目录」加载协议文件。"
                    } else {
                        "No .proto source directories configured. Click + Add Dir to load schemas."
                    },
                    cx,
                )
                .text_size(text::CAPTION),
            );
        } else {
            for (i, dir) in snap.protobuf_config.include_dirs.iter().enumerate() {
                let dir_remove = dir.clone();
                dirs_box = dirs_box.child(
                    row()
                        .flex_none()
                        .w_full()
                        .justify_between()
                        .px_2p5()
                        .py_1p5()
                        .rounded(radius::CONTROL)
                        .bg(cx.theme().group_box)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            data_text(dir.clone(), cx)
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(text::CAPTION),
                        )
                        .child(
                            Button::new(("proto-rm-dir", i))
                                .xsmall()
                                .ghost()
                                .icon(IconName::Trash)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.remove_proto_dir(dir_remove.clone(), window, cx);
                                })),
                        ),
                );
            }
        }

        let mut inventory_list = column()
            .id("proto-inventory-scroll")
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .gap_1()
            .overflow_y_scroll();
        if active_items.is_empty() {
            inventory_list = inventory_list.child(
                muted(
                    if is_zh {
                        "暂无已编译的 Protobuf 符号。"
                    } else {
                        "No compiled Protobuf symbols match the filter."
                    },
                    cx,
                )
                .text_size(text::CAPTION)
                .p_2(),
            );
        } else {
            for (i, symbol) in active_items.iter().enumerate() {
                let copy_val = symbol.clone();
                inventory_list = inventory_list.child(
                    row()
                        .id(("proto-sym", i))
                        .flex_none()
                        .w_full()
                        .justify_between()
                        .px_2p5()
                        .py_1p5()
                        .rounded(radius::CONTROL)
                        .bg(cx.theme().group_box)
                        .border_1()
                        .border_color(cx.theme().border)
                        .child(
                            data_text(symbol.clone(), cx)
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(text::CAPTION),
                        )
                        .child(
                            Button::new(("proto-copy-sym", i))
                                .xsmall()
                                .ghost()
                                .icon(IconName::Copy)
                                .tooltip(if is_zh {
                                    "复制完整类型名"
                                } else {
                                    "Copy full type name"
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_val.clone(),
                                    ));
                                    this.stores
                                        .push_success_toast(format!("Copied `{copy_val}`"), cx);
                                })),
                        ),
                );
            }
        }

        let left_pane = column()
            .size_full()
            .pr_3()
            .gap_3()
            .child(
                column()
                    .flex_none()
                    .w_full()
                    .gap_2()
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_size(text::SECTION)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(if is_zh {
                                        ".proto 源目录"
                                    } else {
                                        ".proto Source Directories"
                                    }),
                            )
                            .child(
                                Button::new("proto-add-dir-btn")
                                    .small()
                                    .outline()
                                    .rounded(radius::CONTROL)
                                    .icon(IconName::FolderOpen)
                                    .label(if is_zh {
                                        "添加目录…"
                                    } else {
                                        "Add Dir…"
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.add_proto_dir(window, cx);
                                    })),
                            ),
                    )
                    .child(dirs_box),
            )
            .child(
                column()
                    .flex_1()
                    .min_h(px(0.))
                    .w_full()
                    .gap_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        row().w_full().justify_between().items_center().child(
                            segment_group(cx)
                                .child(
                                    segment_tab(
                                        "proto-inv-svcs",
                                        format!(
                                            "{} ({})",
                                            if is_zh { "RPC 服务" } else { "RPCs" },
                                            snap.protobuf_services.len()
                                        ),
                                        self.inventory_tab == SchemaInventoryTab::Services,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.inventory_tab = SchemaInventoryTab::Services;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    segment_tab(
                                        "proto-inv-msgs",
                                        format!(
                                            "{} ({})",
                                            if is_zh { "消息类型" } else { "Messages" },
                                            snap.protobuf_messages.len()
                                        ),
                                        self.inventory_tab == SchemaInventoryTab::Messages,
                                        cx,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.inventory_tab = SchemaInventoryTab::Messages;
                                            cx.notify();
                                        },
                                    )),
                                ),
                        ),
                    )
                    .when_some(self.schema_search.clone(), |col, inp| {
                        col.child(Input::new(&inp).small().cleanable(true))
                    })
                    .child(inventory_list),
            );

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
                        column()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_size(text::SECTION)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("protobuf.yaml"),
                            )
                            .child(
                                data_text(snap.protobuf_config_path.clone(), cx)
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(text::CAPTION)
                                    .text_color(cx.theme().muted_foreground),
                            ),
                    )
                    .child(
                        row()
                            .flex_none()
                            .gap_1p5()
                            .child(
                                Button::new("proto-reset-template")
                                    .small()
                                    .ghost()
                                    .h(height::CONTROL_SM)
                                    .rounded(radius::CONTROL)
                                    .label(if is_zh { "模板" } else { "Template" })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if let Some(ed) = this.proto_editor.clone() {
                                            ed.update(cx, |e, cx| {
                                                e.set_value(
                                                    DEFAULT_PROTOBUF_TEMPLATE.to_owned(),
                                                    window,
                                                    cx,
                                                )
                                            });
                                        }
                                    })),
                            )
                            .child(
                                Button::new("proto-save-compile")
                                    .small()
                                    .primary()
                                    .h(height::CONTROL_SM)
                                    .rounded(radius::CONTROL)
                                    .icon(IconName::Check)
                                    .label(if is_zh {
                                        "保存并编译 .proto"
                                    } else {
                                        "Save & Compile .proto"
                                    })
                                    .disabled(self.busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_protobuf_yaml(cx);
                                    })),
                            ),
                    ),
            )
            .when_some(self.proto_editor.clone(), |col, editor| {
                col.child(
                    div()
                        .flex_1()
                        .min_h(px(220.))
                        .w_full()
                        .rounded(radius::PANEL)
                        .border_1()
                        .border_color(cx.theme().border)
                        .bg(cx.theme().group_box)
                        .overflow_hidden()
                        .child(Editor::new(&editor).h_full()),
                )
            });

        div()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .child(
                h_resizable("protobuf-workbench-split")
                    .child(
                        resizable_panel()
                            .size(px(350.))
                            .size_range(px(270.)..px(480.))
                            .child(left_pane),
                    )
                    .child(resizable_panel().child(right_pane)),
            )
            .into_any_element()
    }
}

impl Render for PluginsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let is_zh = matches!(locale, Locale::ZhCn);
        let snap = self.stores.settings.read(cx).snapshot.plugins.clone();
        let active_count = snap.plugins.iter().filter(|p| p.enabled).count();
        let proto_enabled = snap.is_enabled(vela_domain::PLUGIN_PROTOBUF);
        let active_tab = if self.tab == PluginsTab::Protobuf && !proto_enabled {
            PluginsTab::Plugins
        } else {
            self.tab
        };

        let top_bar = row()
            .flex_none()
            .w_full()
            .justify_between()
            .items_center()
            .gap_3()
            .child(
                segment_group(cx)
                    .child(
                        segment_tab(
                            "plugins-tab-catalog",
                            format!(
                                "{} ({active_count}/{})",
                                if is_zh { "全部插件" } else { "All Plugins" },
                                snap.plugins.len()
                            ),
                            active_tab == PluginsTab::Plugins,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.tab = PluginsTab::Plugins;
                            cx.notify();
                        })),
                    )
                    .when(proto_enabled, |grp| {
                        grp.child(
                            segment_tab(
                                "plugins-tab-proto",
                                format!(
                                    "{} ({} .proto · {} types)",
                                    if is_zh {
                                        "Protobuf 协议配置"
                                    } else {
                                        "Protobuf Schemas"
                                    },
                                    snap.protobuf_loaded_files,
                                    snap.protobuf_message_types
                                ),
                                active_tab == PluginsTab::Protobuf,
                                cx,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.tab = PluginsTab::Protobuf;
                                cx.notify();
                            })),
                        )
                    }),
            )
            .child(
                row()
                    .flex_none()
                    .gap_1p5()
                    .child(
                        Button::new("plugins-top-install")
                            .small()
                            .outline()
                            .rounded(radius::CONTROL)
                            .icon(IconName::FolderOpen)
                            .label(if is_zh {
                                "安装插件…"
                            } else {
                                "Install Plugin…"
                            })
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.install_external_plugin(cx);
                            })),
                    )
                    .child(
                        Button::new("plugins-top-reload")
                            .small()
                            .outline()
                            .rounded(radius::CONTROL)
                            .icon(IconName::RefreshCw)
                            .label(if is_zh { "重新加载" } else { "Reload" })
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reload_plugins(cx);
                            })),
                    ),
            );

        let body = match active_tab {
            PluginsTab::Plugins => self.render_plugins_tab(locale, cx),
            PluginsTab::Protobuf => self.render_protobuf_tab(window, is_zh, cx),
        };

        column()
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .gap_3()
            .child(top_bar)
            .child(body)
    }
}
