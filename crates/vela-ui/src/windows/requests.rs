mod browser;

use super::{
    Locale, Text, bytes, column, control, data_text, muted, row, segment_group, segment_tab,
    sidebar_control, t,
};
use crate::stores::AppStores;
use browser::{DetailedColumns, Facet, Scope, column_label, elapsed};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenu, PopupMenuItem},
        resizable::{h_resizable, resizable_panel, v_resizable},
    },
    prelude::FluentBuilder as _,
    *,
};
use std::{ops::Range, sync::Arc};
use vela_domain::{
    AppCommand, Connection, ConnectionQuery, ConnectionRow, ConnectionSnapshot, DashboardColumn,
    DashboardColumns,
};

pub(super) struct RequestsView {
    stores: AppStores,
    selected: Option<String>,
    dashboard: bool,
    columns: DashboardColumns,
    scope: Scope,
    facet: Facet,
    group: Option<String>,
    show_facets: bool,
    show_inspector: bool,
    paused: Option<Arc<ConnectionSnapshot>>,
    query: ConnectionQuery,
    input: Option<(Entity<InputState>, Subscription)>,
    input_locale: Option<Locale>,
    _subscriptions: Vec<Subscription>,
}

impl RequestsView {
    pub(super) fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.connections, |view, _, cx| {
                if view.paused.is_none() {
                    cx.notify();
                }
            }),
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
        ];
        Self {
            stores,
            selected: None,
            dashboard: false,
            columns: DashboardColumns::default(),
            scope: Scope::Active,
            facet: Facet::default(),
            group: None,
            show_facets: false,
            show_inspector: false,
            paused: None,
            query: ConnectionQuery::default(),
            input: None,
            input_locale: None,
            _subscriptions: subscriptions,
        }
    }

    pub(super) fn dashboard(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let columns = super::dashboard::current_dashboard_columns(cx).unwrap_or_else(|| {
            stores
                .settings
                .read(cx)
                .snapshot
                .dashboard
                .as_ref()
                .map(|placement| placement.columns.clone().normalized())
                .unwrap_or_default()
        });
        Self {
            dashboard: true,
            columns,
            scope: Scope::Recent,
            show_facets: true,
            ..Self::new(stores, cx)
        }
    }

    pub(super) fn toggle_column(&mut self, column: DashboardColumn, cx: &mut Context<Self>) {
        self.columns.toggle(column);
        super::dashboard::remember_dashboard_columns(self.columns.clone(), cx);
        cx.notify();
    }

    pub(super) fn move_column(
        &mut self,
        from: DashboardColumn,
        to: DashboardColumn,
        cx: &mut Context<Self>,
    ) {
        if from == to {
            return;
        }
        self.columns.move_column(from, to);
        super::dashboard::remember_dashboard_columns(self.columns.clone(), cx);
        cx.notify();
    }

    pub(super) fn reset_columns(&mut self, cx: &mut Context<Self>) {
        self.columns = DashboardColumns::default();
        super::dashboard::remember_dashboard_columns(self.columns.clone(), cx);
        cx.notify();
    }

    pub(super) fn columns_menu(
        view: Entity<Self>,
        locale: Locale,
        mut menu: PopupMenu,
        cx: &App,
    ) -> PopupMenu {
        let columns = view.read(cx).columns.clone().normalized();
        let owner = view.downgrade();
        for &col in &columns.order {
            let checked = columns.is_visible(col);
            let toggle_owner = owner.clone();
            menu = menu.item(
                PopupMenuItem::new(column_label(col, locale))
                    .checked(checked)
                    .disabled(col.pinned())
                    .on_click(move |_, _, cx| {
                        let _ = toggle_owner.update(cx, |view, cx| view.toggle_column(col, cx));
                    }),
            );
        }
        let reset_owner = owner;
        let is_default = columns == DashboardColumns::default();
        menu.item(PopupMenuItem::separator()).item(
            PopupMenuItem::new(t(locale, Text::ResetColumns))
                .icon(IconName::RotateCw)
                .disabled(is_default)
                .on_click(move |_, _, cx| {
                    let _ = reset_owner.update(cx, |view, cx| view.reset_columns(cx));
                }),
        )
    }

    pub(super) fn set_recent(&mut self, recent: bool, cx: &mut Context<Self>) {
        let target = if recent { Scope::Recent } else { Scope::Active };
        if self.scope != target {
            self.scope = target;
            cx.notify();
        }
    }

    pub(super) fn is_paused(&self) -> bool {
        self.paused.is_some()
    }

    pub(super) fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        if self.paused.is_some() {
            self.paused = None;
        } else {
            self.paused = Some(self.stores.connections.read(cx).0.clone());
        }
        cx.notify();
    }

    pub(super) fn clear_requests(&mut self, cx: &mut Context<Self>) {
        self.paused = None;
        let command = match self.scope {
            Scope::Active => AppCommand::DisconnectAll,
            Scope::Recent | Scope::Closed => AppCommand::ClearHistory,
        };
        self.stores.send(command, cx);
        cx.notify();
    }

    pub(super) fn inspector_open(&self) -> bool {
        self.show_inspector
    }

    pub(super) fn toggle_inspector(&mut self, cx: &mut Context<Self>) {
        self.show_inspector = !self.show_inspector;
        cx.notify();
    }

    pub(super) fn dashboard_filter_input(
        &mut self,
        locale: Locale,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Input {
        self.filter_input(locale, window, cx)
    }

    pub(super) fn dashboard_sidebar(&self, locale: Locale, cx: &mut Context<Self>) -> AnyElement {
        let snapshot = self
            .paused
            .as_ref()
            .unwrap_or(&self.stores.connections.read(cx).0)
            .clone();
        let total = snapshot
            .recent
            .iter()
            .filter(|&&row| self.scope.contains(row))
            .count();
        browser::facets(self, snapshot, total, locale, cx)
    }

    pub(super) fn select_process(&mut self, process: String, cx: &mut Context<Self>) {
        self.facet = Facet::Process;
        self.group = Some(process);
        self.scope = Scope::Active;
        self.show_facets = true;
        self.paused = None;
        self.query = ConnectionQuery::default();
        self.input = None;
        self.input_locale = None;
        cx.notify();
    }

    fn filter_input(
        &mut self,
        locale: Locale,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Input {
        let (input, _) = self.input.get_or_insert_with(|| {
            let input = cx.new(|cx| InputState::new(window, cx));
            let subscription = cx.subscribe(&input, |view, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.query = ConnectionQuery::parse(&input.read(cx).value());
                    cx.notify();
                }
            });
            (input, subscription)
        });
        if self.input_locale != Some(locale) {
            let placeholder = t(
                locale,
                if self.dashboard {
                    Text::FilterPlaceholder
                } else {
                    Text::FilterRequests
                },
            );
            input.update(cx, |input, cx| {
                input.set_placeholder(placeholder, window, cx)
            });
            self.input_locale = Some(locale);
        }
        let field = Input::new(input)
            .id("request-filter")
            .small()
            .cleanable(true)
            .prefix(
                Icon::new(IconName::Search)
                    .xsmall()
                    .text_color(cx.theme().muted_foreground),
            );
        if self.dashboard {
            field.appearance(false)
        } else {
            field
        }
    }

    fn toolbar(
        &self,
        input: Input,
        count: usize,
        total: usize,
        locale: Locale,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut tabs = segment_group(cx);
        for (scope, id, label) in [
            (Scope::Recent, "recent", Text::RecentRequests),
            (Scope::Active, "active", Text::Active),
            (Scope::Closed, "history", Text::ClosedRequest),
        ] {
            if scope == Scope::Recent && !self.dashboard {
                continue;
            }
            let selected = self.scope == scope;
            tabs = tabs.child(segment_tab(id, t(locale, label), selected, cx).on_click(
                cx.listener(move |view, _, _, cx| {
                    view.scope = scope;
                    cx.notify();
                }),
            ));
        }
        let paused = self.paused.is_some();
        let mut tools = row().flex_wrap().gap_1p5().px_2().py_1p5().flex_none();
        if self.dashboard {
            let label = t(locale, Text::ToggleRequestFilters);
            tools = tools.child(
                Button::new("request-sidebar-toggle")
                    .small()
                    .ghost()
                    .selected(self.show_facets)
                    .icon(IconName::PanelLeft)
                    .tooltip(label)
                    .accessibility_label(label)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.show_facets = !view.show_facets;
                        cx.notify();
                    })),
            );
        }
        if !self.dashboard {
            tools = tools.child(tabs);
        }
        tools = tools
            .child(div().flex_1().min_w(px(82.)).child(input))
            .child(
                data_text(
                    if count == total {
                        count.to_string()
                    } else {
                        format!("{count}/{total}")
                    },
                    cx,
                )
                .text_size(crate::tokens::text::COMPACT)
                .text_color(cx.theme().muted_foreground),
            )
            .child(
                Button::new("pause-requests")
                    .small()
                    .selected(paused)
                    .custom(control(cx, paused, cx.theme().accent_foreground))
                    .icon(if paused {
                        IconName::Play
                    } else {
                        IconName::Pause
                    })
                    .accessibility_label(t(locale, if paused { Text::Resume } else { Text::Pause }))
                    .tooltip(t(locale, if paused { Text::Resume } else { Text::Pause }))
                    .on_click(cx.listener(|view, _, _, cx| {
                        if view.paused.take().is_none() {
                            view.paused = Some(view.stores.connections.read(cx).0.clone());
                        }
                        cx.notify();
                    })),
            );
        if self.scope != Scope::Recent {
            let history = self.scope == Scope::Closed;
            let action_label = t(
                locale,
                if history {
                    Text::ClearHistory
                } else {
                    Text::DisconnectAll
                },
            );
            tools = tools.child(
                Button::new(if history {
                    "clear-history"
                } else {
                    "disconnect-all"
                })
                .small()
                .ghost()
                .icon(if history {
                    IconName::Trash
                } else {
                    IconName::Unplug
                })
                .tooltip(action_label)
                .accessibility_label(action_label)
                .disabled(paused || total == 0)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.stores.send(
                        if history {
                            AppCommand::ClearHistory
                        } else {
                            AppCommand::DisconnectAll
                        },
                        cx,
                    )
                })),
            );
        }
        if self.dashboard {
            let label = t(locale, Text::ToggleInspector);
            tools = tools.child(
                Button::new("request-inspector-toggle")
                    .small()
                    .ghost()
                    .selected(self.show_inspector)
                    .icon(IconName::PanelRight)
                    .tooltip(label)
                    .accessibility_label(label)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.show_inspector = !view.show_inspector;
                        cx.notify();
                    })),
            );
        }
        tools
    }
}

