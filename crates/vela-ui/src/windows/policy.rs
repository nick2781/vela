use super::{
    Locale, Page, Text, card, column, confirm_reset_overrides, control, data_text, muted,
    palette::NavigatePage, row, rule_management::ProvidersView, t,
};
use crate::stores::AppStores;
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
    },
    prelude::FluentBuilder as _,
    *,
};
use std::collections::HashSet;
use vela_domain::{AppCommand, ProviderKind, ProxyGroup, ProxyNode};

pub(super) struct PolicyView {
    stores: AppStores,
    providers: Option<Entity<ProvidersView>>,
    show_providers: bool,
    search: Option<Entity<InputState>>,
    locale: Option<Locale>,
    collapsed: HashSet<String>,
    sort_by_delay: bool,
    compact: bool,
    _subscriptions: Vec<Subscription>,
}

impl PolicyView {
    pub(super) fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.proxies, |_, _, cx| cx.notify()),
            cx.observe(&stores.stability, |_, _, cx| cx.notify()),
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
        ];
        Self {
            stores,
            providers: None,
            show_providers: false,
            search: None,
            locale: None,
            collapsed: HashSet::new(),
            sort_by_delay: false,
            compact: false,
            _subscriptions: subscriptions,
        }
    }

    fn search(
        &mut self,
        locale: Locale,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let search = if let Some(existing) = &self.search {
            existing.clone()
        } else {
            let search = cx.new(|cx| InputState::new(window, cx));
            self._subscriptions
                .push(cx.subscribe(&search, |view, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        view.collapsed.clear();
                        cx.notify();
                    }
                }));
            self.search = Some(search.clone());
            search
        };
        if self.locale != Some(locale) {
            search.update(cx, |input, cx| {
                input.set_placeholder(t(locale, Text::SearchPolicy), window, cx)
            });
            self.locale = Some(locale);
        }
        search.clone()
    }

    fn group(
        &self,
        group: &ProxyGroup,
        names: Vec<&ProxyNode>,
        all: &[ProxyGroup],
        locale: Locale,
        cx: &mut Context<Self>,
    ) -> Div {
        let collapsed = self.collapsed.contains(&group.name);
        let key = group.name.clone();
        let chain = selected_chain(group, all);
        let header = row()
            .min_w_0()
            .gap_2()
            .child(
                Button::new(SharedString::from(format!("policy-group-{}", group.name)))
                    .ghost()
                    .text_size(crate::tokens::text::SECTION)
                    .font_weight(FontWeight::SEMIBOLD)
                    .icon(if collapsed {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    })
                    .label(group.name.clone())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if !view.collapsed.remove(&key) {
                            view.collapsed.insert(key.clone());
                        }
                        cx.notify();
                    })),
            )
            .child(
                muted(group.kind.clone(), cx)
                    .text_size(crate::tokens::text::COMPACT)
                    .flex_none()
                    .whitespace_nowrap(),
            )
            .child(div().flex_1().min_w(px(8.)))
            .child(
                div()
                    .min_w_0()
                    .max_w(px(300.))
                    .truncate()
                    .text_size(crate::tokens::text::BODY)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(cx.theme().accent_foreground)
                    .child(chain),
            );
        card(cx)
            .p_3()
            .gap_2p5()
            .child(header)
            .when(!collapsed, |card| {
                card.child(
                    div()
                        .w_full()
                        .grid()
                        .grid_cols(if self.compact { 4 } else { 3 })
                        .gap_2()
                        .children(names.into_iter().map(|node| {
                            node_card(&self.stores, group, node, self.compact, locale, cx)
                        })),
                )
            })
    }
}

