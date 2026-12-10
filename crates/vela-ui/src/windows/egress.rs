use super::{Locale, Text, column, data_text, error_text, muted, row, t};
use crate::stores::AppStores;
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme, Disableable, Sizable,
        button::{Button, ButtonVariants},
    },
    *,
};
use vela_domain::{AppCommand, EgressReport, LanProxy, ServiceStatus, VelaError};

pub(super) struct EgressView {
    stores: AppStores,
    pending: bool,
    result: Option<Result<EgressReport, VelaError>>,
    _subscription: Subscription,
}

impl EgressView {
    pub(super) fn new(stores: AppStores, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&stores.settings, |_, _, cx| cx.notify());
        Self {
            stores,
            pending: false,
            result: None,
            _subscription: subscription,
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
        let state = self.stores.settings.read(cx).snapshot.clone();
        let sharing = state.lan_proxy.is_some();
        let stores = self.stores.clone();
        let mut panel = column()
            .w_full()
            .gap_3()
            .flex_none()
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(14.5))
                            .child(t(locale, Text::Egress)),
                    )
                    .child(
                        row()
                            .flex_none()
                            .gap_2()
                            .child(
                                Button::new("lan-share")
                                    .small()
                                    .ghost()
                                    .icon(IconName::QrCode)
                                    .label(t(
                                        locale,
                                        if sharing {
                                            Text::LanStop
                                        } else {
                                            Text::LanStart
                                        },
                                    ))
                                    .disabled(state.busy || !state.connected)
                                    .on_click(move |_, _, cx| {
                                        stores.send(AppCommand::SetLanSharing(!sharing), cx)
                                    }),
                            )
                            .child(
                                Button::new("check-egress")
                                    .small()
                                    .icon(IconName::Radar)
                                    .label(t(
                                        locale,
                                        if self.pending {
                                            Text::Working
                                        } else {
                                            Text::CheckEgress
                                        },
                                    ))
                                    .disabled(self.pending || !state.connected)
                                    .on_click(cx.listener(|view, _, _, cx| view.check(cx))),
                            ),
                    ),
            )
            .child(
                muted(t(locale, Text::EgressHint), cx)
                    .w_full()
                    .text_size(px(12.5)),
            );
        if let Some(proxy) = &state.lan_proxy {
            panel = panel.child(
                lan_details(proxy, locale, cx)
                    .id("lan-details")
                    .test_support(),
            );
        }
        match &self.result {
            Some(Ok(report)) => {
                panel = panel.child(
                    report_result(report, locale, cx)
                        .id("egress-result")
                        .test_support(),
                )
            }
            Some(Err(error)) => panel = panel.child(error_text(error.to_string(), cx)),
            None => {}
        }
        panel
    }
}

fn lan_details(proxy: &LanProxy, locale: Locale, cx: &App) -> Div {
    let data = proxy.qr.clone();
    let side = px(((data.len() + 8) * 3) as f32);
    let code = canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            window.paint_quad(fill(bounds, rgb(0xffffff)));
            for (y, cells) in data.iter().enumerate() {
                for (x, dark) in cells.iter().enumerate() {
                    if *dark {
                        let origin = bounds.origin
                            + point(px(((x + 4) * 3) as f32), px(((y + 4) * 3) as f32));
                        window.paint_quad(fill(
                            Bounds::new(origin, size(px(3.), px(3.))),
                            rgb(0x141820),
                        ));
                    }
                }
            }
        },
    )
    .size(side);
    let url = proxy.url();
    row()
        .items_start()
        .p_3()
        .gap_3()
        .rounded(px(6.))
        .border_1()
        .border_color(cx.theme().border)
        .bg(cx.theme().group_box)
        .child(div().flex_none().child(code))
        .child(
            column()
                .gap_1()
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(t(locale, Text::Lan)),
                )
                .child(data_text(proxy.address.to_string(), cx))
                .child(
                    row()
                        .child(muted(t(locale, Text::LanCredentials), cx))
                        .child(
                            data_text(format!("{} / {}", LanProxy::USERNAME, proxy.password), cx)
                                .truncate(),
                        ),
                )
                .child(muted(t(locale, Text::LanHint), cx).text_size(px(12.5)))
                .child(
                    row().child(
                        Button::new("copy-lan-url")
                            .xsmall()
                            .ghost()
                            .icon(IconName::Copy)
                            .label(t(locale, Text::LanCopy))
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(url.clone()))
                            }),
                    ),
                ),
        )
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
                                row().child(data_text(ip.clone(), cx)).child(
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
                    .child(error_text(error.to_string(), cx)),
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
                .gap_1p5()
                .p_3()
                .min_w(px(140.))
                .flex_1()
                .rounded(px(6.))
                .border_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().group_box)
                .child(
                    div()
                        .text_size(px(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .child(check.service),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(color)
                        .child(t(locale, label)),
                )
                .child(
                    data_text(
                        check.http_status.map_or_else(
                            || "—".into(),
                            |status| format!("{status} · {} ms", check.elapsed_ms),
                        ),
                        cx,
                    )
                    .text_size(px(12.))
                    .text_color(cx.theme().muted_foreground),
                )
        }));
    content
        .child(checks)
        .child(muted(t(locale, Text::EgressHint), cx).text_size(px(12.5)))
}

fn fact(label: &str, value: String, cx: &App) -> Div {
    column()
        .gap_1()
        .flex_1()
        .child(muted(label.to_owned(), cx))
        .child(data_text(
            if value.is_empty() {
                "—".into()
            } else {
                value
            },
            cx,
        ))
}
