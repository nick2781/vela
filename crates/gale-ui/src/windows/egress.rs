use super::{Locale, Text, card, column, mono, muted, row, t};
use crate::stores::AppStores;
use gale_domain::{EgressReport, GaleError, ServiceStatus};
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
    },
    *,
};

pub(super) struct EgressView {
    stores: AppStores,
    pending: bool,
    result: Option<Result<EgressReport, GaleError>>,
}

impl EgressView {
    pub(super) fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        cx.observe(&stores.settings, |_, _, cx| cx.notify())
            .detach();
        Self {
            stores,
            pending: false,
            result: None,
        }
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.pending = true;
        self.result = None;
        cx.notify();
        let runtime = self.stores.runtime.clone();
        cx.spawn(async move |view, cx| {
            let result = runtime.check_egress().await;
            let _ = view.update(cx, |view, cx| {
                view.pending = false;
                view.result = Some(result);
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for EgressView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = self.stores.locale(cx);
        let mut panel = card(cx).p_3().gap_2().flex_none().child(
            row()
                .justify_between()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_sm()
                        .child(t(locale, Text::Egress)),
                )
                .child(
                    Button::new("check-egress")
                        .small()
                        .icon(IconName::Globe)
                        .label(t(
                            locale,
                            if self.pending {
                                Text::Working
                            } else {
                                Text::CheckEgress
                            },
                        ))
                        .disabled(self.pending || !self.stores.settings.read(cx).snapshot.connected)
                        .on_click(cx.listener(|view, _, _, cx| view.check(cx))),
                ),
        );
        match &self.result {
            Some(Ok(report)) => {
                panel = panel.child(
                    report_result(report, locale, cx)
                        .id("egress-result")
                        .test_support(),
                )
            }
            Some(Err(error)) => panel = panel.child(muted(error.to_string(), cx)),
            None => {}
        }
        panel
    }
}

fn report_result(report: &EgressReport, locale: Locale, cx: &App) -> Div {
    let mut content = column().gap_2();
    match &report.address {
        Ok(address) => {
            let ip = address.ip.to_string();
            let network = address.asn.map_or_else(
                || address.network.clone(),
                |asn| format!("AS{asn} {}", address.network),
            );
            content = content.child(
                row()
                    .items_start()
                    .gap_3()
                    .flex_wrap()
                    .child(
                        column()
                            .gap_1()
                            .flex_1()
                            .child(muted(t(locale, Text::ExitAddress), cx))
                            .child(
                                row().child(mono(ip.clone(), cx)).child(
                                    Button::new("copy-exit-ip")
                                        .xsmall()
                                        .ghost()
                                        .icon(IconName::Copy)
                                        .accessibility_label(t(locale, Text::CopyAddress))
                                        .on_click(move |_, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                ip.clone(),
                                            ))
                                        }),
                                ),
                            ),
                    )
                    .child(fact(
                        t(locale, Text::ExitLocation),
                        address.location.clone(),
                        cx,
                    ))
                    .child(fact(
                        t(locale, Text::ExitNetwork),
                        network.trim().into(),
                        cx,
                    )),
            );
        }
        Err(error) => {
            content = content.child(
                row()
                    .child(muted(t(locale, Text::ExitAddress), cx))
                    .child(muted(error.to_string(), cx)),
            )
        }
    }
    let checks = row()
        .items_stretch()
        .gap_2()
        .flex_wrap()
        .children(report.checks.iter().map(|check| {
            let (label, color) = match check.status {
                ServiceStatus::Reachable => (Text::ServiceReachable, cx.theme().success),
                ServiceStatus::LoginRequired => (Text::ServiceLogin, cx.theme().accent_foreground),
                ServiceStatus::Restricted => (Text::ServiceRestricted, cx.theme().danger),
                ServiceStatus::Unconfirmed => (Text::ServiceUnknown, cx.theme().warning),
                ServiceStatus::Unreachable => {
                    (Text::ServiceUnreachable, cx.theme().muted_foreground)
                }
            };
            column()
                .gap_1()
                .p_2()
                .min_w(px(130.))
                .flex_1()
                .rounded(px(6.))
                .bg(cx.theme().muted)
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(check.service),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(color)
                        .child(t(locale, label)),
                )
                .child(
                    mono(
                        check.http_status.map_or_else(
                            || "—".into(),
                            |status| format!("{status} · {} ms", check.elapsed_ms),
                        ),
                        cx,
                    )
                    .text_size(px(10.))
                    .text_color(cx.theme().muted_foreground),
                )
        }));
    content
        .child(checks)
        .child(muted(t(locale, Text::EgressHint), cx).text_size(px(11.)))
}

fn fact(label: &str, value: String, cx: &App) -> Div {
    column()
        .gap_1()
        .flex_1()
        .child(muted(label.to_owned(), cx))
        .child(mono(
            if value.is_empty() {
                "—".into()
            } else {
                value
            },
            cx,
        ))
}
