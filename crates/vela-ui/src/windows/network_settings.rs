use super::{
    Locale, Text, card, column, data_text, error_text, muted, row, segment_control, segment_group,
    t,
};
use crate::{stores::AppStores, tokens::text};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        switch::Switch,
    },
    prelude::FluentBuilder as _,
    *,
};
use vela_domain::{
    AppCommand, NetworkAutomationRule, NetworkAutomationSettings, NetworkMatchKind, OutboundMode,
    ProxyBypassSettings,
};

pub(super) struct NetworkSettingsView {
    stores: AppStores,
    bypass_input: Option<Entity<InputState>>,
    bypass_synced: Option<String>,
    bypass_error: Option<String>,
    rule_name_input: Option<Entity<InputState>>,
    rule_pattern_input: Option<Entity<InputState>>,
    input_locale: Option<Locale>,
    draft_kind: NetworkMatchKind,
    draft_mode: Option<OutboundMode>,
    draft_proxy: Option<bool>,
    next_rule_seq: u64,
    _subscriptions: Vec<Subscription>,
}

impl NetworkSettingsView {
    pub(super) fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![cx.observe(&stores.settings, |_, _, cx| cx.notify())];
        Self {
            stores,
            bypass_input: None,
            bypass_synced: None,
            bypass_error: None,
            rule_name_input: None,
            rule_pattern_input: None,
            input_locale: None,
            draft_kind: NetworkMatchKind::Ssid,
            draft_mode: Some(OutboundMode::Direct),
            draft_proxy: None,
            next_rule_seq: 1,
            _subscriptions: subscriptions,
        }
    }

    fn ensure_inputs(
        &mut self,
        locale: Locale,
        bypass_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<InputState>, Entity<InputState>, Entity<InputState>) {
        let bypass = if let Some(existing) = &self.bypass_input {
            existing.clone()
        } else {
            let input = cx.new(|cx| InputState::new(window, cx));
            self._subscriptions
                .push(cx.subscribe(&input, |view, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        view.bypass_error = None;
                        cx.notify();
                    }
                }));
            self.bypass_input = Some(input.clone());
            input
        };
        if self.bypass_synced.as_deref() != Some(bypass_text) {
            let value = bypass_text.to_owned();
            bypass.update(cx, |input, cx| input.set_value(value, window, cx));
            self.bypass_synced = Some(bypass_text.to_owned());
        }

        let name = self
            .rule_name_input
            .get_or_insert_with(|| cx.new(|cx| InputState::new(window, cx)))
            .clone();
        let pattern = if let Some(existing) = &self.rule_pattern_input {
            existing.clone()
        } else {
            let input = cx.new(|cx| InputState::new(window, cx));
            self._subscriptions
                .push(cx.subscribe(&input, |_, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                }));
            self.rule_pattern_input = Some(input.clone());
            input
        };

        if self.input_locale != Some(locale) {
            bypass.update(cx, |input, cx| {
                input.set_placeholder(t(locale, Text::CustomBypassPlaceholder), window, cx)
            });
            name.update(cx, |input, cx| {
                input.set_placeholder(t(locale, Text::RuleNamePlaceholder), window, cx)
            });
            pattern.update(cx, |input, cx| {
                input.set_placeholder(t(locale, Text::RulePatternPlaceholder), window, cx)
            });
            self.input_locale = Some(locale);
        }

        (bypass, name, pattern)
    }

    fn save_bypass(&mut self, use_default: bool, cx: &mut Context<Self>) {
        let Some(input) = &self.bypass_input else {
            return;
        };
        let raw = input.read(cx).value().to_string();
        match ProxyBypassSettings::parse_custom(&raw) {
            Ok(custom) => {
                self.bypass_error = None;
                let settings = ProxyBypassSettings {
                    use_default,
                    custom,
                };
                self.bypass_synced = Some(settings.format_custom());
                self.stores
                    .send(AppCommand::UpdateProxyBypass(settings), cx);
            }
            Err(error) => {
                self.bypass_error = Some(error.to_string());
            }
        }
        cx.notify();
    }

    fn add_rule(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(name_input), Some(pattern_input)) =
            (&self.rule_name_input, &self.rule_pattern_input)
        else {
            return;
        };
        let pattern = pattern_input.read(cx).value().trim().to_owned();
        if pattern.is_empty() || (self.draft_mode.is_none() && self.draft_proxy.is_none()) {
            return;
        }
        let name = name_input.read(cx).value().trim().to_owned();
        let mut automation = self
            .stores
            .settings
            .read(cx)
            .snapshot
            .network_automation
            .clone();
        self.next_rule_seq = self.next_rule_seq.saturating_add(1);
        let id = format!("net-{}-{}", automation.rules.len() + 1, self.next_rule_seq);
        automation.enabled = true;
        automation.rules.push(NetworkAutomationRule {
            id,
            name,
            enabled: true,
            match_kind: self.draft_kind,
            pattern,
            mode: self.draft_mode,
            system_proxy: self.draft_proxy,
        });
        name_input.update(cx, |input, cx| input.set_value(String::new(), window, cx));
        pattern_input.update(cx, |input, cx| input.set_value(String::new(), window, cx));
        self.stores
            .send(AppCommand::UpdateNetworkAutomation(automation), cx);
        cx.notify();
    }

    fn update_automation(
        &self,
        mutate: impl FnOnce(&mut NetworkAutomationSettings),
        cx: &mut Context<Self>,
    ) {
        let mut automation = self
            .stores
            .settings
            .read(cx)
            .snapshot
            .network_automation
            .clone();
        mutate(&mut automation);
        self.stores
            .send(AppCommand::UpdateNetworkAutomation(automation), cx);
    }
}