impl Render for RequestsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let snapshot = self
            .paused
            .as_ref()
            .unwrap_or(&self.stores.connections.read(cx).0)
            .clone();
        let mut total = 0;
        let rows: Arc<[ConnectionRow]> = snapshot
            .recent
            .iter()
            .copied()
            .filter(|&row| {
                if !self.scope.contains(row) {
                    return false;
                }
                total += 1;
                row.get(&snapshot).is_some_and(|connection| {
                    self.group
                        .as_deref()
                        .is_none_or(|key| self.facet.key(connection).as_ref() == key)
                        && self.query.matches(&connection.search_index)
                })
            })
            .collect();
        let count = rows.len();
        let selection = rows
            .iter()
            .copied()
            .find(|row| {
                row.get(&snapshot)
                    .is_some_and(|connection| self.selected.as_ref() == Some(&connection.id))
            })
            .or_else(|| self.show_inspector.then(|| rows.first().copied()).flatten());
        let selected = selection.and_then(|row| Some((row.get(&snapshot)?, row.is_closed())));
        let selected_id = selected.map(|(connection, _)| connection.id.clone());
        let close_owner = cx.entity().downgrade();
        let inspector = self.show_inspector.then(|| {
            inspector(
                selected,
                snapshot.observed_at_ms,
                self.dashboard,
                &self.stores,
                close_owner,
                locale,
                cx,
            )
        });
        let input = (!self.dashboard).then(|| self.filter_input(locale, window, cx));
        let header = input.map(|input| self.toolbar(input, count, total, locale, cx));
        let rail = (!self.dashboard && self.show_facets)
            .then(|| browser::facets(self, snapshot.clone(), total, locale, cx));
        let owner = cx.entity().downgrade();
        let stores_for_rows = self.stores.clone();
        let dashboard = self.dashboard;
        let detailed_columns = DetailedColumns::new(&self.columns);
        let list = container_query(move |size, _, cx| {
            let columns = Columns::new(size.width);
            let detailed = detailed_columns.clone();
            let stores_list = stores_for_rows.clone();
            let header_el = if dashboard {
                detailed.header(owner.clone(), locale, cx)
            } else {
                columns.header(locale, cx).into_any_element()
            };
            let body_el = if count == 0 {
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(muted(
                        t(
                            locale,
                            if total == 0 {
                                Text::NoRequests
                            } else {
                                Text::NoRequestMatches
                            },
                        ),
                        cx,
                    ))
                    .into_any_element()
            } else {
                let detailed_rows = detailed.clone();
                uniform_list("requests", count, move |range: Range<usize>, _, cx| {
                    range
                        .filter_map(|index| {
                            let item = *rows.get(index)?;
                            Some((index, item.get(&snapshot)?, item.is_closed()))
                        })
                        .map(|(index, connection, closed)| {
                            let id = connection.id.clone();
                            let view = owner.clone();
                            let selected = selected_id.as_ref() == Some(&id);
                            let hover = cx.theme().list_hover;
                            let item = if dashboard {
                                detailed_rows.request(
                                    connection,
                                    closed,
                                    index,
                                    selected,
                                    snapshot.observed_at_ms,
                                    cx,
                                )
                            } else {
                                columns.connection(connection, index, selected, closed, cx)
                            };
                            let row_el = item
                                .cursor_pointer()
                                .when(!dashboard, |item| {
                                    item.hover(
                                        move |row| {
                                            if selected { row } else { row.bg(hover) }
                                        },
                                    )
                                })
                                .on_click(move |_, _, cx| {
                                    let _ = view.update(cx, |view, cx| {
                                        view.selected = Some(id.clone());
                                        view.show_inspector = true;
                                        cx.notify();
                                    });
                                })
                                .test_support();
                            browser::with_connection_context_menu(
                                row_el,
                                connection.host.clone(),
                                connection.address(),
                                stores_list.clone(),
                                locale,
                            )
                        })
                        .collect::<Vec<_>>()
                })
                .flex_1()
                .min_h_0()
                .w_full()
                .into_any_element()
            };
            if dashboard {
                let table_width = detailed.min_width().max(size.width);
                div()
                    .id("dashboard-requests-xscroll")
                    .size_full()
                    .overflow_x_scroll()
                    .child(
                        column()
                            .gap_0()
                            .w(table_width)
                            .h_full()
                            .child(header_el)
                            .child(body_el),
                    )
                    .into_any_element()
            } else {
                column()
                    .gap_0()
                    .size_full()
                    .child(header_el)
                    .child(body_el)
                    .into_any_element()
            }
        });
        let body = match inspector {
            Some(inspector) if dashboard && window.viewport_size().width < px(880.) => {
                v_resizable("requests-inspector-bottom")
                    .child(
                        resizable_panel()
                            .size_range(px(140.)..Pixels::MAX)
                            .child(list),
                    )
                    .child(
                        resizable_panel()
                            .size(px(210.))
                            .fixed()
                            .size_range(px(116.)..px(340.))
                            .child(inspector),
                    )
                    .into_any_element()
            }
            Some(inspector) => h_resizable("requests-inspector-divider")
                .child(
                    resizable_panel()
                        .size_range(px(280.)..Pixels::MAX)
                        .child(list),
                )
                .child(
                    resizable_panel()
                        .size(px(254.))
                        .fixed()
                        .size_range(px(205.)..px(440.))
                        .child(inspector),
                )
                .into_any_element(),
            None => list.into_any_element(),
        };
        let content = match rail {
            Some(rail) => {
                let max_rail = (window.viewport_size().width * 0.34).clamp(px(180.), px(420.));
                h_resizable("requests-facets-divider")
                    .child(
                        resizable_panel()
                            .size(px(180.))
                            .fixed()
                            .size_range(px(136.)..max_rail)
                            .child(rail),
                    )
                    .child(
                        resizable_panel()
                            .size_range(px(320.)..Pixels::MAX)
                            .child(body),
                    )
                    .into_any_element()
            }
            None => body,
        };
        column()
            .gap_0()
            .w_full()
            .flex_1()
            .min_h_0()
            .bg(if dashboard {
                cx.theme().colors.list
            } else {
                cx.theme().group_box
            })
            .when(!dashboard, |panel| {
                panel
                    .rounded(px(9.))
                    .border_1()
                    .border_color(cx.theme().border)
            })
            .overflow_hidden()
            .children(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .when(!dashboard, |container| {
                        container.border_t_1().border_color(cx.theme().border)
                    })
                    .child(content),
            )
    }
}

