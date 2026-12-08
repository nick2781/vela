use super::{
    Locale, Page, Text, bytes, column, control, mono, muted, palette::NavigatePage, row, t,
};
use crate::stores::AppStores;
use gale_domain::{AppCommand, Connection, ConnectionQuery, ConnectionSnapshot};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        resizable::{h_resizable, resizable_panel},
    },
    prelude::FluentBuilder as _,
    *,
};
use std::{ops::Range, sync::Arc};

pub(super) struct OverviewActivity {
    stores: AppStores,
    _subscriptions: Vec<Subscription>,
}

impl OverviewActivity {
    pub(super) fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.connections, |_, _, cx| cx.notify()),
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
        ];
        Self {
            stores,
            _subscriptions: subscriptions,
        }
    }
}

impl Render for OverviewActivity {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let snapshot = &self.stores.connections.read(cx).0;
        column()
            .gap_0()
            .flex_shrink_0()
            .rounded(px(9.))
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .overflow_hidden()
            .child(
                row()
                    .h(px(35.))
                    .px_3()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t(locale, Text::LiveRequests)),
                    )
                    .child(
                        Button::new("overview-requests")
                            .xsmall()
                            .ghost()
                            .icon(IconName::ArrowUpRight)
                            .tooltip(t(locale, Text::Requests))
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(NavigatePage(Page::Requests)), cx);
                            }),
                    ),
            )
            .child(if snapshot.active.is_empty() {
                muted(t(locale, Text::NoRequests), cx)
                    .px_3()
                    .pb_3()
                    .into_any_element()
            } else {
                let columns = Columns {
                    policy: true,
                    upload: true,
                };
                column()
                    .gap_0()
                    .child(columns.header(locale, cx))
                    .children(
                        snapshot
                            .active
                            .iter()
                            .take(4)
                            .enumerate()
                            .map(|(i, connection)| {
                                columns.connection(connection, i, false, false, cx)
                            }),
                    )
                    .into_any_element()
            })
    }
}

pub(super) struct RequestsView {
    stores: AppStores,
    selected: Option<String>,
    history: bool,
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
            history: false,
            paused: None,
            query: ConnectionQuery::default(),
            input: None,
            input_locale: None,
            _subscriptions: subscriptions,
        }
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
            input.update(cx, |input, cx| {
                input.set_placeholder(t(locale, Text::FilterRequests), window, cx)
            });
            self.input_locale = Some(locale);
        }
        Input::new(input)
            .id("request-filter")
            .small()
            .cleanable(true)
            .prefix(Icon::new(IconName::Search).xsmall())
    }

    fn toolbar(
        &self,
        input: Input,
        count: usize,
        total: usize,
        locale: Locale,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut tabs = row().gap_0().p(px(2.)).rounded(px(6.)).bg(cx.theme().muted);
        for (history, id, label) in [
            (false, "active", Text::Active),
            (true, "history", Text::History),
        ] {
            let selected = self.history == history;
            tabs = tabs.child(
                Button::new(id)
                    .small()
                    .custom(control(cx, selected, cx.theme().accent_foreground))
                    .selected(selected)
                    .label(t(locale, label))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.history = history;
                        cx.notify();
                    })),
            );
        }
        let paused = self.paused.is_some();
        let action_label = t(
            locale,
            if self.history {
                Text::ClearHistory
            } else {
                Text::DisconnectAll
            },
        );
        row()
            .gap_2()
            .px_3()
            .py_2()
            .child(tabs)
            .child(div().flex_1().min_w(px(100.)).child(input))
            .child(
                mono(
                    if count == total {
                        count.to_string()
                    } else {
                        format!("{count}/{total}")
                    },
                    cx,
                )
                .text_size(px(11.))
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
            )
            .child(
                Button::new(if self.history {
                    "clear-history"
                } else {
                    "disconnect-all"
                })
                .small()
                .ghost()
                .icon(if self.history {
                    IconName::Trash
                } else {
                    IconName::Unplug
                })
                .tooltip(action_label)
                .accessibility_label(action_label)
                .disabled(paused || total == 0)
                .on_click(cx.listener(|view, _, _, cx| {
                    view.stores.send(
                        if view.history {
                            AppCommand::ClearHistory
                        } else {
                            AppCommand::DisconnectAll
                        },
                        cx,
                    )
                })),
            )
    }
}

