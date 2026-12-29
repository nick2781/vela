use super::{super::process_icon, Locale, RequestsView, Text, bytes, column, data_text, row, t};
use crate::{stores::AppStores, tokens::text};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Icon, Selectable, Sizable,
        button::{Button, ButtonVariants},
        menu::{ContextMenuExt as _, PopupMenuItem},
    },
    prelude::FluentBuilder as _,
    *,
};
use std::{collections::HashMap, sync::Arc, time::Duration};
use vela_domain::{
    Connection, ConnectionFacet, ConnectionProtocol, ConnectionRow, ConnectionSnapshot,
    DashboardColumn, DashboardColumns,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    Recent,
    Active,
    Closed,
}

impl Scope {
    pub(super) fn contains(self, row: ConnectionRow) -> bool {
        match self {
            Self::Recent => true,
            Self::Active => !row.is_closed(),
            Self::Closed => row.is_closed(),
        }
    }

    fn count(self, facet: &ConnectionFacet) -> usize {
        match self {
            Self::Recent => facet.active + facet.closed,
            Self::Active => facet.active,
            Self::Closed => facet.closed,
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Facet {
    #[default]
    Process,
    Domain,
    Device,
}

impl Facet {
    fn entries(self, snapshot: &ConnectionSnapshot) -> &[ConnectionFacet] {
        match self {
            Self::Process => &snapshot.processes,
            Self::Domain => &snapshot.domains,
            Self::Device => &snapshot.devices,
        }
    }

    pub(super) fn key<'a>(self, connection: &'a Connection) -> std::borrow::Cow<'a, str> {
        match self {
            Self::Process => std::borrow::Cow::Borrowed(&connection.process),
            Self::Domain => std::borrow::Cow::Borrowed(&connection.host),
            Self::Device => std::borrow::Cow::Owned(connection.device_label()),
        }
    }
}

pub(super) fn facets(
    view: &RequestsView,
    snapshot: Arc<ConnectionSnapshot>,
    total: usize,
    locale: Locale,
    cx: &mut Context<RequestsView>,
) -> AnyElement {
    let facet = view.facet;
    let scope = view.scope;
    let theme = cx.theme();
    let mut tabs = div()
        .grid()
        .grid_cols(3)
        .w_full()
        .min_w_0()
        .gap(px(2.))
        .p(px(2.))
        .rounded(px(7.))
        .bg(theme.tab_bar_segmented);
    for (index, (kind, label)) in [
        (Facet::Process, Text::Process),
        (Facet::Domain, Text::Domain),
        (Facet::Device, Text::Device),
    ]
    .into_iter()
    .enumerate()
    {
        let selected = facet == kind;
        let label_text = t(locale, label);
        tabs = tabs.child(
            div()
                .id(("request-facet", index))
                .w_full()
                .min_w_0()
                .h(px(24.))
                .px_1()
                .rounded(px(5.5))
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .cursor_pointer()
                .text_size(crate::tokens::text::CAPTION)
                .font_weight(if selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .when(selected, |d| {
                    d.bg(theme.primary)
                        .text_color(theme.primary_foreground)
                        .shadow_xs()
                })
                .when(!selected, |d| {
                    d.text_color(theme.foreground.opacity(0.84)).hover(|s| {
                        s.bg(theme.foreground.opacity(0.06))
                            .text_color(theme.foreground)
                    })
                })
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_center()
                        .child(label_text),
                )
                .on_click(cx.listener(move |view, _, _, cx| {
                    if view.facet != kind {
                        view.facet = kind;
                        view.group = None;
                        cx.notify();
                    }
                })),
        );
    }
    let all = facet_button(
        "request-facet-all",
        t(locale, Text::AllRequests).into(),
        total,
        Icon::new(IconName::ListFilter)
            .size(px(14.))
            .text_color(cx.theme().muted_foreground)
            .flex_none()
            .into_any_element(),
        view.group.is_none(),
        cx,
    )
    .on_click(cx.listener(|view, _, _, cx| {
        view.group = None;
        cx.notify();
    }));
    let owner = cx.entity().downgrade();
    let selected = view.group.clone();
    let indices: Vec<_> = facet
        .entries(&snapshot)
        .iter()
        .enumerate()
        .filter_map(|(i, group)| (scope.count(group) != 0).then_some(i))
        .collect();
    let process_paths: Arc<HashMap<String, String>> = Arc::new(if facet == Facet::Process {
        let mut map = HashMap::new();
        for row_ref in &snapshot.recent {
            if let Some(conn) = row_ref.get(&snapshot)
                && !conn.process.is_empty()
                && !conn.process_path.is_empty()
            {
                map.entry(conn.process.clone())
                    .or_insert_with(|| conn.process_path.clone());
            }
        }
        map
    } else {
        HashMap::new()
    });
    let section_title = |title: &str, cx: &App| {
        div()
            .px_2()
            .pt_2()
            .pb_0p5()
            .text_size(crate::tokens::text::CAPTION)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(cx.theme().muted_foreground)
            .child(title.to_owned())
    };
    column()
        .id("request-facets")
        .gap_1()
        .w_full()
        .flex_1()
        .min_h_0()
        .px_2p5()
        .pb_2p5()
        .bg(cx.theme().sidebar)
        .child(tabs)
        .child(section_title(t(locale, Text::Requests), cx))
        .child(all)
        .child(section_title(
            t(
                locale,
                match facet {
                    Facet::Process => Text::Process,
                    Facet::Domain => Text::Domain,
                    Facet::Device => Text::Device,
                },
            ),
            cx,
        ))
        .child(
            uniform_list(
                "request-facet-groups",
                indices.len(),
                move |range, _, cx| {
                    let groups = facet.entries(&snapshot);
                    range
                        .filter_map(|i| Some((i, groups.get(*indices.get(i)?)?)))
                        .map(|(index, group)| {
                            let name = group.name.clone();
                            let owner = owner.clone();
                            let label = if name.is_empty() {
                                t(locale, Text::Unknown).into()
                            } else {
                                name.clone()
                            };
                            let icon = match facet {
                                Facet::Process => {
                                    let path =
                                        process_paths.get(&name).map(String::as_str).unwrap_or("");
                                    process_icon(&name, path, px(21.), cx)
                                }
                                Facet::Domain => Icon::new(IconName::Globe)
                                    .size(px(16.))
                                    .text_color(cx.theme().muted_foreground)
                                    .flex_none()
                                    .into_any_element(),
                                Facet::Device => Icon::new(if name == "This Mac" {
                                    IconName::Laptop
                                } else {
                                    IconName::Smartphone
                                })
                                .size(px(16.))
                                .text_color(if name == "This Mac" {
                                    cx.theme().muted_foreground
                                } else {
                                    cx.theme().primary
                                })
                                .flex_none()
                                .into_any_element(),
                            };
                            facet_button(
                                ("request-facet-group", index),
                                label,
                                scope.count(group),
                                icon,
                                selected.as_ref() == Some(&name),
                                cx,
                            )
                            .on_click(move |_, _, cx| {
                                let _ = owner.update(cx, |view, cx| {
                                    view.group = Some(name.clone());
                                    cx.notify();
                                });
                            })
                        })
                        .collect::<Vec<_>>()
                },
            )
            .flex_1()
            .min_h_0()
            .w_full(),
        )
        .test_support()
        .into_any_element()
}

fn facet_button(
    id: impl Into<ElementId>,
    label: String,
    count: usize,
    icon: AnyElement,
    selected: bool,
    cx: &App,
) -> Button {
    Button::new(id)
        .small()
        .h(px(34.))
        .w_full()
        .rounded(px(7.))
        .overflow_hidden()
        .text_size(crate::tokens::text::COMPACT)
        .accessibility_label(label.clone())
        .tooltip(label.clone())
        .custom(super::sidebar_control(cx, selected))
        .selected(selected)
        .child(
            row()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .w(px(22.))
                        .h(px(22.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .when(selected, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(label),
                ),
        )
        .child(
            data_text(count.to_string(), cx)
                .min_w(px(20.))
                .flex_none()
                .text_right()
                .whitespace_nowrap()
                .text_size(crate::tokens::text::CAPTION)
                .text_color(cx.theme().muted_foreground),
        )
}

#[derive(Clone, Copy)]
struct DragColumn(DashboardColumn);

struct DragColumnGhost {
    label: SharedString,
}

impl Render for DragColumnGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .px_2p5()
            .py_1()
            .rounded(px(6.))
            .bg(theme.popover)
            .border_1()
            .border_color(theme.primary.opacity(0.6))
            .shadow_md()
            .text_size(text::CAPTION)
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.foreground)
            .child(self.label.clone())
    }
}