impl Render for PolicyView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let mut tabs = row().gap_1().flex_none();
        for (index, label) in [Text::ProxyGroups, Text::ProxyProviders]
            .into_iter()
            .enumerate()
        {
            let selected = self.show_providers == (index == 1);
            tabs = tabs.child(
                Button::new(("policy-tab", index))
                    .small()
                    .text_size(crate::tokens::text::BODY)
                    .label(t(locale, label))
                    .selected(selected)
                    .custom(control(cx, selected, cx.theme().accent_foreground))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.show_providers = index == 1;
                        if view.show_providers && view.providers.is_none() {
                            view.providers = Some(cx.new(|cx| {
                                ProvidersView::new(ProviderKind::Proxies, view.stores.clone(), cx)
                            }));
                        }
                        cx.notify();
                    })),
            );
        }
        let pane = column().size_full().gap_2().min_h_0().child(tabs);
        if self.show_providers {
            return pane.children(self.providers.clone());
        }
        let search = self.search(locale, window, cx);
        let snapshot = self.stores.proxies.read(cx).0.clone();
        let ready = self.stores.settings.read(cx).snapshot.connected
            && !self.stores.settings.read(cx).snapshot.busy;
        let all_collapsed = !snapshot.groups.is_empty()
            && snapshot
                .groups
                .iter()
                .all(|group| self.collapsed.contains(&group.name));
        let query = search.read(cx).value().trim().to_lowercase();
        let toggle_label = t(
            locale,
            if all_collapsed {
                Text::ExpandGroups
            } else {
                Text::CollapseGroups
            },
        );
        let toggle = Button::new("policy-collapse-all")
            .small()
            .ghost()
            .icon(if all_collapsed {
                IconName::ChevronsUpDown
            } else {
                IconName::ChevronsDownUp
            })
            .tooltip(toggle_label)
            .accessibility_label(toggle_label)
            .on_click(cx.listener(move |view, _, _, cx| {
                view.collapsed.clear();
                if !all_collapsed {
                    view.collapsed.extend(
                        view.stores
                            .proxies
                            .read(cx)
                            .0
                            .groups
                            .iter()
                            .map(|group| group.name.clone()),
                    );
                }
                cx.notify();
            }));
        let active_profile = {
            let profiles = &self.stores.profiles.read(cx).0;
            profiles.selected.as_ref().and_then(|id| {
                profiles
                    .profiles
                    .iter()
                    .find(|profile| &profile.id == id)
                    .map(|profile| (profile.id.clone(), profile.name.clone()))
            })
        };
        let reset_stores = self.stores.clone();
        let toolbar = row()
            .flex_wrap()
            .gap_1()
            .flex_none()
            .child(
                div().flex_1().min_w(px(180.)).child(
                    Input::new(&search)
                        .id("policy-search")
                        .small()
                        .cleanable(true)
                        .prefix(Icon::new(IconName::Search).xsmall()),
                ),
            )
            .child(toggle)
            .child(
                Button::new("policy-sort-latency")
                    .small()
                    .icon(IconName::ArrowUpDown)
                    .tooltip(t(locale, Text::SortByDelay))
                    .accessibility_label(t(locale, Text::SortByDelay))
                    .selected(self.sort_by_delay)
                    .custom(control(
                        cx,
                        self.sort_by_delay,
                        cx.theme().accent_foreground,
                    ))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.sort_by_delay = !view.sort_by_delay;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("policy-density")
                    .small()
                    .icon(IconName::LayoutGrid)
                    .tooltip(t(locale, Text::CompactPolicies))
                    .accessibility_label(t(locale, Text::CompactPolicies))
                    .selected(self.compact)
                    .custom(control(cx, self.compact, cx.theme().accent_foreground))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.compact = !view.compact;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("policy-edit-profiles")
                    .small()
                    .ghost()
                    .icon(IconName::FileSliders)
                    .tooltip(t(locale, Text::EditPolicies))
                    .accessibility_label(t(locale, Text::EditPolicies))
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(NavigatePage(Page::Profiles)), cx);
                    }),
            )
            .when_some(active_profile, |bar, (id, name)| {
                bar.child(
                    Button::new("policy-reset-overrides")
                        .small()
                        .ghost()
                        .icon(IconName::RotateCw)
                        .tooltip(t(locale, Text::ResetOverrides))
                        .accessibility_label(t(locale, Text::ResetOverrides))
                        .disabled(!ready)
                        .on_click(move |_, window, cx| {
                            confirm_reset_overrides(
                                id.clone(),
                                name.clone(),
                                reset_stores.clone(),
                                None,
                                window,
                                cx,
                            );
                        }),
                )
            })
            .child(
                Button::new("test-all")
                    .small()
                    .icon(IconName::Zap)
                    .tooltip(t(locale, Text::TestAll))
                    .accessibility_label(t(locale, Text::TestAll))
                    .disabled(!ready)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.stores.send(AppCommand::TestAllDelays, cx)
                    })),
            );
        let mut groups = column()
            .id("policy-groups")
            .gap_2()
            .min_h_0()
            .flex_1()
            .overflow_y_scroll();
        let mut listed = false;
        for group in &snapshot.groups {
            let group_matches = query.is_empty() || group.name.to_lowercase().contains(&query);
            let mut nodes: Vec<_> = group
                .nodes
                .iter()
                .filter(|node| {
                    group_matches
                        || node.name.to_lowercase().contains(&query)
                        || node.protocol.to_lowercase().contains(&query)
                })
                .collect();
            if !group_matches && nodes.is_empty() {
                continue;
            }
            if self.sort_by_delay {
                nodes.sort_by_key(|node| node.delay_ms.unwrap_or(u32::MAX));
            }
            listed = true;
            groups = groups.child(self.group(group, nodes, &snapshot.groups, locale, cx));
        }
        pane.child(toolbar).child(if listed {
            groups
        } else {
            groups.child(muted(t(locale, Text::NoPolicies), cx))
        })
    }
}

