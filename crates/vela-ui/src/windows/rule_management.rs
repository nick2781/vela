use super::{Locale, Text, bytes, card, column, control, data_text, error_text, muted, row, t};
use crate::{stores::AppStores, tokens::text};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
    },
    prelude::FluentBuilder as _,
    *,
};
use std::{collections::BTreeSet, sync::Arc};
use vela_domain::{Provider, ProviderKind, Rule, RulePreview, VelaError};

pub(super) struct RulesView {
    stores: AppStores,
    inputs: Option<(Entity<InputState>, Entity<InputState>)>,
    input_locale: Option<Locale>,
    rule_type: Option<String>,
    provider_view: Option<Entity<ProvidersView>>,
    see_providers: bool,
    testing: bool,
    preview: Option<Result<RulePreview, VelaError>>,
    exporting: bool,
    importing: bool,
    status: Option<Result<String, String>>,
    cached_snapshot_ptr: usize,
    cached_types: BTreeSet<String>,
    cached_filter_key: (usize, Option<String>, String),
    cached_visible: Vec<usize>,
    _subscriptions: Vec<Subscription>,
}

impl RulesView {
    pub(super) fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.rules, |_, _, cx| cx.notify()),
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
        ];
        Self {
            stores,
            inputs: None,
            input_locale: None,
            rule_type: None,
            provider_view: None,
            see_providers: false,
            testing: false,
            preview: None,
            exporting: false,
            importing: false,
            status: None,
            cached_snapshot_ptr: 0,
            cached_types: BTreeSet::new(),
            cached_filter_key: (0, None, String::new()),
            cached_visible: Vec::new(),
            _subscriptions: subscriptions,
        }
    }

    fn import(&mut self, cx: &mut Context<Self>) {
        if self.importing || self.exporting {
            return;
        }
        let locale = self.stores.locale(cx);
        let chosen = super::migration::choose_path(false, Text::ImportRules, locale, cx);
        let runtime = self.stores.runtime.clone();
        self.importing = true;
        self.status = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = match chosen.await {
                Ok(Some(path)) => Some(
                    runtime
                        .import_rules(path)
                        .await
                        .map(|count| format!("{} ({count})", t(locale, Text::RulesImported)))
                        .map_err(|error| error.to_string()),
                ),
                Ok(None) => None,
                Err(error) => Some(Err(error.to_string())),
            };
            let _ = view.update(cx, |view, cx| {
                view.importing = false;
                view.status = result;
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_imported(&mut self, cx: &mut Context<Self>) {
        if self.importing || self.exporting {
            return;
        }
        let locale = self.stores.locale(cx);
        let runtime = self.stores.runtime.clone();
        self.importing = true;
        self.status = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = runtime
                .clear_imported_rules()
                .await
                .map(|()| t(locale, Text::RulesCleared).to_owned())
                .map_err(|error| error.to_string());
            let _ = view.update(cx, |view, cx| {
                view.importing = false;
                view.status = Some(result);
                cx.notify();
            });
        })
        .detach();
    }

    fn export(&mut self, rules: Vec<Rule>, cx: &mut Context<Self>) {
        if self.exporting || self.importing || rules.is_empty() {
            return;
        }
        let locale = self.stores.locale(cx);
        let destination =
            cx.prompt_for_new_path(std::path::Path::new("."), Some("vela-rules.yaml"));
        let runtime = self.stores.runtime.clone();
        self.exporting = true;
        self.status = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = match destination.await {
                Ok(Ok(Some(path))) => Some(
                    runtime
                        .export_rules(path, rules)
                        .await
                        .map(|()| t(locale, Text::RulesExported).to_owned())
                        .map_err(|error| error.to_string()),
                ),
                Ok(Ok(None)) => None,
                Ok(Err(error)) => Some(Err(error.to_string())),
                Err(_) => None,
            };
            let _ = view.update(cx, |view, cx| {
                view.exporting = false;
                view.status = result;
                cx.notify();
            });
        })
        .detach();
    }

    fn test(&mut self, cx: &mut Context<Self>) {
        let Some((_, input)) = &self.inputs else {
            return;
        };
        let target = input.read(cx).value().trim().to_owned();
        if self.testing || target.is_empty() || !self.stores.settings.read(cx).snapshot.connected {
            return;
        }
        self.testing = true;
        self.preview = None;
        cx.notify();
        let runtime = self.stores.runtime.clone();
        cx.spawn(async move |view, cx| {
            let result = runtime.preview_rule(target.clone()).await;
            let _ = view.update(cx, |view, cx| {
                view.testing = false;
                if view
                    .inputs
                    .as_ref()
                    .is_some_and(|(_, input)| input.read(cx).value().trim() == target)
                {
                    view.preview = Some(result);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn inputs(
        &mut self,
        locale: Locale,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<InputState>, Entity<InputState>) {
        let inputs = if let Some(existing) = &self.inputs {
            existing.clone()
        } else {
            let search = cx.new(|cx| InputState::new(window, cx));
            let target = cx.new(|cx| InputState::new(window, cx));
            self._subscriptions
                .push(cx.subscribe(&search, |_, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                }));
            self._subscriptions
                .push(
                    cx.subscribe(&target, |view, _, event: &InputEvent, cx| match event {
                        InputEvent::Change => {
                            view.preview = None;
                            cx.notify();
                        }
                        InputEvent::PressEnter { .. } => view.test(cx),
                        _ => {}
                    }),
                );
            self.inputs = Some((search.clone(), target.clone()));
            (search, target)
        };
        if self.input_locale != Some(locale) {
            inputs.0.update(cx, |state, cx| {
                state.set_placeholder(t(locale, Text::SearchRules), window, cx)
            });
            inputs.1.update(cx, |state, cx| {
                state.set_placeholder(t(locale, Text::RuleTarget), window, cx)
            });
            self.input_locale = Some(locale);
        }
        inputs.clone()
    }

    fn test_panel(
        &self,
        target: Entity<InputState>,
        locale: Locale,
        cx: &mut Context<Self>,
    ) -> Div {
        let disabled = self.testing
            || target.read(cx).value().trim().is_empty()
            || !self.stores.settings.read(cx).snapshot.connected;
        let mut panel = card(cx)
            .p_3()
            .gap_2()
            .flex_none()
            .id("rule-tester")
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(crate::tokens::text::SECTION)
                    .child(t(locale, Text::RuleTester)),
            )
            .child(
                row()
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&target)
                                .id("rule-target")
                                .small()
                                .cleanable(true),
                        ),
                    )
                    .child(
                        Button::new("test-rule")
                            .small()
                            .icon(IconName::Play)
                            .disabled(disabled)
                            .label(t(
                                locale,
                                if self.testing {
                                    Text::Working
                                } else {
                                    Text::RuleTestAction
                                },
                            ))
                            .on_click(cx.listener(|view, _, _, cx| view.test(cx))),
                    ),
            );
        match &self.preview {
            Some(Ok(preview)) => {
                if let Some(rule) = &preview.unresolved {
                    panel = panel.child(result_line(Text::RuleUnresolved, rule, locale, cx));
                }
                if let Some(rule) = &preview.matched {
                    let label = if preview.unresolved.is_some() {
                        Text::RulePossibleCandidate
                    } else {
                        Text::RuleFirstCandidate
                    };
                    panel = panel.child(
                        result_line(label, rule, locale, cx)
                            .id("rule-preview-match")
                            .test_support(),
                    );
                } else if preview.unresolved.is_none() {
                    panel = panel.child(muted(t(locale, Text::RuleNoMatch), cx));
                }
            }
            Some(Err(error)) => panel = panel.child(error_text(error.to_string(), cx)),
            None => {}
        }
        div().child(panel).flex_none()
    }
}

