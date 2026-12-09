use super::{super::process_icon, Locale, RequestsView, Text, bytes, column, data_text, row, t};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Icon, Selectable, Sizable,
        button::{Button, ButtonCustomVariant, ButtonVariants},
    },
    prelude::FluentBuilder as _,
    *,
};
use std::{collections::HashMap, sync::Arc, time::Duration};
use vela_domain::{Connection, ConnectionFacet, ConnectionRow, ConnectionSnapshot};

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
}

impl Facet {
    fn entries(self, snapshot: &ConnectionSnapshot) -> &[ConnectionFacet] {
        match self {
            Self::Process => &snapshot.processes,
            Self::Domain => &snapshot.domains,
        }
    }

    pub(super) fn key(self, connection: &Connection) -> &str {
        match self {
            Self::Process => &connection.process,
            Self::Domain => &connection.host,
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
    let mut tabs = row()
        .w_full()
        .gap_0()
        .p(px(2.))
        .rounded(px(7.))
        .bg(theme.tab_bar_segmented);
    for (index, (kind, label)) in [
        (Facet::Process, Text::Process),
        (Facet::Domain, Text::Domain),
    ]
    .into_iter()
    .enumerate()
    {
        let selected = facet == kind;
        let variant = if selected {
            // Keep active == color so `.selected(true)` renders bright Apple Blue instead of pressed navy.
            ButtonCustomVariant::new(cx)
                .color(theme.primary)
                .foreground(theme.primary_foreground)
                .hover(theme.primary)
                .hover_foreground(theme.primary_foreground)
                .active(theme.primary)
        } else {
            ButtonCustomVariant::new(cx)
                .color(theme.transparent)
                .foreground(theme.foreground.opacity(0.86))
                .hover(theme.foreground.opacity(0.06))
                .hover_foreground(theme.foreground)
                .active(theme.foreground.opacity(0.10))
        };
        tabs = tabs.child(
            Button::new(("request-facet", index))
                .small()
                .h(px(24.))
                .flex_1()
                .min_w_0()
                .rounded(px(5.5))
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .label(t(locale, label))
                .selected(selected)
                .custom(variant)
                .when(selected, |button| button.shadow_xs())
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
            .text_size(px(11.5))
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
                if facet == Facet::Process {
                    Text::Process
                } else {
                    Text::Domain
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
                            let icon = if facet == Facet::Process {
                                let path =
                                    process_paths.get(&name).map(String::as_str).unwrap_or("");
                                process_icon(&name, path, px(21.), cx)
                            } else {
                                Icon::new(IconName::Globe)
                                    .size(px(16.))
                                    .text_color(cx.theme().muted_foreground)
                                    .flex_none()
                                    .into_any_element()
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
        .text_size(px(13.5))
        .accessibility_label(label.clone())
        .tooltip(label.clone())
        .custom(super::sidebar_control(cx, selected))
        .selected(selected)
        .child(
            row().flex_1().min_w_0().gap_2().child(icon).child(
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
                .flex_none()
                .text_size(px(12.5))
                .text_color(cx.theme().muted_foreground),
        )
}

#[derive(Clone, Copy)]
pub(super) struct DetailedColumns {
    process: bool,
    protocol: bool,
    policy: bool,
    traffic: bool,
    rule: bool,
}

impl DetailedColumns {
    pub(super) fn new(width: Pixels) -> Self {
        Self {
            process: width >= px(390.),
            protocol: width >= px(465.),
            policy: width >= px(545.),
            traffic: width >= px(620.),
            rule: width >= px(760.),
        }
    }

    pub(super) fn header(self, locale: Locale, cx: &App) -> Div {
        self.grid(
            div().w(px(20.)).flex_none(),
            |text| div().child(t(locale, text)),
            cx,
        )
        .h(px(30.))
        .px_4()
        .text_size(px(12.))
        .border_b_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().list_head)
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().muted_foreground)
    }

    pub(super) fn request(
        self,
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
        let inner = self
            .grid(
                status_cell,
                |text| match text {
                    Text::Started => data_text(
                        connection
                            .started
                            .as_ref()
                            .map_or("—", |start| &start.local_time)
                            .to_owned(),
                        cx,
                    ),
                    Text::Process => row()
                        .min_w_0()
                        .gap_1p5()
                        .child(process_icon(
                            &connection.process,
                            &connection.process_path,
                            px(18.),
                            cx,
                        ))
                        .child(div().min_w_0().truncate().child(connection.process.clone())),
                    Text::Host => data_text(connection.address(), cx).min_w_0().truncate(),
                    Text::Protocol => row().child(
                        div()
                            .px_1p5()
                            .py(px(1.))
                            .rounded(px(4.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .bg(theme.warning.opacity(if theme.mode.is_dark() {
                                0.88
                            } else {
                                0.92
                            }))
                            .text_color(theme.warning_foreground)
                            .child(connection.network.to_uppercase()),
                    ),
                    Text::Policy => div()
                        .text_color(theme.foreground)
                        .child(connection.chains.first().cloned().unwrap_or_default()),
                    Text::Rule => row().min_w_0().child(
                        div()
                            .min_w_0()
                            .truncate()
                            .px_1p5()
                            .py(px(1.))
                            .rounded(px(4.))
                            .text_size(px(11.5))
                            .bg(theme.muted.opacity(0.75))
                            .text_color(theme.muted_foreground)
                            .child(connection.rule.clone()),
                    ),
                    Text::Download => data_text(bytes(connection.download), cx),
                    Text::Upload => data_text(bytes(connection.upload), cx),
                    Text::Elapsed => data_text(
                        connection
                            .duration_at(observed_ms)
                            .map_or_else(|| "—".into(), elapsed),
                        cx,
                    ),
                    _ => div(),
                },
                cx,
            )
            .h(px(32.))
            .rounded(px(6.))
            .bg(row_bg)
            .hover(move |row| if selected { row } else { row.bg(hover_bg) });
        div()
            .id(SharedString::from(connection.id.clone()))
            .w_full()
            .px_2()
            .py(px(1.))
            .bg(theme.colors.list)
            .child(inner)
    }

    fn grid(self, status_cell: Div, cell: impl Fn(Text) -> Div, _cx: &App) -> Div {
        row()
            .h(px(32.))
            .w_full()
            .flex_none()
            .px_2()
            .gap_2()
            .text_size(px(13.5))
            .child(status_cell)
            .child(cell(Text::Started).w(px(66.)).flex_none())
            .when(self.process, |row| {
                row.child(cell(Text::Process).w(px(118.)).flex_none().truncate())
            })
            .when(self.rule, |row| {
                row.child(cell(Text::Rule).w(px(86.)).flex_none().truncate())
            })
            .when(self.policy, |row| {
                row.child(cell(Text::Policy).w(px(86.)).flex_none().truncate())
            })
            .when(self.traffic, |row| {
                row.child(cell(Text::Upload).w(px(72.)).flex_none().text_right())
            })
            .child(cell(Text::Download).w(px(72.)).flex_none().text_right())
            .child(cell(Text::Elapsed).w(px(56.)).flex_none().text_right())
            .when(self.protocol, |row| {
                row.child(cell(Text::Protocol).w(px(56.)).flex_none())
            })
            .child(cell(Text::Host).flex_1().min_w_0().truncate())
    }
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