fn selected_chain(group: &ProxyGroup, groups: &[ProxyGroup]) -> String {
    let mut chain = vec![group.name.as_str()];
    let mut current = group;
    while !current.selected.is_empty() && !chain.contains(&current.selected.as_str()) {
        chain.push(&current.selected);
        let Some(next) = groups.iter().find(|group| group.name == current.selected) else {
            break;
        };
        current = next;
    }
    if chain.len() == 1 {
        String::new()
    } else {
        chain.join(" → ")
    }
}

fn node_card(
    stores: &AppStores,
    group: &ProxyGroup,
    node: &ProxyNode,
    compact: bool,
    locale: Locale,
    cx: &App,
) -> Div {
    let selected = group.selected == node.name;
    let state = &stores.settings.read(cx).snapshot;
    let ready = state.connected && !state.busy;
    let choose = AppCommand::SelectProxy {
        group: group.name.clone(),
        node: node.name.clone(),
    };
    let test = AppCommand::TestDelay {
        name: node.name.clone(),
    };
    let select_stores = stores.clone();
    let test_stores = stores.clone();
    let key = format!("{}::{}", group.name, node.name);
    let delay_style = match node.delay_ms {
        Some(0..150) => cx.theme().success,
        Some(150..=400) => cx.theme().warning,
        Some(_) => cx.theme().danger,
        None => cx.theme().muted_foreground,
    };
    let stability = stores.stability.read(cx).0.clone();
    let subtitle = match stability.for_node(&node.name) {
        Some(stats) if stats.checks > 0 => {
            let jitter = stats
                .jitter_ms
                .map_or_else(String::new, |j| format!(" · ±{j}ms"));
            format!("{} · {}%{jitter}", node.protocol, stats.success_pct)
        }
        _ => node.protocol.clone(),
    };
    let delay = node
        .delay_ms
        .map_or("—".into(), |delay| format!("{delay} ms"));
    row()
        .gap_1p5()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .p_1p5()
        .rounded(px(7.))
        .border_1()
        .border_color(if selected {
            cx.theme().primary
        } else {
            cx.theme().border
        })
        .bg(if selected {
            cx.theme().accent
        } else {
            cx.theme().background
        })
        .child(
            column()
                .gap_0()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .child(
                    Button::new(SharedString::from(format!("policy-node-{key}")))
                        .ghost()
                        .text_size(crate::tokens::text::BODY)
                        .font_weight(FontWeight::MEDIUM)
                        .w_full()
                        .overflow_hidden()
                        .disabled(!ready && !selected)
                        .label(node.name.clone())
                        .tooltip(node.name.clone())
                        .child(div().flex_1())
                        .on_click(move |_, _, cx| select_stores.send(choose.clone(), cx)),
                )
                .when(!compact, |body| {
                    body.child(
                        muted(subtitle, cx)
                            .text_size(crate::tokens::text::COMPACT)
                            .px_2()
                            .truncate(),
                    )
                }),
        )
        .child(
            data_text(delay, cx)
                .flex_none()
                .min_w(px(68.))
                .px_2()
                .py_0p5()
                .rounded(px(5.))
                .bg(delay_style.opacity(0.13))
                .text_right()
                .whitespace_nowrap()
                .text_size(crate::tokens::text::COMPACT)
                .font_weight(FontWeight::MEDIUM)
                .text_color(delay_style),
        )
        .child(
            Button::new(SharedString::from(format!("policy-delay-{key}")))
                .small()
                .ghost()
                .icon(IconName::Zap)
                .tooltip(t(locale, Text::TestDelay))
                .accessibility_label(t(locale, Text::TestDelay))
                .disabled(!ready)
                .on_click(move |_, _, cx| test_stores.send(test.clone(), cx)),
        )
}