pub(super) fn column_label(column: DashboardColumn, locale: Locale) -> &'static str {
    t(
        locale,
        match column {
            DashboardColumn::Started => Text::Started,
            DashboardColumn::Process => Text::Process,
            DashboardColumn::Rule => Text::Rule,
            DashboardColumn::RulePayload => Text::Payload,
            DashboardColumn::Policy => Text::Policy,
            DashboardColumn::Outbound => Text::OutboundNode,
            DashboardColumn::Upload => Text::Upload,
            DashboardColumn::Download => Text::Download,
            DashboardColumn::Total => Text::TotalColumn,
            DashboardColumn::Elapsed => Text::Elapsed,
            DashboardColumn::Protocol => Text::Protocol,
            DashboardColumn::Inbound => Text::Inbound,
            DashboardColumn::DestinationIp => Text::DestIpColumn,
            DashboardColumn::Source => Text::SourceColumn,
            DashboardColumn::Host => Text::Host,
        },
    )
}

fn column_width(column: DashboardColumn) -> f32 {
    match column {
        DashboardColumn::Started => 74.0,
        DashboardColumn::Process => 122.0,
        DashboardColumn::Rule => 96.0,
        DashboardColumn::RulePayload => 124.0,
        DashboardColumn::Policy => 92.0,
        DashboardColumn::Outbound => 98.0,
        DashboardColumn::Upload => 92.0,
        DashboardColumn::Download => 92.0,
        DashboardColumn::Total => 92.0,
        DashboardColumn::Elapsed => 64.0,
        DashboardColumn::Protocol => 64.0,
        DashboardColumn::Inbound => 68.0,
        DashboardColumn::DestinationIp => 118.0,
        DashboardColumn::Source => 128.0,
        DashboardColumn::Host => 190.0,
    }
}

