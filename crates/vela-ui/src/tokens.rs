use crate::i18n::Locale;
use gpui_kit::{Pixels, px};

/// Unified design tokens for Vela (calibrated around Midnight/Clean Primer palette
/// and bilingual SF Pro + PingFang SC optical typography parity).
///
/// Concentric corner-radius hierarchy (`outer = inner + padding`):
/// - `CARD`    (`10px`): Top-level surface cards, split containers, dialogs
/// - `PANEL`   (` 8px`): Nested panels, tables, code viewers, segmented tracks, sidebar rows
/// - `CONTROL` (` 6px`): Buttons, inputs, active segments, inline chips, banners
/// - `BADGE`   (` 5px`): Compact inline tags (method, status, protocol, mode)
pub mod radius {
    use super::*;

    pub const CARD: Pixels = px(10.);
    pub const PANEL: Pixels = px(8.);
    pub const CONTROL: Pixels = px(6.);
    pub const BADGE: Pixels = px(5.);
}

/// Canonical typography token scale (calibrated for GPUI `.SystemUIFont` on macOS Retina).
///
/// Chinese hanzi (`PingFang SC`) fill ~92% of the em-square compared to ~53% x-height for Latin
/// (`SF Pro`), so the baseline scale sits one step tighter than web defaults (`13.5px` body,
/// `12px` toolbar/caption, `11.5px` badges), and [`typography`] applies a subtle `-0.5px` CJK
/// optical balance on prose/control tiers while keeping numeric KPIs identical and CJK badges at
/// or above `11.5px` for crisp stroke legibility.
pub mod text {
    use super::*;

    /// Hero KPI / large summary numbers (`Activity`, `History`, `Telemetry`).
    pub const METRIC: Pixels = px(24.);
    /// Top-level page heading (`Overview`, `Capture`, `Policy`, ...).
    pub const PAGE_TITLE: Pixels = px(20.);
    /// Inline live throughput / prominent metric figures (`1.73 MiB/s`, `2.56 GiB`).
    pub const KPI: Pixels = px(17.);
    /// Card and section titles.
    pub const SECTION: Pixels = px(14.5);
    /// Primary UI body, sidebar navigation items, settings row titles.
    pub const BODY: Pixels = px(13.5);
    /// Dense table cells, KV rows, code viewer, tabs & primary inline controls.
    pub const COMPACT: Pixels = px(12.5);
    /// Header toolbar pills, profile selector, secondary descriptions & captions.
    pub const CAPTION: Pixels = px(12.);
    /// Inline status, method, protocol tags, map labels, route legend & sidebar eyebrows.
    pub const BADGE: Pixels = px(11.5);
    /// Tiny all-caps inline role chips (`DIRECT` / `RULE` / `RELAY` / `GLOBAL`).
    pub const MICRO: Pixels = px(9.5);
}

/// Locale-calibrated typography scale balancing Latin (`SF Pro`) and CJK (`PingFang SC`) optical
/// weight so Chinese and English layouts feel identically proportioned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeScale {
    pub metric: Pixels,
    pub page_title: Pixels,
    pub kpi: Pixels,
    pub section: Pixels,
    pub body: Pixels,
    pub compact: Pixels,
    pub caption: Pixels,
    pub badge: Pixels,
    pub micro: Pixels,
}

pub fn typography(locale: Locale) -> TypeScale {
    match locale {
        Locale::ZhCn => TypeScale {
            metric: text::METRIC,
            page_title: px(20.),
            kpi: text::KPI,
            section: px(14.5),
            body: px(13.),
            compact: px(12.5),
            caption: px(11.5),
            badge: px(11.5),
            micro: text::MICRO,
        },
        Locale::En => TypeScale {
            metric: text::METRIC,
            page_title: px(20.5),
            kpi: text::KPI,
            section: px(15.),
            body: px(13.5),
            compact: px(13.),
            caption: px(12.),
            badge: px(11.5),
            micro: text::MICRO,
        },
    }
}

/// Consistent component heights matched to the typography scale.
pub mod height {
    use super::*;

    /// Sidebar navigation item.
    pub const NAV_ITEM: Pixels = px(34.);
    /// Header and toolbar primary controls.
    pub const CONTROL_MD: Pixels = px(32.);
    /// Segmented tab items, compact buttons, filter pills.
    pub const CONTROL_SM: Pixels = px(29.);
    /// Header toolbar compact pill buttons (`Rule`, `System Proxy`, `TUN`, `Capture`).
    pub const TOOLBAR_PILL: Pixels = px(26.);
    /// Column header bar across all data tables.
    pub const TABLE_HEADER: Pixels = px(30.);
    /// Standard single-line data table row.
    pub const TABLE_ROW: Pixels = px(36.);
    /// Compact key-value inspector row.
    pub const KV_ROW: Pixels = px(30.);
    /// Settings preference row.
    pub const SETTING_ROW: Pixels = px(42.);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn bilingual_type_scale_is_monotonic_and_optically_balanced() {
        let en = typography(Locale::En);
        let zh = typography(Locale::ZhCn);
        for scale in [en, zh] {
            assert!(scale.metric > scale.page_title);
            assert!(scale.page_title > scale.kpi);
            assert!(scale.kpi > scale.section);
            assert!(scale.section > scale.body);
            assert!(scale.body > scale.compact);
            assert!(scale.compact > scale.caption);
            assert!(scale.caption >= scale.badge);
            assert!(scale.badge > scale.micro);
            // Toolbar caption must always stay strictly smaller than sidebar body.
            assert!(scale.caption < scale.body);
            // CJK badge floor stays >= 11.5px for Retina stroke legibility.
            assert!(scale.badge >= px(11.5));
        }
        // CJK optical compensation keeps PingFang SC visually matched with SF Pro.
        assert!(zh.body < en.body);
        assert!(zh.caption < en.caption);
    }
}
