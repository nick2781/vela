use super::hosts::HostsView;
use super::{
    Locale, Text, card, column, control, data_text, muted, row, segment_group, segment_tab, t,
};
use crate::stores::AppStores;
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Icon, Selectable, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
    },
    *,
};
use std::sync::Arc;
use vela_domain::{
    AppCommand, DnsRecordType, DnsResponse, LogFilter, LogLevel, LogSnapshot, ResolverCache,
    VelaError,
};

pub(super) struct NetworkTools {
    stores: AppStores,
    dns: Entity<DnsTools>,
    logs: Entity<Logs>,
    hosts: Option<Entity<HostsView>>,
    selected: ToolsTab,
    _locale: Subscription,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToolsTab {
    Logs,
    Dns,
    Hosts,
}

impl NetworkTools {
    pub(super) fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let locale = cx.observe(&stores.settings, |_, _, cx| cx.notify());
        Self {
            dns: cx.new(|cx| DnsTools::new(stores.clone(), cx)),
            logs: cx.new(|cx| Logs::new(stores.clone(), cx)),
            stores,
            hosts: None,
            selected: ToolsTab::Logs,
            _locale: locale,
        }
    }

    pub(super) fn save_hosts(&mut self, cx: &mut Context<Self>) {
        if self.selected == ToolsTab::Hosts
            && let Some(hosts) = &self.hosts
        {
            hosts.update(cx, |view, cx| view.save(cx));
        }
    }
}

impl Render for NetworkTools {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let stores = self.stores.clone();
        let open_folder = Button::new("tools-data-folder")
            .small()
            .ghost()
            .icon(IconName::FolderOpen)
            .label(t(locale, Text::OpenDataDirectory))
            .disabled(self.stores.settings.read(cx).snapshot.mock)
            .on_click(move |_, _, cx| stores.send(AppCommand::OpenDataDirectory, cx));
        let mut tabs = segment_group(cx);
        for (tab, id, label) in [
            (ToolsTab::Logs, "tools-tab-logs", Text::Logs),
            (ToolsTab::Dns, "tools-tab-dns", Text::DnsTools),
            (ToolsTab::Hosts, "tools-tab-hosts", Text::Hosts),
        ] {
            let selected = self.selected == tab;
            tabs = tabs.child(segment_tab(id, t(locale, label), selected, cx).on_click(
                cx.listener(move |view, _, _, cx| {
                    view.selected = tab;
                    if tab == ToolsTab::Hosts && view.hosts.is_none() {
                        view.hosts = Some(cx.new(|cx| HostsView::new(view.stores.clone(), cx)));
                    }
                    cx.notify();
                }),
            ));
        }
        column()
            .size_full()
            .min_h_0()
            .gap_2()
            .child(
                row()
                    .flex_none()
                    .justify_between()
                    .child(tabs)
                    .child(open_folder),
            )
            .child(
                column()
                    .min_h_0()
                    .flex_1()
                    .gap_0()
                    .child(match self.selected {
                        ToolsTab::Logs => self.logs.clone().into_any_element(),
                        ToolsTab::Dns => self.dns.clone().into_any_element(),
                        ToolsTab::Hosts => div()
                            .size_full()
                            .children(self.hosts.clone())
                            .into_any_element(),
                    }),
            )
    }
}

struct SearchField {
    input: Entity<InputState>,
    locale: Option<Locale>,
    _subscription: Subscription,
}

impl SearchField {
    fn render(
        &mut self,
        id: &'static str,
        placeholder: Text,
        locale: Locale,
        window: &mut Window,
        cx: &mut App,
    ) -> Input {
        if self.locale != Some(locale) {
            self.input.update(cx, |state, cx| {
                state.set_placeholder(t(locale, placeholder), window, cx)
            });
            self.locale = Some(locale);
        }
        Input::new(&self.input)
            .id(id)
            .small()
            .cleanable(true)
            .prefix(Icon::new(IconName::Search).xsmall())
    }
}

pub(super) struct Logs {
    stores: AppStores,
    search: Option<SearchField>,
    filter: LogFilter,
    paused: Option<Arc<LogSnapshot>>,
    exporting: bool,
    export: Option<Result<(), String>>,
    _subscriptions: Vec<Subscription>,
}