fn result_line(label: Text, rule: &Rule, locale: Locale, cx: &App) -> Div {
    column()
        .gap_1()
        .min_w_0()
        .child(muted(t(locale, label), cx))
        .child(
            row()
                .flex_wrap()
                .min_w_0()
                .text_size(crate::tokens::text::BODY)
                .child(
                    div()
                        .text_color(cx.theme().accent_foreground)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(rule.policy.clone()),
                )
                .child(data_text(rule.kind.clone(), cx))
                .child(data_text(rule.payload.clone(), cx).min_w_0().truncate()),
        )
}

impl Render for RulesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let mut tabs = row().gap_1().flex_none();
        for (i, label) in [Text::RuleTable, Text::RuleProviders]
            .into_iter()
            .enumerate()
        {
            let selected = self.see_providers == (i == 1);
            tabs = tabs.child(
                Button::new(("rules-tab", i))
                    .small()
                    .text_size(crate::tokens::text::BODY)
                    .label(t(locale, label))
                    .selected(selected)
                    .custom(control(cx, selected, cx.theme().accent_foreground))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.see_providers = i == 1;
                        if view.see_providers && view.provider_view.is_none() {
                            view.provider_view = Some(cx.new(|cx| {
                                ProvidersView::new(ProviderKind::Rules, view.stores.clone(), cx)
                            }));
                        }
                        cx.notify();
                    })),
            );
        }
        let base = column().gap_2().size_full().min_h_0().child(tabs);
        if self.see_providers {
            return base.children(self.provider_view.clone());
        }
        let (search, target) = self.inputs(locale, window, cx);
        let snapshot = self.stores.rules.read(cx).0.clone();
        let snapshot_ptr = Arc::as_ptr(&snapshot) as usize;
        if self.cached_snapshot_ptr != snapshot_ptr {
            self.cached_types = snapshot
                .rules
                .iter()
                .map(|rule| rule.kind.clone())
                .collect();
            self.cached_snapshot_ptr = snapshot_ptr;
        }
        let types = self.cached_types.clone();
        let active_type = self
            .rule_type
            .as_deref()
            .filter(|kind| types.contains(*kind));
        let query = search.read(cx).value().trim().to_lowercase();
        let filter_key = (snapshot_ptr, active_type.map(str::to_owned), query);
        if self.cached_filter_key != filter_key {
            let query_ref = filter_key.2.as_str();
            self.cached_visible = snapshot
                .rules
                .iter()
                .enumerate()
                .filter_map(|(index, rule)| {
                    if active_type.is_none_or(|kind| kind == rule.kind)
                        && (query_ref.is_empty()
                            || [&rule.kind, &rule.payload, &rule.policy]
                                .into_iter()
                                .any(|text| text.to_lowercase().contains(query_ref)))
                    {
                        Some(index)
                    } else {
                        None
                    }
                })
                .collect();
            self.cached_filter_key = filter_key;
        }
        let visible = self.cached_visible.clone();
        let count = visible.len();
        let total_count = snapshot.rules.len();
        let filtered = count != total_count;
        let owner = cx.entity().downgrade();
        let active_type_owned = active_type.map(str::to_owned);
        let filter_active = active_type.is_some();
        let filter = Button::new("rule-type-filter")
            .small()
            .icon(IconName::ListFilter)
            .label(
                active_type
                    .unwrap_or(t(locale, Text::AllRuleTypes))
                    .to_owned(),
            )
            .child(Icon::new(IconName::ChevronDown).xsmall())
            .when(filter_active, |button| {
                button
                    .selected(true)
                    .custom(control(cx, true, cx.theme().accent_foreground))
            })
            .dropdown_menu(move |menu, _, _| {
                let owner_clear = owner.clone();
                let mut menu = menu.item(
                    PopupMenuItem::new(t(locale, Text::AllRuleTypes))
                        .checked(active_type_owned.is_none())
                        .on_click(move |_, _, cx| {
                            let _ = owner_clear.update(cx, |view, cx| {
                                view.rule_type = None;
                                cx.notify();
                            });
                        }),
                );
                for kind in &types {
                    let owner = owner.clone();
                    let kind = kind.clone();
                    let checked = active_type_owned.as_deref() == Some(kind.as_str());
                    menu = menu.item(PopupMenuItem::new(kind.clone()).checked(checked).on_click(
                        move |_, _, cx| {
                            let _ = owner.update(cx, |view, cx| {
                                view.rule_type = Some(kind.clone());
                                cx.notify();
                            });
                        },
                    ));
                }
                menu
            });
        let table = column()
            .gap_0()
            .flex_1()
            .min_h_0()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().group_box)
            .rounded(px(8.))
            .overflow_hidden();
        let imported_count = snapshot.imported_count;
        let export_rules: Vec<Rule> = visible
            .iter()
            .filter_map(|index| snapshot.rules.get(*index).cloned())
            .collect();
        let table = if visible.is_empty() {
            table.child(div().p_3().child(muted(t(locale, Text::RuleNoResults), cx)))
        } else {
            table
                .child(
                    rule_row(
                        t(locale, Text::RuleType).into(),
                        t(locale, Text::RuleDestination).into(),
                        t(locale, Text::Policy).into(),
                        true,
                        cx,
                    )
                    .bg(cx.theme().list_head)
                    .font_weight(FontWeight::MEDIUM)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .text_color(cx.theme().muted_foreground),
                )
                .child(
                    uniform_list("rules", visible.len(), move |range, _, cx| {
                        range
                            .filter_map(|index| {
                                snapshot.rules.get(visible[index]).map(|rule| {
                                    rule_row(
                                        rule.kind.clone(),
                                        rule.payload.clone(),
                                        rule.policy.clone(),
                                        false,
                                        cx,
                                    )
                                    .bg(if index.is_multiple_of(2) {
                                        cx.theme().colors.list
                                    } else {
                                        cx.theme().list_even
                                    })
                                    .hover(|row| row.bg(cx.theme().list_hover))
                                    .when(rule.disabled, |row| {
                                        row.text_color(cx.theme().muted_foreground)
                                    })
                                })
                            })
                            .collect::<Vec<_>>()
                    })
                    .size_full(),
                )
        };
        let busy = self.importing || self.exporting;
        let actions_owner = cx.entity().downgrade();
        let export_label = if filtered && !export_rules.is_empty() {
            format!("{} ({count})", t(locale, Text::ExportRules))
        } else {
            t(locale, Text::ExportRules).to_owned()
        };
        let actions_menu = Button::new("rules-actions-menu")
            .small()
            .icon(IconName::Ellipsis)
            .tooltip(t(locale, Text::RuleActions))
            .accessibility_label(t(locale, Text::RuleActions))
            .disabled(busy)
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let import_owner = actions_owner.clone();
                let export_owner = actions_owner.clone();
                let clear_owner = actions_owner.clone();
                let export_payload = export_rules.clone();
                let export_disabled = busy || export_payload.is_empty();
                let menu = menu
                    .item(
                        PopupMenuItem::new(t(locale, Text::ImportRules))
                            .icon(IconName::Download)
                            .disabled(busy)
                            .on_click(move |_, _, cx| {
                                let _ = import_owner.update(cx, |view, cx| view.import(cx));
                            }),
                    )
                    .item(
                        PopupMenuItem::new(export_label.clone())
                            .icon(IconName::Upload)
                            .disabled(export_disabled)
                            .on_click(move |_, _, cx| {
                                let rules = export_payload.clone();
                                let _ = export_owner.update(cx, |view, cx| view.export(rules, cx));
                            }),
                    );
                if imported_count > 0 {
                    menu.item(PopupMenuItem::separator()).item(
                        PopupMenuItem::new(format!(
                            "{} ({imported_count})",
                            t(locale, Text::ClearImportedRules)
                        ))
                        .icon(IconName::Trash)
                        .danger()
                        .disabled(busy)
                        .on_click(move |_, _, cx| {
                            let _ = clear_owner.update(cx, |view, cx| view.clear_imported(cx));
                        }),
                    )
                } else {
                    menu
                }
            });
        let count_text = if filtered {
            format!("{count} / {total_count}")
        } else {
            count.to_string()
        };
        let mut toolbar = row()
            .gap_1p5()
            .flex_none()
            .child(
                div().flex_1().min_w(px(180.)).child(
                    Input::new(&search)
                        .id("rule-search")
                        .small()
                        .cleanable(true)
                        .prefix(Icon::new(IconName::Search).xsmall()),
                ),
            )
            .child(filter);
        if imported_count > 0 {
            toolbar = toolbar.child(
                div()
                    .flex_none()
                    .px_2()
                    .py(px(3.))
                    .rounded(px(6.))
                    .bg(cx.theme().accent)
                    .text_color(cx.theme().accent_foreground)
                    .text_size(text::BADGE)
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .child(format!(
                        "{} {imported_count}",
                        t(locale, Text::ImportedProfiles)
                    )),
            );
        }
        toolbar = toolbar
            .child(
                data_text(count_text, cx)
                    .flex_none()
                    .px_2()
                    .py(px(3.))
                    .rounded(px(6.))
                    .bg(cx.theme().list_head)
                    .border_1()
                    .border_color(cx.theme().border)
                    .text_size(text::CAPTION)
                    .text_color(cx.theme().muted_foreground)
                    .whitespace_nowrap(),
            )
            .child(actions_menu);
        let mut content = base
            .child(self.test_panel(target, locale, cx))
            .child(toolbar);
        if let Some(result) = &self.status {
            let tone = if result.is_ok() {
                cx.theme().success
            } else {
                cx.theme().danger
            };
            content = content.child(
                row()
                    .flex_none()
                    .justify_between()
                    .px_2p5()
                    .py_1p5()
                    .rounded(px(8.))
                    .bg(tone.opacity(0.10))
                    .border_1()
                    .border_color(tone.opacity(0.24))
                    .child(
                        div()
                            .text_size(crate::tokens::text::BODY)
                            .text_color(tone)
                            .child(match result {
                                Ok(message) | Err(message) => message.clone(),
                            }),
                    )
                    .child(
                        Button::new("dismiss-rule-status")
                            .xsmall()
                            .ghost()
                            .icon(IconName::CircleX)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.status = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        content.child(table)
    }
}

fn rule_row(kind: String, target: String, policy: String, header: bool, cx: &App) -> Div {
    let policy_color = if header {
        cx.theme().muted_foreground
    } else if policy.eq_ignore_ascii_case("DIRECT") {
        cx.theme().success
    } else if policy.eq_ignore_ascii_case("REJECT") || policy.eq_ignore_ascii_case("REJECT-DROP") {
        cx.theme().danger
    } else {
        cx.theme().accent_foreground
    };
    let destination = if header {
        div().flex_1().min_w_0().truncate().child(target)
    } else {
        data_text(target, cx).flex_1().min_w_0().truncate()
    };
    row()
        .h(px(38.))
        .w_full()
        .px_3()
        .text_size(if header {
            crate::tokens::text::CAPTION
        } else {
            crate::tokens::text::BODY
        })
        .flex_none()
        .child(
            div()
                .w(px(154.))
                .flex_none()
                .whitespace_nowrap()
                .truncate()
                .child(kind),
        )
        .child(destination)
        .child(
            div()
                .w(px(154.))
                .flex_none()
                .whitespace_nowrap()
                .truncate()
                .text_color(policy_color)
                .when(!header, |cell| cell.font_weight(FontWeight::MEDIUM))
                .child(policy),
        )
}

pub(super) struct ProvidersView {
    stores: AppStores,
    kind: ProviderKind,
    pending: bool,
    data: Arc<Vec<Provider>>,
    error: Option<VelaError>,
    _subscription: Subscription,
}

impl ProvidersView {
    pub(super) fn new(kind: ProviderKind, stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&stores.settings, |_, _, cx| cx.notify());
        let mut view = Self {
            stores,
            kind,
            pending: false,
            data: Arc::default(),
            error: None,
            _subscription: subscription,
        };
        view.load(None, cx);
        view
    }

    fn load(&mut self, update: Option<String>, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.pending = true;
        self.error = None;
        cx.notify();
        let runtime = self.stores.runtime.clone();
        let kind = self.kind;
        cx.spawn(async move |view, cx| {
            let result = runtime.providers(kind, update).await;
            let _ = view.update(cx, |view, cx| {
                view.pending = false;
                match result {
                    Ok(data) => view.data = Arc::new(data),
                    Err(error) => {
                        view.stores.push_error_toast(error.to_string(), cx);
                        view.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for ProvidersView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let data = self.data.clone();
        let pending = self.pending;
        let owner = cx.entity().downgrade();
        let refresh = Button::new("reload-providers")
            .small()
            .ghost()
            .icon(IconName::RefreshCw)
            .label(t(
                locale,
                if pending {
                    Text::Working
                } else {
                    Text::Refresh
                },
            ))
            .disabled(pending)
            .on_click(cx.listener(|view, _, _, cx| view.load(None, cx)));
        let mut view = column()
            .gap_2()
            .size_full()
            .min_h_0()
            .child(row().justify_end().flex_none().child(refresh));
        if let Some(error) = &self.error {
            view = view.child(error_text(error.to_string(), cx));
        } else if data.is_empty() && !pending {
            view = view.child(muted(t(locale, Text::NoProviders), cx));
        }
        let panel = column()
            .gap_0()
            .min_h_0()
            .flex_1()
            .rounded(px(8.))
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().group_box)
            .overflow_hidden()
            .child(
                provider_row()
                    .bg(cx.theme().list_head)
                    .font_weight(FontWeight::MEDIUM)
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(t(locale, Text::ProviderName)),
                    )
                    .child(
                        div()
                            .w(px(154.))
                            .flex_none()
                            .whitespace_nowrap()
                            .child(t(locale, Text::ProviderSource)),
                    )
                    .child(
                        div()
                            .w(px(64.))
                            .flex_none()
                            .whitespace_nowrap()
                            .text_right()
                            .child(t(locale, Text::ProviderCount)),
                    )
                    .child(
                        div()
                            .w(px(140.))
                            .flex_none()
                            .whitespace_nowrap()
                            .text_right()
                            .child(t(locale, Text::ProviderUpdated)),
                    )
                    .child(div().w(px(34.)).flex_none()),
            );
        view.child(
            panel.child(
                uniform_list("provider-list", data.len(), move |range, _, cx| {
                    range
                        .filter_map(|index| {
                            data.get(index).map(|provider| {
                                let name = provider.name.clone();
                                let owner = owner.clone();
                                let source =
                                    [&provider.source_kind, &provider.behavior, &provider.format]
                                        .into_iter()
                                        .filter(|detail| !detail.is_empty())
                                        .map(String::as_str)
                                        .collect::<Vec<_>>()
                                        .join(" · ");
                                let mut identity = column().gap_0().min_w_0().flex_1().child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .truncate()
                                        .child(name.clone()),
                                );
                                if let Some(usage) = &provider.usage {
                                    identity = identity.child(
                                        data_text(
                                            format!(
                                                "{} / {}",
                                                bytes(usage.upload.saturating_add(usage.download)),
                                                usage.total.map_or("—".into(), bytes)
                                            ),
                                            cx,
                                        )
                                        .text_size(crate::tokens::text::COMPACT)
                                        .text_color(cx.theme().muted_foreground)
                                        .truncate(),
                                    );
                                }
                                provider_row()
                                    .bg(if index.is_multiple_of(2) {
                                        cx.theme().colors.list
                                    } else {
                                        cx.theme().list_even
                                    })
                                    .hover(|row| row.bg(cx.theme().list_hover))
                                    .child(identity)
                                    .child(
                                        div()
                                            .w(px(154.))
                                            .flex_none()
                                            .whitespace_nowrap()
                                            .truncate()
                                            .child(source),
                                    )
                                    .child(
                                        data_text(provider.count.to_string(), cx)
                                            .w(px(64.))
                                            .flex_none()
                                            .whitespace_nowrap()
                                            .text_right(),
                                    )
                                    .child(
                                        data_text(
                                            provider.updated.clone().unwrap_or_else(|| "—".into()),
                                            cx,
                                        )
                                        .w(px(140.))
                                        .flex_none()
                                        .whitespace_nowrap()
                                        .truncate()
                                        .text_right(),
                                    )
                                    .child(
                                        Button::new(("update-provider", index))
                                            .xsmall()
                                            .ghost()
                                            .w(px(34.))
                                            .icon(IconName::RefreshCw)
                                            .tooltip(t(locale, Text::Refresh))
                                            .accessibility_label(t(locale, Text::Refresh))
                                            .disabled(pending)
                                            .on_click(move |_, _, cx| {
                                                let _ = owner.update(cx, |view, cx| {
                                                    view.load(Some(name.clone()), cx)
                                                });
                                            }),
                                    )
                            })
                        })
                        .collect::<Vec<_>>()
                })
                .size_full(),
            ),
        )
    }
}

fn provider_row() -> Div {
    row()
        .h(px(52.))
        .w_full()
        .px_3()
        .text_size(crate::tokens::text::BODY)
        .flex_none()
}
