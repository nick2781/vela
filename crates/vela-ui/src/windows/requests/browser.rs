use super::{
    Locale, RequestsView, Text, bytes, column, control, data_text, row, segment_control,
    segment_group, t,
};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Selectable, Sizable,
        button::{Button, ButtonVariants},
    },
    prelude::FluentBuilder as _,
    *,
};
use std::{sync::Arc, time::Duration};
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
    let mut tabs = segment_group(cx);
    for (index, (kind, label)) in [
        (Facet::Process, Text::Process),
        (Facet::Domain, Text::Domain),
    ]
    .into_iter()
    .enumerate()
    {
        let selected = facet == kind;
        tabs = tabs.child(
            Button::new(("request-facet", index))
                .small()
                .flex_1()
                .min_w_0()
                .text_size(px(13.5))
                .label(t(locale, label))
                .selected(selected)
                .custom(segment_control(cx, selected))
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
        IconName::ListFilter,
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
    column()
        .id("request-facets")
        .gap_1()
        .w(px(174.))
        .h_full()
        .flex_none()
        .p_2()
        .border_r_1()
        .border_color(cx.theme().sidebar_border)
        .bg(cx.theme().sidebar)
        .child(tabs)
        .child(all)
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
                                IconName::AppWindow
                            } else {
                                IconName::Globe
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
    icon: IconName,
    selected: bool,
    cx: &App,
) -> Button {
    Button::new(id)
        .small()
        .h(px(34.))
        .w_full()
        .overflow_hidden()
        .text_size(px(13.5))
        .icon(icon)
        .accessibility_label(label.clone())
        .label(label.clone())
        .tooltip(label)
        .custom(control(cx, selected, cx.theme().accent_foreground))
        .selected(selected)
        .child(div().flex_1())
        .child(
            data_text(count.to_string(), cx)
                .flex_none()
                .text_size(px(13.))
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
        self.grid(|text| div().child(t(locale, text)), cx)
            .text_size(px(13.))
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
        let status = if closed {
            theme.muted_foreground.opacity(0.6)
        } else {
            theme.success
        };
        let mut request = self.grid(
            |text| match text {
                Text::Started => data_text(
                    connection
                        .started
                        .as_ref()
                        .map_or("—", |start| &start.local_time)
                        .to_owned(),
                    cx,
                ),
                Text::Host => row()
                    .gap_1p5()
                    .child(div().size(px(5.)).rounded_full().bg(status).flex_none())
                    .child(data_text(connection.address(), cx).min_w_0().truncate()),
                Text::Process => div().child(connection.process.clone()),
                Text::Protocol => data_text(connection.network.to_uppercase(), cx),
                Text::Policy => div()
                    .text_color(theme.accent_foreground)
                    .child(connection.chains.first().cloned().unwrap_or_default()),
                Text::Rule => div().child(connection.rule.clone()),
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
        );
        if selected {
            request = request.bg(theme.accent).relative().child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(2.))
                    .bg(theme.primary),
            );
        } else if !index.is_multiple_of(2) {
            request = request.bg(theme.list_even);
        }
        request.id(SharedString::from(connection.id.clone()))
    }

    fn grid(self, cell: impl Fn(Text) -> Div, cx: &App) -> Div {
        row()
            .h(px(36.))
            .w_full()
            .flex_none()
            .px_2p5()
            .gap_2()
            .text_size(px(14.))
            .bg(cx.theme().colors.list)
            .child(cell(Text::Started).w(px(68.)).flex_none())
            .child(cell(Text::Host).flex_1().min_w_0().truncate())
            .when(self.process, |row| {
                row.child(cell(Text::Process).w(px(96.)).flex_none().truncate())
            })
            .when(self.protocol, |row| {
                row.child(cell(Text::Protocol).w(px(60.)).flex_none().truncate())
            })
            .when(self.policy, |row| {
                row.child(cell(Text::Policy).w(px(90.)).flex_none().truncate())
            })
            .when(self.rule, |row| {
                row.child(cell(Text::Rule).w(px(82.)).flex_none().truncate())
            })
            .when(self.traffic, |row| {
                row.child(cell(Text::Upload).w(px(78.)).flex_none().text_right())
            })
            .child(cell(Text::Download).w(px(78.)).flex_none().text_right())
            .child(cell(Text::Elapsed).w(px(62.)).flex_none().text_right())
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