impl Logs {
    pub(super) fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.logs, |view, _, cx| {
                if view.paused.is_none() {
                    cx.notify();
                }
            }),
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
        ];
        Self {
            stores,
            search: None,
            filter: LogFilter::default(),
            paused: None,
            exporting: false,
            export: None,
            _subscriptions: subscriptions,
        }
    }

    fn export(&mut self, snapshot: Arc<LogSnapshot>, cx: &mut Context<Self>) {
        let destination = cx.prompt_for_new_path(std::path::Path::new("."), Some("vela.log"));
        let runtime = self.stores.runtime.clone();
        let filter = self.filter.clone();
        self.exporting = true;
        self.export = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = match destination.await {
                Ok(Ok(Some(path))) => Some(
                    runtime
                        .export_logs(path, snapshot, filter)
                        .await
                        .map_err(|error| error.to_string()),
                ),
                Ok(Ok(None)) => None,
                Ok(Err(error)) => Some(Err(error.to_string())),
                Err(_) => None,
            };
            let _ = view.update(cx, |view, cx| {
                view.exporting = false;
                view.export = result;
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for Logs {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let snapshot = self
            .paused
            .as_ref()
            .unwrap_or(&self.stores.logs.read(cx).0)
            .clone();
        let entries: Vec<_> = snapshot
            .entries
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, entry)| self.filter.matches(entry))
            .map(|(index, _)| index)
            .collect();
        let search = self
            .search
            .get_or_insert_with(|| {
                let input = cx.new(|cx| InputState::new(window, cx));
                let subscription = cx.subscribe(&input, |view, input, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        view.filter.keyword = input.read(cx).value().trim().to_lowercase();
                        cx.notify();
                    }
                });
                SearchField {
                    input,
                    locale: None,
                    _subscription: subscription,
                }
            })
            .render("log-filter", Text::FilterLogs, locale, window, cx);
        let level = self.filter.level;
        let view = cx.entity().downgrade();
        let levels = Button::new("log-level")
            .small()
            .outline()
            .label(level.map_or(t(locale, Text::AllLogLevels), LogLevel::name))
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                std::iter::once(None)
                    .chain(LogLevel::KNOWN.into_iter().map(Some))
                    .fold(menu, |menu, choice| {
                        let view = view.clone();
                        menu.item(
                            PopupMenuItem::new(
                                choice.map_or(t(locale, Text::AllLogLevels), LogLevel::name),
                            )
                            .checked(level == choice)
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |view, cx| {
                                    view.filter.level = choice;
                                    cx.notify();
                                });
                            }),
                        )
                    })
            });
        let paused = self.paused.is_some();
        let count = entries.len();
        let export_snapshot = snapshot.clone();
        let toolbar = row()
            .flex_wrap()
            .p_2()
            .gap_2()
            .child(levels)
            .child(div().flex_1().min_w(px(90.)).child(search))
            .child(
                data_text(count.to_string(), cx)
                    .flex_none()
                    .whitespace_nowrap()
                    .text_size(crate::tokens::text::CAPTION)
                    .text_color(cx.theme().muted_foreground),
            )
            .child(
                Button::new("pause-logs")
                    .small()
                    .selected(paused)
                    .custom(control(cx, paused, cx.theme().accent_foreground))
                    .icon(if paused {
                        IconName::Play
                    } else {
                        IconName::Pause
                    })
                    .tooltip(t(locale, if paused { Text::Resume } else { Text::Pause }))
                    .on_click(cx.listener(|view, _, _, cx| {
                        if view.paused.take().is_none() {
                            view.paused = Some(view.stores.logs.read(cx).0.clone());
                        }
                        cx.notify();
                    })),
            )
            .child(
                Button::new("export-logs")
                    .small()
                    .ghost()
                    .icon(IconName::Upload)
                    .tooltip(t(locale, Text::ExportLogs))
                    .disabled(self.exporting || count == 0)
                    .on_click(
                        cx.listener(move |view, _, _, cx| view.export(export_snapshot.clone(), cx)),
                    ),
            )
            .child(
                Button::new("clear-logs")
                    .small()
                    .ghost()
                    .icon(IconName::Trash)
                    .tooltip(t(locale, Text::Clear))
                    .disabled(paused || snapshot.entries.is_empty())
                    .on_click(
                        cx.listener(|view, _, _, cx| view.stores.send(AppCommand::ClearLogs, cx)),
                    ),
            );
        let mut panel = card(cx)
            .p_0()
            .gap_0()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .child(toolbar);
        if let Some(result) = &self.export {
            panel = panel.child(
                div()
                    .px_3()
                    .pb_2()
                    .text_size(crate::tokens::text::BODY)
                    .text_color(if result.is_ok() {
                        cx.theme().success
                    } else {
                        cx.theme().danger
                    })
                    .child(
                        result
                            .as_ref()
                            .map(|_| t(locale, Text::LogsExported))
                            .unwrap_or_else(|e| e)
                            .to_owned(),
                    ),
            );
        }
        panel = panel.child(
            row()
                .h(px(36.))
                .flex_none()
                .px_3()
                .border_b_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().list_head)
                .font_weight(FontWeight::MEDIUM)
                .text_size(crate::tokens::text::COMPACT)
                .text_color(cx.theme().muted_foreground)
                .child(
                    div()
                        .w(px(72.))
                        .flex_none()
                        .whitespace_nowrap()
                        .child(t(locale, Text::LogSequence)),
                )
                .child(
                    div()
                        .w(px(84.))
                        .flex_none()
                        .whitespace_nowrap()
                        .child(t(locale, Text::LogLevel)),
                )
                .child(t(locale, Text::LogMessage)),
        );
        if count == 0 {
            return panel.child(muted(t(locale, Text::Empty), cx).p_3());
        }
        panel.child(
            uniform_list("live-logs", count, move |range, _, cx| {
                range
                    .filter_map(|index| {
                        entries
                            .get(index)
                            .and_then(|index| snapshot.entries.get(*index))
                            .map(|entry| (index, entry))
                    })
                    .map(|(index, entry)| {
                        let color = match entry.level {
                            LogLevel::Warning => cx.theme().warning,
                            LogLevel::Error => cx.theme().danger,
                            LogLevel::Info => cx.theme().chart_1,
                            _ => cx.theme().muted_foreground,
                        };
                        row()
                            .w_full()
                            .h(px(36.))
                            .px_3()
                            .text_size(crate::tokens::text::BODY)
                            .bg(if index.is_multiple_of(2) {
                                cx.theme().colors.list
                            } else {
                                cx.theme().list_even
                            })
                            .hover(|r| r.bg(cx.theme().list_hover))
                            .id(("live-log", entry.sequence as usize))
                            .child(
                                data_text(format!("{:06}", entry.sequence), cx)
                                    .w(px(72.))
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .text_color(cx.theme().muted_foreground),
                            )
                            .child(
                                data_text(entry.level.name(), cx)
                                    .w(px(84.))
                                    .flex_none()
                                    .whitespace_nowrap()
                                    .text_color(color),
                            )
                            .child(
                                data_text(entry.message.clone(), cx)
                                    .min_w_0()
                                    .truncate()
                                    .flex_1(),
                            )
                            .test_support()
                    })
                    .collect::<Vec<_>>()
            })
            .w_full()
            .min_h_0()
            .flex_1(),
        )
    }
}

