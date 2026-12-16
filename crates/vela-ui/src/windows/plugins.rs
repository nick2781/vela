use super::{Page, column, data_text, muted, row, segment_group, segment_tab};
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
use vela_domain::{
    PLUGIN_CAPTURE, PLUGIN_DIAGNOSTICS, PLUGIN_GRAPHQL, PLUGIN_JWT, PLUGIN_PROTOBUF,
    PLUGIN_ROUTING, PLUGIN_SSE, PLUGIN_TOOLBOX, PLUGIN_YAML_RULES, PluginHealth, PluginInfo,
    PluginKind, PluginOrigin,
};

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum PluginFilter {
    All,
    BuiltIn,
    Custom,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScaffoldLang {
    Rust,
    Go,
    Node,
    Python,
    Shell,
}

impl ScaffoldLang {
    const ALL: [Self; 5] = [Self::Rust, Self::Go, Self::Node, Self::Python, Self::Shell];

    fn label(self) -> &'static str {
        match self {
            Self::Rust => "Rust",
            Self::Go => "Go",
            Self::Node => "Node.js",
            Self::Python => "Python",
            Self::Shell => "Shell",
        }
    }

    fn cli_arg(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Go => "go",
            Self::Node => "node",
            Self::Python => "python",
            Self::Shell => "shell",
        }
    }

    fn command(self) -> String {
        format!(
            "vela plugin new my-plugin --lang {} --install --link",
            self.cli_arg()
        )
    }
}