fn column_right_aligned(column: DashboardColumn) -> bool {
    matches!(
        column,
        DashboardColumn::Upload
            | DashboardColumn::Download
            | DashboardColumn::Total
            | DashboardColumn::Elapsed
    )
}

#[derive(Clone)]
pub(super) struct DetailedColumns {
    visible: Arc<[DashboardColumn]>,
}

impl DetailedColumns {
    pub(super) fn new(columns: &DashboardColumns) -> Self {
        Self {
            visible: columns.visible_columns().into(),
        }
    }

    pub(super) fn min_width(&self) -> Pixels {
        // Horizontal padding (16 + 16) + status dot (20) + gap (8 per column) + column widths.
        let columns_sum: f32 = self.visible.iter().copied().map(column_width).sum();
        let gaps = self.visible.len() as f32 * 8.0;
        px(32.0 + 20.0 + gaps + columns_sum)
    }

    pub(super) fn header(
        &self,
        owner: WeakEntity<RequestsView>,
        locale: Locale,
        cx: &App,
    ) -> AnyElement {
        let mut line = row()
            .id("dashboard-table-header")
            .h(px(30.))
            .w_full()
            .flex_none()
            .px_4()
            .gap_2()
            .text_size(crate::tokens::text::COMPACT)
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().list_head)
            .font_weight(FontWeight::MEDIUM)
            .text_color(cx.theme().muted_foreground)
            .child(div().w(px(20.)).flex_none());

        for &col in self.visible.iter() {
            let label = SharedString::from(column_label(col, locale));
            let drag_label = label.clone();
            let drop_owner = owner.clone();
            let mut cell = div()
                .id(("dashboard-col-header", col as usize))
                .h_full()
                .flex()
                .items_center()
                .rounded(px(4.))
                .cursor_grab()
                .whitespace_nowrap()
                .truncate()
                .hover(|s| s.text_color(cx.theme().foreground))
                .on_drag(DragColumn(col), move |_, _, _, cx| {
                    cx.stop_propagation();
                    cx.new(|_| DragColumnGhost {
                        label: drag_label.clone(),
                    })
                })
                .drag_over::<DragColumn>(move |style, _, _, cx| {
                    style
                        .bg(cx.theme().accent)
                        .border_l_2()
                        .border_color(cx.theme().primary)
                })
                .on_drop(move |drag: &DragColumn, _, cx| {
                    let _ = drop_owner.update(cx, |view, cx| view.move_column(drag.0, col, cx));
                })
                .child(label);
            cell = if col == DashboardColumn::Host {
                cell.flex_1().min_w(px(column_width(col)))
            } else {
                cell.w(px(column_width(col))).flex_none()
            };
            if column_right_aligned(col) {
                cell = cell.justify_end().text_right();
            } else if col == DashboardColumn::Protocol {
                cell = cell.justify_center();
            }
            line = line.child(cell);
        }