pub(super) struct DnsTools {
    stores: AppStores,
    search: Option<SearchField>,
    kind: DnsRecordType,
    querying: bool,
    answer: Option<(String, DnsRecordType, Result<DnsResponse, VelaError>)>,
    flushing: bool,
    flush: Option<Result<ResolverCache, VelaError>>,
    _subscriptions: Vec<Subscription>,
}

impl DnsTools {
    pub(super) fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscriptions = vec![
            cx.observe(&stores.settings, |_, _, cx| cx.notify()),
            cx.observe(&stores.dns_stream, |_, _, cx| cx.notify()),
        ];
        Self {
            stores,
            search: None,
            kind: DnsRecordType::A,
            querying: false,
            answer: None,
            flushing: false,
            flush: None,
            _subscriptions: subscriptions,
        }
    }

    fn query(&mut self, cx: &mut Context<Self>) {
        if self.querying || !self.stores.settings.read(cx).snapshot.connected {
            return;
        }
        let Some(search) = &self.search else {
            return;
        };
        let name = search.input.read(cx).value().trim().to_owned();
        if name.is_empty() {
            return;
        }
        let kind = self.kind;
        let runtime = self.stores.runtime.clone();
        self.querying = true;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = runtime.query_dns(name.clone(), kind).await;
            let _ = view.update(cx, |view, cx| {
                view.querying = false;
                view.answer = Some((name, kind, result));
                cx.notify();
            });
        })
        .detach();
    }

    fn flush(&mut self, cache: ResolverCache, cx: &mut Context<Self>) {
        if self.flushing || !self.stores.settings.read(cx).snapshot.connected {
            return;
        }
        let runtime = self.stores.runtime.clone();
        self.flushing = true;
        self.flush = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = runtime.flush_resolver_cache(cache).await.map(|()| cache);
            let _ = view.update(cx, |view, cx| {
                view.flush = Some(result);
                view.flushing = false;
                cx.notify();
            });
        })
        .detach();
    }
}