#[derive(Clone, Copy)]
struct Columns {
    policy: bool,
    upload: bool,
}

impl Columns {
    fn new(width: Pixels) -> Self {
        Self {
            policy: width >= px(490.),
            upload: width >= px(585.),
        }
    }

    fn layout(self, host: Div, process: Div, policy: Div, upload: Div, download: Div) -> Div {
        row()
            .gap_2()
            .w_full()
            .pl_3()
            .pr_3()
            .child(host.flex_1().min_w_0())
            .child(process.w(px(88.)).flex_none())
            .when(self.policy, |row| row.child(policy.w(px(92.)).flex_none()))
            .when(self.upload, |row| {
                row.child(upload.w(px(96.)).flex_none().text_right())
            })
            .child(download.w(px(96.)).flex_none().text_right())
    }

    fn header(self, locale: Locale, cx: &App) -> Div {
        let label = |key| div().whitespace_nowrap().truncate().child(t(locale, key));
        self.layout(
            label(Text::Host),
            label(Text::Process),
            label(Text::Policy),
            label(Text::Upload),
            label(Text::Download),
        )
        .h(px(36.))
        .flex_none()
        .border_b_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().list_head)
        .text_size(crate::tokens::text::COMPACT)
        .text_color(cx.theme().muted_foreground)
        .font_weight(FontWeight::MEDIUM)
    }

    fn connection(
        self,
        connection: &Connection,
        index: usize,
        selected: bool,
        history: bool,
        cx: &App,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        let background = if selected {
            theme.accent
        } else if index.is_multiple_of(2) {
            theme.colors.list
        } else {
            theme.list_even
        };
        self.layout(
            row()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .w(px(16.))
                        .h(px(16.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(super::appearance::status_dot(!history, cx)),
                )
                .child(
                    data_text(connection.address(), cx)
                        .min_w_0()
                        .whitespace_nowrap()
                        .truncate(),
                ),
            div()
                .whitespace_nowrap()
                .truncate()
                .child(connection.process.clone()),
            div()
                .whitespace_nowrap()
                .truncate()
                .text_color(theme.accent_foreground)
                .child(connection.chains.first().cloned().unwrap_or_default()),
            data_text(bytes(connection.upload), cx)
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis(),
            data_text(bytes(connection.download), cx)
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis(),
        )
        .id(SharedString::from(connection.id.clone()))
        .relative()
        .h(px(38.))
        .flex_none()
        .text_size(crate::tokens::text::BODY)
        .bg(background)
        .when(selected, |row| {
            row.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(2.))
                    .bg(theme.primary),
            )
        })
    }
}