fn match_kind_label(kind: NetworkMatchKind) -> Text {
    match kind {
        NetworkMatchKind::Ssid => Text::MatchSsid,
        NetworkMatchKind::Gateway => Text::MatchGateway,
        NetworkMatchKind::Service => Text::MatchService,
    }
}

fn mode_label(mode: OutboundMode) -> Text {
    match mode {
        OutboundMode::Direct => Text::Direct,
        OutboundMode::Rule => Text::RuleMode,
        OutboundMode::Global => Text::Global,
    }
}

impl Render for NetworkSettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let state = self.stores.settings.read(cx).snapshot.clone();
        let bypass_text = state.proxy_bypass.format_custom();
        let (bypass_input, name_input, pattern_input) =
            self.ensure_inputs(locale, &bypass_text, window, cx);
        let use_default = state.proxy_bypass.use_default;
        let effective_count = state.proxy_bypass.effective_domains().len();
        let has_custom = !state.proxy_bypass.custom.is_empty();
        let dirty_bypass = bypass_input.read(cx).value().trim() != bypass_text.trim();

        let bypass_card = card(cx)
            .gap_3()
            .child(
                row()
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
                                            .text_color(cx.theme().primary),
                                    ),
                            )
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t(locale, Text::SystemProxyBypass)),
                            ),
                    )
                    .child(
                        row()
                            .flex_none()
                            .gap_1p5()
                            .child(
                                muted(t(locale, Text::EffectiveBypassCount), cx)
                                    .whitespace_nowrap(),
                            )
                            .child(
                                data_text(effective_count.to_string(), cx)
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .text_size(text::CAPTION)
                                    .text_color(cx.theme().accent_foreground),
                            ),
                    ),
            )
            .child(muted(t(locale, Text::SystemProxyBypassHint), cx))
            .child(
                row()
                    .justify_between()
                    .min_h(px(32.))
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .pt_1()
                    .child(
                        div()
                            .text_size(crate::tokens::text::BODY)
                            .child(t(locale, Text::UseDefaultBypass)),
                    )
                    .child({
                        let stores = self.stores.clone();
                        let current = state.proxy_bypass.clone();
                        Switch::new("bypass-use-default")
                            .checked(use_default)
                            .accessibility_label(t(locale, Text::UseDefaultBypass))
                            .disabled(state.busy)
                            .on_click(move |next, _, cx| {
                                let mut updated = current.clone();
                                updated.use_default = *next;
                                stores.send(AppCommand::UpdateProxyBypass(updated), cx);
                            })
                    }),
            )
            .child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&bypass_input).id("proxy-bypass-input").small()),
                    )
                    .child(
                        Button::new("save-proxy-bypass")
                            .small()
                            .primary()
                            .label(t(locale, Text::Save))
                            .disabled(state.busy || !dirty_bypass)
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.save_bypass(use_default, cx);
                            })),
                    )
                    .when(has_custom, |buttons| {
                        let stores = self.stores.clone();
                        buttons.child(
                            Button::new("reset-proxy-bypass")
                                .small()
                                .ghost()
                                .label(t(locale, Text::ResetBypass))
                                .disabled(state.busy)
                                .on_click(move |_, _, cx| {
                                    stores.send(
                                        AppCommand::UpdateProxyBypass(ProxyBypassSettings {
                                            use_default,
                                            custom: Vec::new(),
                                        }),
                                        cx,
                                    );
                                }),
                        )
                    }),
            )
            .when_some(self.bypass_error.as_ref(), |panel, err| {
                panel.child(error_text(err.clone(), cx))
            });

        let automation = &state.network_automation;
        let auto_enabled = automation.enabled;
        let current_summary = state
            .network_env
            .summary()
            .unwrap_or_else(|| t(locale, Text::NetworkUnknown).into());
        let preferred_match = state.network_env.preferred_match();
        let can_add = !pattern_input.read(cx).value().trim().is_empty()
            && (self.draft_mode.is_some() || self.draft_proxy.is_some())
            && !state.busy;

        let mut kind_buttons = segment_group(cx);
        for (idx, kind) in NetworkMatchKind::ALL.into_iter().enumerate() {
            let selected = self.draft_kind == kind;
            kind_buttons = kind_buttons.child(
                Button::new(("auto-kind", idx))
                    .xsmall()
                    .label(t(locale, match_kind_label(kind)))
                    .selected(selected)
                    .custom(segment_control(cx, selected))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.draft_kind = kind;
                        cx.notify();
                    })),
            );
        }

        let mut mode_buttons = segment_group(cx);
        for (idx, (label, value)) in [
            (Text::ActionNoChange, None),
            (Text::Direct, Some(OutboundMode::Direct)),
            (Text::RuleMode, Some(OutboundMode::Rule)),
            (Text::Global, Some(OutboundMode::Global)),
        ]
        .into_iter()
        .enumerate()
        {
            let selected = self.draft_mode == value;
            mode_buttons = mode_buttons.child(
                Button::new(("auto-mode", idx))
                    .xsmall()
                    .label(t(locale, label))
                    .selected(selected)
                    .custom(segment_control(cx, selected))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.draft_mode = value;
                        cx.notify();
                    })),
            );
        }

        let mut proxy_buttons = segment_group(cx);
        for (idx, (label, value)) in [
            (Text::ActionNoChange, None),
            (Text::On, Some(true)),
            (Text::Off, Some(false)),
        ]
        .into_iter()
        .enumerate()
        {
            let selected = self.draft_proxy == value;
            proxy_buttons = proxy_buttons.child(
                Button::new(("auto-proxy", idx))
                    .xsmall()
                    .label(t(locale, label))
                    .selected(selected)
                    .custom(segment_control(cx, selected))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.draft_proxy = value;
                        cx.notify();
                    })),
            );
        }

        let mut automation_card = card(cx)
            .gap_2()
            .child(
                row()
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
                                        Icon::new(IconName::Wifi)
                                            .small()
                                            .text_color(cx.theme().primary),
                                    ),
                            )
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t(locale, Text::NetworkAutomation)),
                            ),
                    )
                    .child(
                        Switch::new("toggle-network-automation")
                            .checked(auto_enabled)
                            .accessibility_label(t(locale, Text::NetworkAutomation))
                            .disabled(state.busy)
                            .on_click(cx.listener(move |view, next: &bool, _, cx| {
                                let enabled = *next;
                                view.update_automation(|s| s.enabled = enabled, cx);
                            })),
                    ),
            )
            .child(muted(t(locale, Text::NetworkAutomationHint), cx))
            .child(
                row()
                    .flex_wrap()
                    .justify_between()
                    .gap_2()
                    .px_2p5()
                    .py_2()
                    .rounded(px(6.))
                    .bg(cx.theme().muted)
                    .child(
                        row()
                            .gap_2()
                            .child(muted(t(locale, Text::CurrentNetwork), cx))
                            .child(
                                data_text(current_summary, cx)
                                    .text_size(crate::tokens::text::BODY)
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .when_some(state.active_automation_rule.as_ref(), |r, active| {
                                r.child(
                                    div()
                                        .flex_none()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(4.))
                                        .bg(cx.theme().accent)
                                        .text_color(cx.theme().accent_foreground)
                                        .text_size(text::BADGE)
                                        .whitespace_nowrap()
                                        .child(format!(
                                            "{}: {active}",
                                            t(locale, Text::MatchedRuleActive)
                                        )),
                                )
                            }),
                    )
                    .when_some(preferred_match, |r, (kind, value)| {
                        let pattern_entity = pattern_input.clone();
                        r.child(
                            Button::new("use-current-network")
                                .xsmall()
                                .ghost()
                                .icon(IconName::LocateFixed)
                                .label(t(locale, Text::UseCurrentNetwork))
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.draft_kind = kind;
                                    pattern_entity.update(cx, |input, cx| {
                                        input.set_value(value.clone(), window, cx);
                                    });
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .when(state.network_env.ssid_redacted, |panel| {
                panel.child(
                    muted(t(locale, Text::SsidRedactedHint), cx)
                        .text_size(crate::tokens::text::CAPTION),
                )
            })
            .child(
                column()
                    .gap_2p5()
                    .pt_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        row()
                            .flex_wrap()
                            .gap_2()
                            .child(kind_buttons)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(160.))
                                    .child(Input::new(&pattern_input).id("auto-pattern").small()),
                            )
                            .child(
                                div()
                                    .w(px(150.))
                                    .child(Input::new(&name_input).id("auto-name").small()),
                            ),
                    )
                    .child(
                        row()
                            .flex_wrap()
                            .gap_2p5()
                            .child(
                                muted(t(locale, Text::OutboundMode), cx)
                                    .text_size(crate::tokens::text::CAPTION),
                            )
                            .child(mode_buttons)
                            .child(
                                muted(t(locale, Text::SystemProxy), cx)
                                    .text_size(crate::tokens::text::CAPTION),
                            )
                            .child(proxy_buttons)
                            .child(div().flex_1())
                            .child(
                                Button::new("add-automation-rule")
                                    .small()
                                    .primary()
                                    .icon(IconName::Plus)
                                    .label(t(locale, Text::AddRule))
                                    .disabled(!can_add)
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.add_rule(window, cx);
                                    })),
                            ),
                    ),
            );

        if automation.rules.is_empty() {
            automation_card = automation_card.child(muted(t(locale, Text::NoAutomationRules), cx));
        } else {
            let mut list = column()
                .gap_0()
                .rounded(px(8.))
                .border_1()
                .border_color(cx.theme().border)
                .overflow_hidden();
            for (index, rule) in automation.rules.iter().enumerate() {
                let id_toggle = rule.id.clone();
                let id_remove = rule.id.clone();
                let is_enabled = rule.enabled;
                let mut actions_summary = Vec::new();
                if let Some(mode) = rule.mode {
                    actions_summary.push(format!(
                        "{}: {}",
                        t(locale, Text::OutboundMode),
                        t(locale, mode_label(mode))
                    ));
                }
                if let Some(proxy) = rule.system_proxy {
                    actions_summary.push(format!(
                        "{}: {}",
                        t(locale, Text::SystemProxy),
                        t(locale, if proxy { Text::On } else { Text::Off })
                    ));
                }
                let bg = if index.is_multiple_of(2) {
                    cx.theme().colors.list
                } else {
                    cx.theme().list_even
                };
                list = list.child(
                    row()
                        .w_full()
                        .min_h(px(38.))
                        .px_3()
                        .py_1p5()
                        .gap_2()
                        .bg(bg)
                        .hover(|r| r.bg(cx.theme().list_hover))
                        .when(index > 0, |r| {
                            r.border_t_1().border_color(cx.theme().border.opacity(0.6))
                        })
                        .child(
                            div()
                                .w(px(64.))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .px_1p5()
                                .py_0p5()
                                .rounded(px(4.))
                                .bg(cx.theme().muted)
                                .text_size(text::BADGE)
                                .text_color(cx.theme().muted_foreground)
                                .whitespace_nowrap()
                                .child(t(locale, match_kind_label(rule.match_kind))),
                        )
                        .child(
                            data_text(rule.pattern.clone(), cx)
                                .text_size(crate::tokens::text::BODY)
                                .font_weight(FontWeight::MEDIUM)
                                .min_w_0()
                                .truncate(),
                        )
                        .when(!rule.name.is_empty(), |r| {
                            r.child(muted(rule.name.clone(), cx).truncate())
                        })
                        .child(div().flex_1())
                        .child(
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .text_size(text::CAPTION)
                                .text_color(cx.theme().accent_foreground)
                                .child(actions_summary.join(" · ")),
                        )
                        .child(
                            Switch::new(("auto-rule-toggle", index))
                                .small()
                                .checked(is_enabled)
                                .accessibility_label(rule.pattern.clone())
                                .disabled(state.busy)
                                .on_click(cx.listener(move |view, next: &bool, _, cx| {
                                    let id = id_toggle.clone();
                                    let enabled = *next;
                                    view.update_automation(
                                        |s| {
                                            if let Some(item) =
                                                s.rules.iter_mut().find(|r| r.id == id)
                                            {
                                                item.enabled = enabled;
                                            }
                                        },
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            Button::new(("auto-rule-remove", index))
                                .xsmall()
                                .ghost()
                                .icon(IconName::Trash)
                                .tooltip(t(locale, Text::Remove))
                                .accessibility_label(t(locale, Text::Remove))
                                .disabled(state.busy)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    let id = id_remove.clone();
                                    view.update_automation(|s| s.rules.retain(|r| r.id != id), cx);
                                })),
                        ),
                );
            }
            automation_card = automation_card.child(list);
        }

        column().gap_3().child(bypass_card).child(automation_card)
    }
}