fn dns_result(answer: &DnsResponse, locale: Locale, cx: &App) -> AnyElement {
    let status = match answer.status {
        0 => "NOERROR".into(),
        1 => "FORMERR".into(),
        2 => "SERVFAIL".into(),
        3 => "NXDOMAIN".into(),
        4 => "NOTIMP".into(),
        5 => "REFUSED".into(),
        number => format!("RCODE {number}"),
    };
    let mut result = column().gap_1().id("dns-response").test_support().child(
        data_text(status, cx)
            .text_size(crate::tokens::text::COMPACT)
            .text_color(if answer.status == 0 {
                cx.theme().success
            } else {
                cx.theme().warning
            }),
    );
    if answer.answers.is_empty() {
        return result
            .child(muted(t(locale, Text::NoDnsAnswers), cx))
            .into_any_element();
    }
    let record_row = |r_type: Div, ttl: Div, name: Div, value: Div| {
        row()
            .gap_2()
            .px_3()
            .h(px(33.))
            .flex_none()
            .text_size(crate::tokens::text::COMPACT)
            .child(r_type.w(px(68.)).flex_none().whitespace_nowrap())
            .child(ttl.w(px(60.)).text_right().flex_none().whitespace_nowrap())
            .child(name.min_w_0().flex_1().truncate())
            .child(value.min_w_0().flex_1().truncate())
    };
    result = result.child(
        record_row(
            div().child(t(locale, Text::RuleType)),
            div().child("TTL"),
            div().child(t(locale, Text::Host)),
            div().child(t(locale, Text::DnsAnswer)),
        )
        .bg(cx.theme().list_head)
        .border_b_1()
        .border_color(cx.theme().border)
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().muted_foreground),
    );
    for (index, entry) in answer.answers.iter().take(64).enumerate() {
        let record_type = DnsRecordType::ALL
            .iter()
            .find(|kind| kind.number() == entry.record_type)
            .map_or_else(
                || format!("TYPE{}", entry.record_type),
                |kind| kind.name().to_owned(),
            );
        result = result.child(
            record_row(
                data_text(record_type, cx),
                data_text(entry.ttl.to_string(), cx),
                data_text(entry.name.clone(), cx),
                data_text(entry.data.clone(), cx),
            )
            .bg(if index.is_multiple_of(2) {
                cx.theme().colors.list
            } else {
                cx.theme().list_even
            })
            .hover(|r| r.bg(cx.theme().list_hover)),
        );
    }
    if answer.answers.len() > 64 {
        result = result.child(
            data_text(format!("64 / {}", answer.answers.len()), cx)
                .text_size(crate::tokens::text::CAPTION),
        );
    }
    result.into_any_element()
}