fn entries(snapshot: &ConnectionSnapshot, history: bool) -> &[Connection] {
    if history {
        &snapshot.history
    } else {
        &snapshot.active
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
        let history = self.history;
        let rows = entries(&snapshot, history);
        let total = rows.len();
        let filtered: Option<Arc<[_]>> = (!self.query.is_empty()).then(|| {
            rows.iter()
                .enumerate()
                .filter_map(|(index, connection)| {
                    self.query
                        .matches(&connection.search_index)
                        .then_some(index)
                })
                .collect()
        });
        let count = filtered.as_ref().map_or(total, |indices| indices.len());
        let matching = |i| visible_row(rows, filtered.as_deref(), i);
        let selection = (0..count)
            .filter_map(matching)
            .find(|connection| self.selected.as_ref() == Some(&connection.id))
            .or_else(|| matching(0));
        let selected_id = selection.map(|connection| connection.id.clone());
        let inspector = inspector(selection, history, &self.stores, locale, cx);
        let input = self.filter_input(locale, window, cx);
        let owner = cx.entity().downgrade();
        let list = container_query(move |size, _, cx| {
            let columns = Columns::new(size.width);
            let snapshot = snapshot.clone();
            let filtered = filtered.clone();
            let selected_id = selected_id.clone();
            let owner = owner.clone();
            column()
                .gap_0()
                .size_full()
                .child(columns.header(locale, cx))
                .child(if count == 0 {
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
                    uniform_list("requests", count, move |range: Range<usize>, _, cx| {
                        let rows = entries(&snapshot, history);
                        range
                            .filter_map(|i| {
                                visible_row(rows, filtered.as_deref(), i)
                                    .map(|connection| (i, connection))
                            })
                            .map(|(index, connection)| {
                                let id = connection.id.clone();
                                let view = owner.clone();
                                let selected = selected_id.as_ref() == Some(&id);
                                let hover = cx.theme().list_hover;
                                columns
                                    .connection(connection, index, selected, history, cx)
                                    .cursor_pointer()
                                    .hover(move |row| if selected { row } else { row.bg(hover) })
                                    .on_click(move |_, _, cx| {
                                        let _ = view.update(cx, |view, cx| {
                                            view.selected = Some(id.clone());
                                            cx.notify();
                                        });
                                    })
                                    .test_support()
                            })
                            .collect::<Vec<_>>()
                    })
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .into_any_element()
                })
        });

        column()
            .gap_0()
            .w_full()
            .flex_1()
            .min_h_0()
            .rounded(px(9.))
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .overflow_hidden()
            .child(self.toolbar(input, count, total, locale, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        h_resizable("requests-inspector-divider")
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
                            ),
                    ),
            )
    }
}

fn visible_row<'a>(
    rows: &'a [Connection],
    filtered: Option<&[usize]>,
    index: usize,
) -> Option<&'a Connection> {
    let index = match filtered {
        Some(indices) => *indices.get(index)?,
        None => index,
    };
    rows.get(index)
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
            .child(process.w(px(84.)).flex_none())
            .when(self.policy, |row| row.child(policy.w(px(92.)).flex_none()))
            .when(self.upload, |row| {
                row.child(upload.w(px(74.)).flex_none().text_right())
            })
            .child(download.w(px(74.)).flex_none().text_right())
    }

    fn header(self, locale: Locale, cx: &App) -> Div {
        let label = |key| div().truncate().child(t(locale, key));
        self.layout(
            label(Text::Host),
            label(Text::Process),
            label(Text::Policy),
            label(Text::Upload),
            label(Text::Download),
        )
        .h(px(29.))
        .flex_none()
        .border_b_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().list_head)
        .text_size(px(11.))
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
            theme.list_active
        } else if index.is_multiple_of(2) {
            theme.background
        } else {
            theme.muted.opacity(0.55)
        };
        self.layout(
            row()
                .gap_1p5()
                .child(super::appearance::status_dot(!history, cx))
                .child(mono(connection.address(), cx).min_w_0().truncate()),
            div().truncate().child(connection.process.clone()),
            div()
                .truncate()
                .child(connection.chains.first().cloned().unwrap_or_default()),
            mono(bytes(connection.upload), cx),
            mono(bytes(connection.download), cx),
        )
        .id(SharedString::from(connection.id.clone()))
        .relative()
        .h(px(31.))
        .flex_none()
        .text_size(px(11.))
        .bg(background)
        .when(selected, |row| {
            row.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(2.))
                    .bg(theme.list_active_border),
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
    let text = if matches!(label, Text::Download | Text::Upload) {
        mono(value, cx)
    } else {
        div().child(value)
    };
    column()
        .gap_0()
        .child(
            div()
                .text_size(px(10.))
                .text_color(cx.theme().muted_foreground)
                .child(t(locale, label)),
        )
        .child(text.text_size(px(12.)))
}

fn inspector(
    connection: Option<&Connection>,
    history: bool,
    stores: &AppStores,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let mut heading = row()
        .gap_2()
        .h(px(29.))
        .flex_none()
        .px_3()
        .bg(cx.theme().list_head)
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .text_size(px(11.))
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
    if let Some(connection) = connection {
        let address = connection.address();
        let copy_address = address.clone();
        let id = connection.id.clone();
        let stores = stores.clone();
        let style = if history {
            cx.theme().muted_foreground
        } else {
            cx.theme().success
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
            .gap_1p5()
            .flex_none()
            .child(
                mono(address, cx)
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate(),
            )
            .child(
                row()
                    .gap_1p5()
                    .child(
                        div()
                            .text_size(px(10.))
                            .rounded(px(4.))
                            .px_1p5()
                            .bg(style.opacity(0.16))
                            .text_color(style)
                            .child(t(
                                locale,
                                if history {
                                    Text::ClosedRequest
                                } else {
                                    Text::Active
                                },
                            )),
                    )
                    .child(muted(connection.network.to_uppercase(), cx).text_size(px(10.))),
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
            .child(detail(Text::Rules, connection.rule.clone(), locale, cx))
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
            ));
        body = body.child(content);
    } else {
        body = body.child(muted(t(locale, Text::SelectRequest), cx));
    }
    column()
        .size_full()
        .gap_0()
        .bg(cx.theme().title_bar)
        .id("request-inspector")
        .child(heading)
        .child(body)
        .into_any_element()
}
