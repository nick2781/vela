use gpui_kit::{
    component::{
        ActiveTheme,
        button::ButtonCustomVariant,
        theme::{Theme, ThemeConfig},
    },
    *,
};
use std::rc::Rc;

pub fn install_appearance(cx: &mut App) {
    let mode = cx.window_appearance();
    Theme::update(cx, |theme| {
        theme.light_theme = Rc::new(configure((*theme.light_theme).clone(), false));
        theme.dark_theme = Rc::new(configure((*theme.dark_theme).clone(), true));
    });
    Theme::change(mode, None, cx);
}

fn configure(mut theme: ThemeConfig, dark: bool) -> ThemeConfig {
    let [
        surface,
        chrome,
        sidebar,
        muted,
        foreground,
        secondary,
        border,
        primary,
        tint,
        primary_text,
        chart_blue,
        chart_teal,
        success,
    ] = if dark {
        [
            "#1A202B", "#202736", "#181E29", "#232C3B", "#E8EDF7", "#A4B1C6", "#303B4D", "#5986FA",
            "#253B64", "#A8C3FF", "#709BFF", "#50D7BF", "#61D4A7",
        ]
    } else {
        [
            "#FFFFFF", "#F9FAFD", "#EBF0F7", "#F1F4F9", "#17263E", "#50627B", "#DCE4EF", "#2C5DD9",
            "#DFE9FF", "#1847AA", "#315FDA", "#087F77", "#16825E",
        ]
    };
    theme.font_size = Some(14.);
    theme.radius = Some(6);
    theme.radius_lg = Some(10);
    let colors = &mut theme.colors;
    colors.background = Some(surface.into());
    colors.foreground = Some(foreground.into());
    colors.border = Some(border.into());
    colors.input = Some(border.into());
    colors.muted = Some(muted.into());
    colors.muted_foreground = Some(secondary.into());
    colors.title_bar = Some(chrome.into());
    colors.title_bar_border = Some(border.into());
    colors.sidebar = Some(sidebar.into());
    colors.sidebar_border = Some(border.into());
    colors.sidebar_foreground = Some(secondary.into());
    colors.sidebar_accent = Some(tint.into());
    colors.sidebar_accent_foreground = Some(primary_text.into());
    colors.accent = Some(tint.into());
    colors.accent_foreground = Some(primary_text.into());
    colors.selection = Some(tint.into());
    colors.primary = Some(primary.into());
    colors.ring = Some(primary.into());
    colors.primary_foreground = Some("#FFFFFF".into());
    colors.info = Some(chart_blue.into());
    colors.success = Some(success.into());
    colors.chart_1 = Some(chart_blue.into());
    colors.chart_2 = Some(chart_teal.into());
    colors.list_head = Some(muted.into());
    colors.list_hover = Some(muted.into());
    colors.list_active = Some(tint.into());
    colors.list_active_border = Some(primary.into());
    colors.popover = Some(surface.into());
    colors.popover_foreground = Some(foreground.into());
    theme
}

pub(super) fn workspace(cx: &App) -> Hsla {
    if cx.theme().mode.is_dark() {
        rgb(0x131923).into()
    } else {
        rgb(0xf3f6fb).into()
    }
}

pub(super) fn control(cx: &App, selected: bool, color: Hsla) -> ButtonCustomVariant {
    let theme = cx.theme();
    ButtonCustomVariant::new(cx)
        .color(if selected { color } else { theme.transparent })
        .foreground(if selected {
            color
        } else {
            theme.muted_foreground
        })
        .hover_foreground(if selected { color } else { theme.foreground })
        .hover(if selected {
            color.opacity(0.19)
        } else {
            theme.muted
        })
        .active(if selected {
            color.opacity(0.25)
        } else {
            theme.accent
        })
}

pub(super) fn status_dot(connected: bool, cx: &App) -> Div {
    let color = if connected {
        cx.theme().success
    } else {
        cx.theme().muted_foreground
    };
    div()
        .size(px(16.))
        .rounded_full()
        .bg(color.opacity(0.13))
        .flex()
        .items_center()
        .justify_center()
        .child(div().size(px(6.)).rounded_full().bg(color))
}
