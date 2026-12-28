use gpui_kit::{Pixels, px};

/// Unified design tokens for Vela (calibrated around Midnight/Clean Primer palette
/// and crisp telemetry typography hierarchy).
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

/// Crisp telemetry typography scale (calibrated for GPUI `.SystemUIFont`).
///
/// Tighter, balanced hierarchy inspired by clean developer telemetry cards:
/// bold KPI numbers paired with subtle uppercase micro-labels and crisp `13px–13.5px`
/// table/control text.
pub mod text {
    use super::*;

    /// Hero KPI / throughput numbers (`Activity`, `History`).
    #[allow(dead_code)]
    pub const METRIC: Pixels = px(26.);
    /// Top-level page heading (`Activity`, `Capture`, `Policy`, ...).
    pub const PAGE_TITLE: Pixels = px(22.);
    /// Card and section titles.
    pub const SECTION: Pixels = px(15.5);
    /// Primary UI body, sidebar items, settings rows, standard buttons & inputs.
    pub const BODY: Pixels = px(14.);
    /// Dense table cells, KV rows, code viewer, tabs & toolbar controls.
    pub const COMPACT: Pixels = px(13.5);
    /// Uppercase card eyebrows, table column headers, sidebar group labels, subtle captions.
    pub const CAPTION: Pixels = px(12.5);
    /// Inline status, method, and protocol tags.
    pub const BADGE: Pixels = px(12.);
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
    /// Column header bar across all data tables.
    pub const TABLE_HEADER: Pixels = px(30.);
    /// Standard single-line data table row.
    pub const TABLE_ROW: Pixels = px(36.);
    /// Compact key-value inspector row.
    pub const KV_ROW: Pixels = px(30.);
    /// Settings preference row.
    pub const SETTING_ROW: Pixels = px(42.);
}