impl Render for DnsTools {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let connected = self.stores.settings.read(cx).snapshot.connected;
        let field = self.search.get_or_insert_with(|| {
            let input = cx.new(|cx| InputState::new(window, cx));
            let subscription =
                cx.subscribe(&input, |view, _, event: &InputEvent, cx| match event {
                    InputEvent::PressEnter { .. } => view.query(cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                });
            SearchField {
                input,
                locale: None,
                _subscription: subscription,
            }
        });
        let empty = field.input.read(cx).value().trim().is_empty();
        let search = field.render("dns-name", Text::DnsName, locale, window, cx);
        let selected = self.kind;
        let view = cx.entity().downgrade();
        let kinds = Button::new("dns-kind")
            .small()
            .outline()
            .label(selected.name())
            .dropdown_caret(true)
            .dropdown_menu(move |menu, _, _| {
                DnsRecordType::ALL.into_iter().fold(menu, |menu, choice| {
                    let view = view.clone();
                    menu.item(
                        PopupMenuItem::new(choice.name())
                            .checked(choice == selected)
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |view, cx| {
                                    view.kind = choice;
                                    cx.notify();
                                });
                            }),
                    )
                })
            });
        let mut lookup = card(cx)
            .gap_2()
            .p_3()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t(locale, Text::DnsLookup)),
            )
            .child(
                row()
                    .child(div().flex_1().min_w_0().child(search))
                    .child(kinds)
                    .child(
                        Button::new("dns-lookup")
                            .small()
                            .primary()
                            .label(t(locale, Text::Query))
                            .loading(self.querying)
                            .disabled(!connected || self.querying || empty)
                            .on_click(cx.listener(|view, _, _, cx| view.query(cx))),
                    ),
            );
        if let Some((name, kind, answer)) = &self.answer {
            lookup = lookup.child(
                data_text(format!("{name} · {}", kind.name()), cx)
                    .text_size(crate::tokens::text::COMPACT),
            );
            lookup = match answer {
                Ok(answer) => lookup.child(dns_result(answer, locale, cx)),
                Err(error) => lookup.child(
                    div()
                        .text_size(crate::tokens::text::COMPACT)
                        .text_color(cx.theme().danger)
                        .child(if matches!(error, VelaError::Controller { status: 500 }) {
                            t(locale, Text::DnsResolverUnavailable).to_owned()
                        } else {
                            error.to_string()
                        }),
                ),
            };
        }
        let mut cache = card(cx)
            .p_3()
            .gap_2()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t(locale, Text::ResolverCache)),
            )
            .child(
                row().gap_2().children(
                    [
                        ("flush-dns", Text::FlushDns, ResolverCache::Dns),
                        ("flush-fake-ip", Text::FlushFakeIp, ResolverCache::FakeIp),
                    ]
                    .into_iter()
                    .map(|(id, label, kind)| {
                        Button::new(id)
                            .small()
                            .icon(IconName::RotateCw)
                            .label(t(locale, label))
                            .disabled(!connected || self.flushing)
                            .on_click(cx.listener(move |view, _, _, cx| view.flush(kind, cx)))
                    }),
                ),
            );
        if let Some(result) = &self.flush {
            let message = match result {
                Ok(cache) => muted(
                    t(
                        locale,
                        if *cache == ResolverCache::Dns {
                            Text::DnsFlushed
                        } else {
                            Text::FakeIpFlushed
                        },
                    ),
                    cx,
                ),
                Err(VelaError::Controller { status: 400 }) => {
                    muted(t(locale, Text::FakeIpUnavailable), cx)
                }
                Err(error) => div()
                    .text_size(crate::tokens::text::BODY)
                    .text_color(cx.theme().danger)
                    .child(error.to_string()),
            };
            cache = cache.child(
                div()
                    .id("resolver-cache-result")
                    .test_support()
                    .child(message),
            );
        }
        let dns_stream = self.stores.dns_stream.read(cx).0.clone();
        let stores_clear_dns = self.stores.clone();
        let mut live_dns = card(cx).p_3().gap_2().child(
            row()
                .justify_between()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t(locale, Text::LiveDnsStream)),
                )
                .child(
                    Button::new("dns-stream-clear")
                        .xsmall()
                        .ghost()
                        .label(t(locale, Text::Clear))
                        .disabled(dns_stream.events.is_empty())
                        .on_click(move |_, _, _| stores_clear_dns.runtime.clear_dns_stream()),
                ),
        );
        if dns_stream.events.is_empty() {
            live_dns = live_dns.child(muted(t(locale, Text::NoDnsQueries), cx));
        } else {
            let mut rows = column().gap_1();
            for event in dns_stream.events.iter().take(40) {
                let lat = event
                    .elapsed_ms
                    .map_or_else(|| "—".into(), |ms| format!("{ms} ms"));
                rows = rows.child(
                    row()
                        .w_full()
                        .px_2()
                        .py_1()
                        .gap_2()
                        .rounded(px(6.))
                        .bg(cx.theme().muted)
                        .text_size(crate::tokens::text::CAPTION)
                        .child(
                            data_text(event.timestamp.clone(), cx)
                                .w(px(72.))
                                .flex_none()
                                .whitespace_nowrap()
                                .text_color(cx.theme().muted_foreground),
                        )
                        .child(
                            data_text(event.record_type.clone(), cx)
                                .w(px(48.))
                                .flex_none()
                                .whitespace_nowrap()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(cx.theme().chart_1),
                        )
                        .child(
                            data_text(event.domain.clone(), cx)
                                .flex_1()
                                .min_w_0()
                                .truncate(),
                        )
                        .child(
                            data_text(event.answer.clone(), cx)
                                .w(px(140.))
                                .flex_none()
                                .truncate()
                                .text_color(cx.theme().success),
                        )
                        .child(
                            div()
                                .w(px(90.))
                                .flex_none()
                                .truncate()
                                .text_color(cx.theme().muted_foreground)
                                .child(event.upstream.clone()),
                        )
                        .child(
                            data_text(lat, cx)
                                .w(px(64.))
                                .text_right()
                                .flex_none()
                                .whitespace_nowrap()
                                .text_color(cx.theme().muted_foreground),
                        ),
                );
            }
            live_dns = live_dns.child(rows);
        }
        column()
            .id("dns-tools")
            .h_full()
            .min_h_0()
            .overflow_y_scroll()
            .child(lookup)
            .child(cache)
            .child(live_dns)
    }
}