        let menu_owner = owner.clone();
        line.context_menu(move |menu, _, cx| {
            if let Some(view) = menu_owner.upgrade() {
                RequestsView::columns_menu(view, locale, menu, cx)
            } else {
                menu
            }
        })
        .into_any_element()
    }

    pub(super) fn request(
        &self,
        connection: &Connection,
        closed: bool,
        index: usize,
        selected: bool,
        observed_ms: i64,
        cx: &App,
    ) -> Stateful<Div> {
        let theme = cx.theme();
        let rejected = connection
            .chains
            .iter()
            .any(|chain| chain.eq_ignore_ascii_case("REJECT"));
        let status = if rejected {
            theme.danger
        } else if closed {
            theme.success
        } else {
            theme.warning
        };
        let status_cell = div()
            .w(px(20.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .child(div().size(px(7.)).rounded_full().bg(status));
        let row_bg = if selected {
            theme.list_active
        } else if !index.is_multiple_of(2) {
            theme.list_even
        } else {
            theme.transparent
        };
        let hover_bg = theme.list_hover;
        let mut inner = row()
            .h(px(32.))
            .w_full()
            .flex_none()
            .px_2()
            .gap_2()
            .text_size(crate::tokens::text::COMPACT)
            .rounded(px(6.))
            .bg(row_bg)
            .hover(move |row| if selected { row } else { row.bg(hover_bg) })
            .child(status_cell);

        for &col in self.visible.iter() {
            let mut cell = match col {
                DashboardColumn::Started => data_text(
                    connection
                        .started
                        .as_ref()
                        .map_or("—", |start| &start.local_time)
                        .to_owned(),
                    cx,
                )
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis(),
                DashboardColumn::Process => row()
                    .min_w_0()
                    .overflow_hidden()
                    .gap_1p5()
                    .child(process_icon(
                        &connection.process,
                        &connection.process_path,
                        px(18.),
                        cx,
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .whitespace_nowrap()
                            .truncate()
                            .child(connection.process.clone()),
                    ),
                DashboardColumn::Rule => row().min_w_0().overflow_hidden().child(
                    div()
                        .min_w_0()
                        .whitespace_nowrap()
                        .truncate()
                        .px_1p5()
                        .py(px(1.))
                        .rounded(px(4.))
                        .text_size(text::BADGE)
                        .bg(theme.muted.opacity(0.75))
                        .text_color(theme.muted_foreground)
                        .child(connection.rule.clone()),
                ),
                DashboardColumn::RulePayload => data_text(
                    if connection.rule_payload.is_empty() {
                        "—".into()
                    } else {
                        connection.rule_payload.clone()
                    },
                    cx,
                )
                .text_color(theme.muted_foreground)
                .whitespace_nowrap()
                .truncate(),
                DashboardColumn::Policy => div()
                    .text_color(theme.foreground)
                    .whitespace_nowrap()
                    .truncate()
                    .child(connection.chains.first().cloned().unwrap_or_default()),
                DashboardColumn::Outbound => {
                    let outbound = connection
                        .chains
                        .last()
                        .cloned()
                        .unwrap_or_else(|| "—".into());
                    div()
                        .text_color(theme.accent_foreground)
                        .whitespace_nowrap()
                        .truncate()
                        .child(outbound)
                }
                DashboardColumn::Upload => data_text(bytes(connection.upload), cx)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis(),
                DashboardColumn::Download => data_text(bytes(connection.download), cx)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis(),
                DashboardColumn::Total => data_text(
                    bytes(connection.upload.saturating_add(connection.download)),
                    cx,
                )
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis(),
                DashboardColumn::Elapsed => data_text(
                    connection
                        .duration_at(observed_ms)
                        .map_or_else(|| "—".into(), elapsed),
                    cx,
                )
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis(),
                DashboardColumn::Protocol => {
                    let protocol = connection.protocol();
                    let dark = theme.mode.is_dark();
                    let (bg, fg) = match protocol {
                        ConnectionProtocol::Https => (
                            theme.chart_4.opacity(if dark { 0.22 } else { 0.14 }),
                            theme.chart_4,
                        ),
                        ConnectionProtocol::Http => (
                            theme.chart_1.opacity(if dark { 0.22 } else { 0.14 }),
                            theme.chart_1,
                        ),
                        ConnectionProtocol::Quic => (
                            theme.chart_3.opacity(if dark { 0.22 } else { 0.14 }),
                            theme.chart_3,
                        ),
                        ConnectionProtocol::Dns => (
                            theme.success.opacity(if dark { 0.22 } else { 0.14 }),
                            theme.success,
                        ),
                        ConnectionProtocol::Udp => (
                            theme.chart_5.opacity(if dark { 0.22 } else { 0.14 }),
                            theme.chart_5,
                        ),
                        ConnectionProtocol::Tcp => (
                            theme.muted.opacity(if dark { 0.9 } else { 0.95 }),
                            theme.muted_foreground,
                        ),
                    };
                    row().justify_center().overflow_hidden().child(
                        div()
                            .w(px(48.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .whitespace_nowrap()
                            .py(px(1.))
                            .rounded(px(4.))
                            .text_size(text::BADGE)
                            .font_weight(FontWeight::SEMIBOLD)
                            .bg(bg)
                            .text_color(fg)
                            .child(protocol.label()),
                    )
                }
                DashboardColumn::Inbound => data_text(
                    if connection.inbound.is_empty() {
                        "—".into()
                    } else {
                        connection.inbound.clone()
                    },
                    cx,
                )
                .text_color(theme.muted_foreground)
                .whitespace_nowrap()
                .truncate(),
                DashboardColumn::DestinationIp => data_text(
                    connection
                        .destination_ip
                        .map_or_else(|| "—".into(), |ip| ip.to_string()),
                    cx,
                )
                .text_color(theme.muted_foreground)
                .whitespace_nowrap()
                .truncate(),
                DashboardColumn::Source => data_text(
                    connection
                        .source
                        .map_or_else(|| "—".into(), |addr| addr.to_string()),
                    cx,
                )
                .text_color(theme.muted_foreground)
                .whitespace_nowrap()
                .truncate(),
                DashboardColumn::Host => data_text(connection.address(), cx)
                    .min_w_0()
                    .whitespace_nowrap()
                    .truncate(),
            };
            cell = if col == DashboardColumn::Host {
                cell.flex_1().min_w(px(column_width(col)))
            } else {
                cell.w(px(column_width(col))).flex_none()
            };
            if column_right_aligned(col) {
                cell = cell.text_right();
            }
            inner = inner.child(cell);
        }

        div()
            .id(SharedString::from(connection.id.clone()))
            .w_full()
            .px_2()
            .py(px(1.))
            .bg(theme.colors.list)
            .child(inner)
    }
}

pub(super) fn with_connection_context_menu(
    item: Stateful<Div>,
    host: String,
    address: String,
    stores: AppStores,
    locale: Locale,
) -> impl IntoElement {
    item.context_menu(move |menu, _, _| {
        let clean_host = host
            .trim()
            .trim_start_matches('[')
            .split(']')
            .next()
            .unwrap_or("")
            .trim()
            .to_owned();
        let can_mitm = !clean_host.is_empty();
        let stores_mitm = stores.clone();
        let addr_copy = address.clone();
        menu.item(
            PopupMenuItem::new(t(locale, Text::AddHostToMitmCapture))
                .disabled(!can_mitm)
                .on_click(move |_, _, cx| {
                    let mut cfg = stores_mitm.capture.read(cx).0.config.clone();
                    let already = cfg
                        .mitm_hosts
                        .iter()
                        .any(|h| h.eq_ignore_ascii_case(&clean_host));
                    if !already {
                        cfg.mitm_hosts.push(clean_host.clone());
                    }
                    cfg.mitm_enabled = true;
                    cfg.enabled = true;
                    stores_mitm.update_capture_config(cfg, cx);
                    let msg = match locale {
                        Locale::ZhCn => {
                            format!("已将 {clean_host} 加入 MITM 白名单并开启抓包。")
                        }
                        Locale::En => {
                            format!("Added {clean_host} to MITM allowlist & enabled Capture.")
                        }
                    };
                    stores_mitm.push_success_toast(msg, cx);
                }),
        )
        .item(
            PopupMenuItem::new(t(locale, Text::CopyAddress)).on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(addr_copy.clone()));
            }),
        )
    })
}

pub(super) fn elapsed(duration: Duration) -> String {
    let seconds = duration.as_secs();
    if seconds < 60 {
        format!("{seconds}.{}s", duration.subsec_millis() / 100)
    } else if seconds < 3600 {
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    } else {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    }
}