pub(super) struct PluginsView {
    stores: AppStores,
    tab: PluginsTab,
    filter: PluginFilter,
    scaffold_lang: ScaffoldLang,
    inventory_tab: SchemaInventoryTab,
    schema_search: Option<Entity<InputState>>,
    proto_editor: Option<Entity<EditorState>>,
    expanded_diag_plugin: Option<String>,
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
        let initial_filter = match std::env::var("VELA_MOCK_PLUGINS_FILTER")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "builtin" | "built-in" => PluginFilter::BuiltIn,
            "custom" | "external" => PluginFilter::Custom,
            _ => PluginFilter::All,
        };
        Self {
            stores,
            tab: initial_tab,
            filter: initial_filter,
            scaffold_lang: ScaffoldLang::Rust,
            inventory_tab: SchemaInventoryTab::Services,
            schema_search: None,
            proto_editor: None,
            expanded_diag_plugin: None,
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
        let is_proto = plugin.id == PLUGIN_PROTOBUF;
        let is_builtin = plugin.origin == PluginOrigin::BuiltIn;
        let is_external = plugin.origin == PluginOrigin::External;
        let has_diag = plugin.last_error.is_some() || plugin.last_stderr.is_some();
        let diag_expanded = self.expanded_diag_plugin.as_deref() == Some(plugin.id.as_str());
        let theme = cx.theme().clone();
        let dark = theme.mode.is_dark();
        let pill_alpha = if dark { 0.18 } else { 0.12 };

        let (status_label, status_color) = match &plugin.health {
            PluginHealth::Active => (if is_zh { "已启用" } else { "Active" }, theme.success),
            PluginHealth::Disabled => (
                if is_zh { "已停用" } else { "Disabled" },
                theme.muted_foreground,
            ),
            PluginHealth::Error { .. } => (if is_zh { "异常" } else { "Error" }, theme.danger),
        };
        let (icon, icon_accent) = match plugin.id.as_str() {
            PLUGIN_CAPTURE => (IconName::Bug, theme.chart_1),
            PLUGIN_ROUTING => (IconName::Waypoints, theme.chart_3),
            PLUGIN_DIAGNOSTICS => (IconName::Radar, theme.chart_2),
            PLUGIN_YAML_RULES => (IconName::FileCode, theme.chart_4),
            PLUGIN_PROTOBUF => (IconName::LayoutGrid, theme.chart_2),
            PLUGIN_SSE => (IconName::Zap, theme.primary),
            PLUGIN_JWT => (IconName::Shield, theme.chart_1),
            PLUGIN_GRAPHQL => (IconName::FileCode, theme.warning),
            PLUGIN_TOOLBOX => (IconName::Command, theme.chart_3),
            _ => match plugin.kind {
                PluginKind::Capture => (IconName::Bug, theme.chart_1),
                PluginKind::Routing => (IconName::Waypoints, theme.chart_3),
                PluginKind::Diagnostics => (IconName::Radar, theme.chart_2),
                PluginKind::RuleEngine => (IconName::FileCode, theme.chart_4),
                PluginKind::ProtocolDecoder => (IconName::LayoutGrid, theme.chart_2),
                PluginKind::Toolbox => (IconName::Command, theme.chart_3),
                PluginKind::External => (IconName::SquareTerminal, theme.primary),
            },
        };
        let icon_fg = if plugin.enabled {
            icon_accent
        } else {
            theme.muted_foreground
        };
        let icon_bg = if plugin.enabled {
            icon_accent.opacity(if dark { 0.18 } else { 0.11 })
        } else {
            theme.secondary
        };

        let quick_nav: Option<(IconName, Text, Page)> = match plugin.id.as_str() {
            PLUGIN_TOOLBOX => Some((IconName::Command, Text::PluginOpenTools, Page::Tools)),
            PLUGIN_YAML_RULES => Some((
                IconName::FileCode,
                Text::PluginOpenRewrite,
                Page::RewriteRules,
            )),
            PLUGIN_CAPTURE | PLUGIN_SSE | PLUGIN_JWT | PLUGIN_GRAPHQL => {
                Some((IconName::Bug, Text::PluginOpenCapture, Page::Capture))
            }
            PLUGIN_DIAGNOSTICS => {
                Some((IconName::Radar, Text::PluginOpenProbe, Page::Connectivity))
            }
            PLUGIN_ROUTING => Some((IconName::Waypoints, Text::PluginOpenPolicy, Page::Policy)),
            _ => None,
        };

        let mut badges = row().w_full().flex_wrap().items_center().gap_1();
        if plugin.toggleable {
            if is_builtin {
                badges = badges.child(
                    div()
                        .flex_none()
                        .px_1p5()
                        .py(px(1.))
                        .rounded(radius::BADGE)
                        .bg(theme.primary.opacity(pill_alpha))
                        .text_size(text::BADGE)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.primary)
                        .child(t(locale, Text::BadgeBuiltIn)),
                );
            } else if plugin.official {
                badges = badges.child(
                    div()
                        .flex_none()
                        .px_1p5()
                        .py(px(1.))
                        .rounded(radius::BADGE)
                        .bg(theme.success.opacity(pill_alpha))
                        .text_size(text::BADGE)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.success)
                        .child(t(locale, Text::BadgeOfficial)),
                );
            } else {
                badges = badges.child(
                    div()
                        .flex_none()
                        .px_1p5()
                        .py(px(1.))
                        .rounded(radius::BADGE)
                        .bg(theme.chart_4.opacity(pill_alpha))
                        .text_size(text::BADGE)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.chart_4)
                        .child(t(locale, Text::BadgeCustom)),
                );
            }
        }
        for surface in &plugin.ui_surfaces {
            badges = badges.child(
                div()
                    .flex_none()
                    .px_1p5()
                    .py(px(1.))
                    .rounded(radius::BADGE)
                    .bg(theme.muted.opacity(if dark { 0.85 } else { 0.9 }))
                    .border_1()
                    .border_color(theme.border.opacity(0.7))
                    .text_size(text::BADGE)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.foreground.opacity(0.85))
                    .child(surface.clone()),
            );
        }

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
            .border_color(theme.border)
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
                                    .gap_2p5()
                                    .child(
                                        div()
                                            .flex_none()
                                            .size(px(32.))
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
                            .child(if plugin.toggleable {
                                Switch::new(("plugin-page-switch", idx))
                                    .small()
                                    .checked(plugin.enabled)
                                    .disabled(self.busy)
                                    .on_click(cx.listener(move |this, checked, _, cx| {
                                        this.toggle_plugin(plugin_id.clone(), *checked, cx);
                                    }))
                                    .into_any_element()
                            } else {
                                let (badge_bg, badge_border, badge_fg) = if dark {
                                    (
                                        hsla(199. / 360., 0.95, 0.56, 0.24),
                                        hsla(199. / 360., 0.95, 0.68, 0.62),
                                        hsla(198. / 360., 1.0, 0.80, 1.0),
                                    )
                                } else {
                                    (
                                        hsla(203. / 360., 0.94, 0.46, 0.15),
                                        hsla(203. / 360., 0.92, 0.42, 0.50),
                                        hsla(205. / 360., 0.95, 0.34, 1.0),
                                    )
                                };
                                row()
                                    .flex_none()
                                    .items_center()
                                    .gap_1()
                                    .px_1p5()
                                    .py(px(2.))
                                    .rounded(radius::BADGE)
                                    .bg(badge_bg)
                                    .border_1()
                                    .border_color(badge_border)
                                    .child(
                                        Icon::new(IconName::CircleCheck)
                                            .size(px(11.5))
                                            .text_color(badge_fg),
                                    )
                                    .child(
                                        div()
                                            .text_size(text::BADGE)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(badge_fg)
                                            .child(t(locale, Text::BadgeBuiltIn)),
                                    )
                                    .into_any_element()
                            }),
                    )
                    .child(badges)
                    .child(
                        muted(plugin.description.clone(), cx)
                            .text_size(text::COMPACT)
                            .line_height(px(17.5)),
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
                                    .w(px(10.))
                                    .h(px(10.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(div().size(px(6.)).rounded_full().bg(status_color)),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .text_size(text::CAPTION)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(status_color)
                                    .child(status_label),
                            )
                            .when(is_external && !plugin.hooks.is_empty(), |r| {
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
                    .child(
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
                                        .label(t(locale, Text::PluginOpenSchemas))
                                        .disabled(!plugin.enabled)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.tab = PluginsTab::Protobuf;
                                            cx.notify();
                                        })),
                                )
                            })
                            .when_some(quick_nav, |r, (nav_icon, nav_label, target_page)| {
                                let nav_stores = self.stores.clone();
                                r.child(
                                    Button::new(("plugin-open-surface", idx))
                                        .xsmall()
                                        .outline()
                                        .rounded(radius::CONTROL)
                                        .icon(nav_icon)
                                        .label(t(locale, nav_label))
                                        .disabled(!plugin.enabled)
                                        .on_click(move |_, _, cx| {
                                            nav_stores.navigate_to(target_page, cx);
                                        }),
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
                                            this.test_external_plugin(plugin_id_test.clone(), cx);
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
                                            "Uninstall plugin"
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
                    ),
            )
    }

    fn render_plugins_tab(&self, locale: Locale, cx: &mut Context<Self>) -> AnyElement {
        let is_zh = matches!(locale, Locale::ZhCn);
        let snap = self.stores.settings.read(cx).snapshot.plugins.clone();
        let theme = cx.theme().clone();
        let dark = theme.mode.is_dark();
        let pill_alpha = if dark { 0.18 } else { 0.12 };

        let total_count = snap.plugins.len();
        let enabled_count = snap.plugins.iter().filter(|p| p.enabled).count();
        let builtin_count = snap
            .plugins
            .iter()
            .filter(|p| p.origin == PluginOrigin::BuiltIn)
            .count();
        let custom_count = snap
            .plugins
            .iter()
            .filter(|p| p.origin == PluginOrigin::External)
            .count();

        let visible: Vec<(usize, &PluginInfo)> = snap
            .plugins
            .iter()
            .enumerate()
            .filter(|(_, p)| match self.filter {
                PluginFilter::All => true,
                PluginFilter::BuiltIn => p.origin == PluginOrigin::BuiltIn,
                PluginFilter::Custom => p.origin == PluginOrigin::External,
            })
            .collect();

        let filter_bar = row()
            .flex_none()
            .w_full()
            .justify_between()
            .items_center()
            .gap_3()
            .child(
                segment_group(cx)
                    .child(
                        segment_tab(
                            "plugins-filter-all",
                            format!("{} ({total_count})", t(locale, Text::PluginFilterAll)),
                            self.filter == PluginFilter::All,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.filter = PluginFilter::All;
                            cx.notify();
                        })),
                    )
                    .child(
                        segment_tab(
                            "plugins-filter-builtin",
                            format!("{} ({builtin_count})", t(locale, Text::PluginFilterBuiltIn)),
                            self.filter == PluginFilter::BuiltIn,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.filter = PluginFilter::BuiltIn;
                            cx.notify();
                        })),
                    )
                    .child(
                        segment_tab(
                            "plugins-filter-custom",
                            format!("{} ({custom_count})", t(locale, Text::PluginFilterCustom)),
                            self.filter == PluginFilter::Custom,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.filter = PluginFilter::Custom;
                            cx.notify();
                        })),
                    ),
            )
            .child(
                muted(
                    if is_zh {
                        format!(
                            "已启用 {enabled_count}/{total_count} · 内置插件始终启用，自定义 JSON-RPC 插件支持开关与管理"
                        )
                    } else {
                        format!(
                            "{enabled_count}/{total_count} active · Built-in plugins are always active; custom JSON-RPC plugins can be toggled"
                        )
                    },
                    cx,
                )
                .text_size(text::CAPTION)
                .truncate(),
            );

        let mut unified_grid = div().flex_none().w_full().grid().grid_cols(3).gap_3();
        for (i, p) in &visible {
            unified_grid = unified_grid.child(self.render_plugin_card(p, *i, locale, cx));
        }

        // Compact "Build Custom Plugins in Any Language" card
        let scaffold_cmd = self.scaffold_lang.command();
        let scaffold_copy = scaffold_cmd.clone();
        let copy_stores = self.stores.clone();

        let mut lang_tabs = segment_group(cx);
        for (idx, lang) in ScaffoldLang::ALL.into_iter().enumerate() {
            lang_tabs = lang_tabs.child(
                segment_tab(
                    ("plugins-scaffold-lang", idx),
                    lang.label(),
                    self.scaffold_lang == lang,
                    cx,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.scaffold_lang = lang;
                    cx.notify();
                })),
            );
        }

        let sdk_guide_card = column()
            .flex_none()
            .w_full()
            .p_4()
            .gap_3()
            .rounded(radius::CARD)
            .bg(theme.group_box)
            .border_1()
            .border_color(theme.border)
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .gap_3()
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(
                                row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Icon::new(IconName::SquareTerminal)
                                            .small()
                                            .text_color(theme.primary),
                                    )
                                    .child(
                                        div()
                                            .text_size(text::SECTION)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.foreground)
                                            .child(t(locale, Text::BuildCustomPluginTitle)),
                                    ),
                            )
                            .child(
                                muted(t(locale, Text::BuildCustomPluginDesc), cx)
                                    .text_size(text::COMPACT),
                            ),
                    )
                    .child(
                        Button::new("plugins-sdk-install-folder")
                            .small()
                            .outline()
                            .rounded(radius::CONTROL)
                            .icon(IconName::FolderOpen)
                            .label(if is_zh {
                                "安装插件目录…"
                            } else {
                                "Install Folder…"
                            })
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.install_external_plugin(cx);
                            })),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap_2p5()
                    .child(lang_tabs)
                    .child(
                        row()
                            .flex_1()
                            .min_w(px(300.))
                            .items_center()
                            .gap_1p5()
                            .px_2p5()
                            .py_1()
                            .rounded(radius::CONTROL)
                            .bg(theme.muted.opacity(0.65))
                            .border_1()
                            .border_color(theme.border.opacity(0.8))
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
                                    .label(t(locale, Text::Copy))
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            scaffold_copy.clone(),
                                        ));
                                        copy_stores.push_success_toast(
                                            if is_zh {
                                                "已复制插件脚手架命令"
                                            } else {
                                                "Copied plugin scaffold command."
                                            },
                                            cx,
                                        );
                                    }),
                            ),
                    ),
            )
            .child(
                column()
                    .w_full()
                    .gap_1p5()
                    .pt_2p5()
                    .border_t_1()
                    .border_color(theme.border.opacity(0.6))
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(text::CAPTION)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.foreground)
                                    .child(t(locale, Text::CustomPluginHooksTitle)),
                            )
                            .child(
                                data_text(snap.plugins_dir.clone(), cx)
                                    .text_size(text::BADGE)
                                    .text_color(theme.muted_foreground)
                                    .truncate(),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .grid()
                            .grid_cols(2)
                            .gap_2()
                            .child(
                                row()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .gap_2()
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded(radius::CONTROL)
                                    .bg(theme.muted.opacity(0.42))
                                    .border_1()
                                    .border_color(theme.border.opacity(0.6))
                                    .child(
                                        data_text("decode_payload", cx)
                                            .flex_none()
                                            .px_1p5()
                                            .py(px(1.))
                                            .rounded(radius::BADGE)
                                            .bg(theme.chart_2.opacity(pill_alpha))
                                            .text_size(text::BADGE)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.chart_2),
                                    )
                                    .child(
                                        muted(t(locale, Text::CustomPluginHookDecode), cx)
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(text::CAPTION),
                                    ),
                            )
                            .child(
                                row()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .gap_2()
                                    .px_2p5()
                                    .py_1p5()
                                    .rounded(radius::CONTROL)
                                    .bg(theme.muted.opacity(0.42))
                                    .border_1()
                                    .border_color(theme.border.opacity(0.6))
                                    .child(
                                        data_text("rewrite_request / rewrite_response", cx)
                                            .flex_none()
                                            .px_1p5()
                                            .py(px(1.))
                                            .rounded(radius::BADGE)
                                            .bg(theme.chart_4.opacity(pill_alpha))
                                            .text_size(text::BADGE)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.chart_4),
                                    )
                                    .child(
                                        muted(t(locale, Text::CustomPluginHookRewrite), cx)
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(text::CAPTION),
                                    ),
                            ),
                    ),
            );

        let mut scroll = column()
            .id("plugins-catalog-scroll")
            .flex_1()
            .min_h(px(0.))
            .w_full()
            .gap_3()
            .pb_2()
            .overflow_y_scroll()
            .child(filter_bar);

        if visible.is_empty() {
            scroll = scroll.child(
                div()
                    .flex_none()
                    .w_full()
                    .px_4()
                    .py_3()
                    .rounded(radius::CARD)
                    .bg(theme.group_box)
                    .border_1()
                    .border_color(theme.border)
                    .child(muted(
                        if is_zh {
                            "暂未安装第三方自定义插件。可在下方任意语言模板一键脚手架生成，或点击「安装插件目录…」。"
                        } else {
                            "No custom external plugins installed yet. Scaffold one in any language below or click Install Folder…"
                        },
                        cx,
                    )),
            );
        } else {
            scroll = scroll.child(unified_grid);
        }

        scroll = scroll.child(sdk_guide_card);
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