fn detail(label: Text, value: String, locale: Locale, cx: &App) -> Div {
    let value = if value.is_empty() {
        "—".into()
    } else {
        value
    };
    let text = if matches!(
        label,
        Text::Download
            | Text::Upload
            | Text::Started
            | Text::Elapsed
            | Text::SourceAddress
            | Text::ResolvedAddress
            | Text::RemoteAddress
            | Text::Payload
            | Text::Inbound
    ) {
        data_text(value, cx)
    } else {
        div().child(value)
    };
    column()
        .gap_0p5()
        .min_w_0()
        .overflow_hidden()
        .child(
            div()
                .text_size(crate::tokens::text::COMPACT)
                .text_color(cx.theme().muted_foreground)
                .child(t(locale, label)),
        )
        .child(
            text.text_size(crate::tokens::text::BODY)
                .min_w_0()
                .overflow_hidden(),
        )
}

fn inspector(
    selected: Option<(&Connection, bool)>,
    observed_ms: i64,
    dashboard: bool,
    stores: &AppStores,
    owner: WeakEntity<RequestsView>,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let mut heading = row()
        .gap_2()
        .h(px(36.))
        .flex_none()
        .px_3()
        .bg(cx.theme().list_head)
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .text_size(crate::tokens::text::BODY)
                .font_weight(FontWeight::SEMIBOLD)
                .child(t(locale, Text::Inspector)),
        )
        .child(div().flex_1());
    let mut body = column()
        .id("request-inspector-body")
        .p_3()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll();
    if let Some((connection, history)) = selected {
        let address = connection.address();
        let copy_address = address.clone();
        let id = connection.id.clone();
        let stores = stores.clone();
        let (badge_bg, badge_fg) = if history {
            (cx.theme().muted, cx.theme().muted_foreground)
        } else {
            (
                cx.theme().tokens.button_success.color,
                cx.theme().button_success_foreground,
            )
        };
        heading = heading.child(
            Button::new("copy-address")
                .xsmall()
                .ghost()
                .icon(IconName::Copy)
                .accessibility_label(t(locale, Text::CopyAddress))
                .tooltip(t(locale, Text::CopyAddress))
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(copy_address.clone()))
                }),
        );
        if dashboard && let Some(direct) = connection.rule_draft("DIRECT") {
            let policy = connection
                .chains
                .first()
                .filter(|policy| !policy.eq_ignore_ascii_case("DIRECT"))
                .and_then(|policy| connection.rule_draft(policy));
            let reject = connection.rule_draft("REJECT");
            let stores_direct = stores.clone();
            let stores_policy = stores.clone();
            let stores_reject = stores.clone();
            let direct_apply = direct.clone();
            let policy_apply = policy.clone();
            heading = heading.child(
                Button::new("request-rule-draft")
                    .xsmall()
                    .ghost()
                    .icon(IconName::FilePlus)
                    .tooltip(t(locale, Text::RuleDraft))
                    .accessibility_label(t(locale, Text::RuleDraft))
                    .dropdown_menu(move |menu, _, _| {
                        let direct_apply = direct_apply.clone();
                        let stores_d = stores_direct.clone();
                        let mut menu = menu.item(
                            PopupMenuItem::new(t(locale, Text::ApplyDirectRule)).on_click(
                                move |_, _, cx| {
                                    stores_d.add_quick_rule(direct_apply.clone(), cx);
                                },
                            ),
                        );
                        if let Some(policy_rule) = &policy_apply {
                            let rule = policy_rule.clone();
                            let stores_p = stores_policy.clone();
                            menu = menu.item(
                                PopupMenuItem::new(t(locale, Text::ApplyPolicyRule)).on_click(
                                    move |_, _, cx| {
                                        stores_p.add_quick_rule(rule.clone(), cx);
                                    },
                                ),
                            );
                        }
                        if let Some(reject_rule) = &reject {
                            let rule = reject_rule.clone();
                            let stores_r = stores_reject.clone();
                            menu = menu.item(
                                PopupMenuItem::new(t(locale, Text::ApplyRejectRule)).on_click(
                                    move |_, _, cx| {
                                        stores_r.add_quick_rule(rule.clone(), cx);
                                    },
                                ),
                            );
                        }
                        menu = menu
                            .separator()
                            .item(draft_item(t(locale, Text::CopyDirectRule), direct.clone()));
                        if let Some(policy) = &policy {
                            menu = menu
                                .item(draft_item(t(locale, Text::CopyPolicyRule), policy.clone()));
                        }
                        menu
                    }),
            );
        }
        if !history {
            heading = heading.child(
                Button::new("disconnect")
                    .xsmall()
                    .ghost()
                    .icon(IconName::Unplug)
                    .accessibility_label(t(locale, Text::Disconnect))
                    .tooltip(t(locale, Text::Disconnect))
                    .on_click(move |_, _, cx| {
                        stores.send(AppCommand::Disconnect { id: id.clone() }, cx)
                    }),
            );
        }
        let content = column()
            .gap_2p5()
            .flex_none()
            .child(
                data_text(address, cx)
                    .text_size(crate::tokens::text::SECTION)
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate(),
            )
            .child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .text_size(crate::tokens::text::COMPACT)
                            .font_weight(FontWeight::MEDIUM)
                            .rounded(px(5.))
                            .px_2()
                            .py_0p5()
                            .bg(badge_bg)
                            .text_color(badge_fg)
                            .child(t(
                                locale,
                                if history {
                                    Text::ClosedRequest
                                } else {
                                    Text::Active
                                },
                            )),
                    )
                    .child({
                        let protocol = connection.protocol().label();
                        let transport = connection.network.trim().to_uppercase();
                        let label = if transport.is_empty() || transport == protocol {
                            protocol.to_owned()
                        } else {
                            format!("{protocol} · {transport}")
                        };
                        muted(label, cx).text_size(crate::tokens::text::COMPACT)
                    }),
            )
            .child(
                row()
                    .items_start()
                    .gap_3()
                    .child(detail(Text::Download, bytes(connection.download), locale, cx).flex_1())
                    .child(detail(Text::Upload, bytes(connection.upload), locale, cx).flex_1()),
            )
            .child(div().h(px(1.)).bg(cx.theme().border))
            .child(detail(
                Text::Process,
                connection.process.clone(),
                locale,
                cx,
            ))
            .child(detail(Text::Rule, connection.rule.clone(), locale, cx))
            .when(!connection.rule_payload.is_empty(), |panel| {
                panel.child(detail(
                    Text::Payload,
                    connection.rule_payload.clone(),
                    locale,
                    cx,
                ))
            })
            .child(detail(
                Text::Chain,
                connection.chains.join("  →  "),
                locale,
                cx,
            ))
            .when(dashboard, |content| {
                let mut content = content.child(div().h(px(1.)).bg(cx.theme().border)).child(
                    div()
                        .text_size(crate::tokens::text::BODY)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t(locale, Text::SocketDetails)),
                );
                if let Some(start) = &connection.started {
                    content = content.child(
                        row()
                            .items_start()
                            .gap_2()
                            .child(
                                detail(Text::Started, start.local_time.clone(), locale, cx)
                                    .flex_1(),
                            )
                            .child(
                                detail(
                                    Text::Elapsed,
                                    connection
                                        .duration_at(observed_ms)
                                        .map(elapsed)
                                        .unwrap_or_default(),
                                    locale,
                                    cx,
                                )
                                .flex_1(),
                            ),
                    );
                }
                if let Some(source) = connection.source {
                    content =
                        content.child(detail(Text::SourceAddress, source.to_string(), locale, cx));
                }
                if let Some(ip) = connection.destination_ip {
                    content =
                        content.child(detail(Text::ResolvedAddress, ip.to_string(), locale, cx));
                }
                if !connection.remote.is_empty() {
                    content = content.child(detail(
                        Text::RemoteAddress,
                        connection.remote.clone(),
                        locale,
                        cx,
                    ));
                }
                if !connection.inbound.is_empty() {
                    content = content.child(detail(
                        Text::Inbound,
                        connection.inbound.clone(),
                        locale,
                        cx,
                    ));
                }
                if !connection.process_path.is_empty()
                    && connection.process_path != connection.process
                {
                    content = content.child(detail(
                        Text::ProcessPath,
                        connection.process_path.clone(),
                        locale,
                        cx,
                    ));
                }
                content
            });
        body = body.child(content);
    } else {
        body = body.child(muted(t(locale, Text::SelectRequest), cx));
    }
    heading = heading.child(
        Button::new("close-inspector")
            .xsmall()
            .ghost()
            .icon(IconName::CircleX)
            .accessibility_label(t(locale, Text::ToggleInspector))
            .tooltip(t(locale, Text::ToggleInspector))
            .on_click(move |_, _, cx| {
                let _ = owner.update(cx, |view, cx| {
                    view.show_inspector = false;
                    cx.notify();
                });
            }),
    );
    column()
        .size_full()
        .gap_0()
        .bg(cx.theme().title_bar)
        .id("request-inspector")
        .child(heading)
        .child(body)
        .into_any_element()
}
fn draft_item(label: &'static str, expression: String) -> PopupMenuItem {
    let yaml = format!("- '{}'\n", expression.replace('\'', "''"));
    PopupMenuItem::new(label).on_click(move |_, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(yaml.clone()));
    })
}
