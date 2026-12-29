use crate::{
    i18n::{Locale, Text, t},
    tokens::typography,
};
use gpui_kit::{component::ActiveTheme, *};
use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};
use vela_domain::{
    ConnectionSnapshot, EgressReport, NodeExitGeo, NodeGeoSnapshot, OutboundMode, ProxyGroup,
    ProxyNode, ProxySnapshot, VelaError,
};

/// Standard Natural Earth 110m land mask rasterized in Tom Patterson's Natural Earth projection
/// (`lon ∈ [-172°, 178°]`, `lat ∈ [-56°, 78°]`, Antarctica excluded) into a `160 × 69` dot grid.
const DOT_MAP_COLS: usize = 160;
const DOT_MAP_ROWS: usize = 69;
const NE_X_MIN: f32 = -2.61381;
const NE_X_MAX: f32 = 2.70499;
const NE_Y_BOT: f32 = -0.979539;
const NE_Y_TOP: f32 = 1.31148;
const DOT_MAP_BITS: &[u8] = &[
    0x00, 0x00, 0x00, 0x00, 0x01, 0x91, 0xBC, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x08, 0x01, 0x80, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x01, 0x80, 0x0F, 0xFF, 0x00, 0x00, 0x00,
    0x40, 0x1F, 0xE0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0F, 0xEE, 0xF8, 0x0F,
    0xFE, 0x00, 0x00, 0x00, 0x82, 0xFF, 0xFF, 0xC7, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0xFC,
    0x7B, 0xFE, 0x4E, 0x0F, 0xFE, 0x00, 0x07, 0xC0, 0x13, 0xFF, 0xFF, 0xFF, 0xFC, 0x70, 0x00, 0x00,
    0x00, 0x01, 0x87, 0xFF, 0xFF, 0xFF, 0xD7, 0x0F, 0xE0, 0x00, 0x0F, 0xFA, 0xFF, 0x7F, 0xFF, 0xFF,
    0xFF, 0xFC, 0x00, 0x00, 0x00, 0x01, 0x9F, 0xFF, 0xFF, 0xFF, 0x1F, 0x0F, 0x83, 0xC0, 0x1E, 0xE7,
    0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFE, 0x00, 0x00, 0x00, 0x00, 0x9F, 0xFF, 0xFF, 0xFD, 0x0E, 0x0F,
    0x00, 0x00, 0x7F, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00, 0x7F, 0xFF,
    0xFF, 0xF0, 0x30, 0x0E, 0x00, 0x00, 0xF9, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xBE, 0x00, 0x00,
    0x00, 0x00, 0x38, 0x3F, 0xFF, 0xE0, 0x7A, 0x00, 0x00, 0x00, 0x5D, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    0xF0, 0x90, 0x00, 0x00, 0x00, 0x00, 0x30, 0x0F, 0xFF, 0xF8, 0x7E, 0x00, 0x00, 0x0C, 0x39, 0xFF,
    0xFF, 0xFF, 0xFF, 0xFF, 0xF0, 0x38, 0x00, 0x00, 0x00, 0x01, 0x00, 0x0F, 0xFF, 0xFE, 0xFF, 0x00,
    0x00, 0x1C, 0x23, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xE0, 0x18, 0x00, 0x00, 0x00, 0x00, 0x00, 0x2F,
    0xFF, 0xFC, 0xFF, 0x80, 0x00, 0x16, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFE, 0x08, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x0F, 0xFF, 0xFF, 0xFE, 0x80, 0x00, 0x07, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    0xFF, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0F, 0xFF, 0xFF, 0xF9, 0x80, 0x00, 0x03, 0xFF, 0xFF,
    0xFF, 0xFF, 0xFF, 0xFF, 0xFE, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0F, 0xFF, 0xFF, 0xF0, 0x00,
    0x00, 0x07, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFE, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0F,
    0xFF, 0xFF, 0xFC, 0x00, 0x00, 0x03, 0xFF, 0xEF, 0xCF, 0xFF, 0xFF, 0xFF, 0xFE, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x1F, 0xFF, 0xFF, 0xC0, 0x00, 0x00, 0x1F, 0xD7, 0xC1, 0xCF, 0xFF, 0xFF, 0xFF,
    0xFE, 0x60, 0x00, 0x00, 0x00, 0x00, 0x00, 0x3F, 0xFF, 0xFF, 0x80, 0x00, 0x00, 0x1F, 0x2D, 0xEC,
    0xE7, 0xFF, 0xFF, 0xFF, 0xF8, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00, 0x3F, 0xFF, 0xFE, 0x00, 0x00,
    0x00, 0x1E, 0x25, 0x3F, 0xF7, 0xFF, 0xFF, 0xFF, 0xB8, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00, 0x3F,
    0xFF, 0xFC, 0x00, 0x00, 0x00, 0x1C, 0x08, 0xBF, 0xF7, 0xFF, 0xFF, 0xFF, 0xAC, 0x20, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x3F, 0xFF, 0xFC, 0x00, 0x00, 0x00, 0x0B, 0xE0, 0x03, 0xFF, 0xFF, 0xFF, 0xFF,
    0xC4, 0x60, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F, 0xFF, 0xF8, 0x00, 0x00, 0x00, 0x1F, 0xE0, 0x03,
    0xFF, 0xFF, 0xFF, 0xFF, 0xE1, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0F, 0xFF, 0xF0, 0x00, 0x00,
    0x00, 0x3F, 0xF9, 0x83, 0xFF, 0xFF, 0xFF, 0xFF, 0xF1, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0F,
    0xFF, 0x60, 0x00, 0x00, 0x00, 0x3F, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xF0, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x0F, 0xF0, 0x20, 0x00, 0x00, 0x00, 0x7F, 0xFF, 0xFF, 0xF7, 0xFF, 0xFF, 0xFF,
    0xF0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0xF0, 0x28, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFD,
    0xF8, 0xFF, 0xFF, 0xFF, 0xF0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0xE0, 0x00, 0x00, 0x00,
    0x00, 0xFF, 0xFF, 0xFD, 0xFD, 0x0F, 0xFF, 0xFF, 0xE8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
    0xE0, 0x60, 0x00, 0x00, 0x01, 0xFF, 0xFF, 0xFE, 0xFF, 0x87, 0xFF, 0xFF, 0xC8, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x01, 0xE3, 0x18, 0x00, 0x00, 0x01, 0xFF, 0xFF, 0xFE, 0xFF, 0x81, 0xFC, 0xFE,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xF6, 0x03, 0x00, 0x00, 0x01, 0xFF, 0xFF, 0xFF,
    0x7F, 0x01, 0xF8, 0x7D, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x00,
    0x01, 0xFF, 0xFF, 0xFF, 0x3F, 0x00, 0xF0, 0x7E, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x0F, 0x80, 0x00, 0x00, 0x01, 0xFF, 0xFF, 0xFF, 0xBC, 0x00, 0xE0, 0x1F, 0x04, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x03, 0x80, 0x00, 0x00, 0x01, 0xFF, 0xFF, 0xFF, 0xE0, 0x00, 0xE0, 0x1F,
    0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x87, 0x00, 0x00, 0x01, 0xFF, 0xFF, 0xFF,
    0xCC, 0x00, 0x60, 0x17, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xAF, 0xE0, 0x00,
    0x00, 0xFF, 0xFF, 0xFF, 0xFC, 0x00, 0x70, 0x12, 0x0A, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x1F, 0xF0, 0x00, 0x00, 0x7F, 0xFF, 0xFF, 0xF8, 0x00, 0x10, 0x08, 0x03, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x1F, 0xFC, 0x00, 0x00, 0x3E, 0x7F, 0xFF, 0xF8, 0x00, 0x00, 0x0C,
    0x18, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F, 0xFE, 0x00, 0x00, 0x00, 0x1F, 0xFF,
    0xF0, 0x00, 0x00, 0x14, 0x30, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F, 0xFF, 0x00,
    0x00, 0x00, 0x1F, 0xFF, 0xF0, 0x00, 0x00, 0x1C, 0x78, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x3F, 0xFF, 0x00, 0x00, 0x00, 0x1F, 0xFF, 0xC0, 0x00, 0x00, 0x0C, 0xF4, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x3F, 0xFF, 0xC0, 0x00, 0x00, 0x1F, 0xFF, 0xC0, 0x00, 0x00, 0x06,
    0x74, 0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x3F, 0xFF, 0xF8, 0x00, 0x00, 0x1F, 0xFF,
    0x80, 0x00, 0x00, 0x06, 0x16, 0x1F, 0x88, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x3F, 0xFF, 0xFE,
    0x00, 0x00, 0x0F, 0xFF, 0x00, 0x00, 0x00, 0x02, 0x00, 0x07, 0xF4, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x3F, 0xFF, 0xFE, 0x00, 0x00, 0x0F, 0xFF, 0x80, 0x00, 0x00, 0x01, 0xC0, 0x07, 0xC0, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x1F, 0xFF, 0xFE, 0x00, 0x00, 0x07, 0xFF, 0x80, 0x00, 0x00, 0x00,
    0x01, 0x00, 0x61, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F, 0xFF, 0xFC, 0x00, 0x00, 0x07, 0xFF,
    0x80, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0F, 0xFF, 0xF8,
    0x00, 0x00, 0x0F, 0xFF, 0x80, 0x00, 0x00, 0x00, 0x00, 0x39, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x0F, 0xFF, 0xF8, 0x00, 0x00, 0x0F, 0xFF, 0x88, 0x00, 0x00, 0x00, 0x01, 0xF1, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0xFF, 0xF8, 0x00, 0x00, 0x0F, 0xFF, 0x38, 0x00, 0x00, 0x00,
    0x03, 0xFB, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0xFF, 0xF8, 0x00, 0x00, 0x0F, 0xFE,
    0x38, 0x00, 0x00, 0x00, 0x07, 0xFF, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0xFF, 0xF8,
    0x00, 0x00, 0x07, 0xFC, 0x30, 0x00, 0x00, 0x00, 0x1F, 0xFF, 0x80, 0x80, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x01, 0xFF, 0xF0, 0x00, 0x00, 0x07, 0xFE, 0x30, 0x00, 0x00, 0x00, 0x7F, 0xFF, 0xC0, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0xFF, 0xC0, 0x00, 0x00, 0x07, 0xFC, 0x30, 0x00, 0x00, 0x00,
    0x7F, 0xFF, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0xFF, 0x80, 0x00, 0x00, 0x07, 0xF8,
    0x00, 0x00, 0x00, 0x00, 0x7F, 0xFF, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0xFF, 0x80,
    0x00, 0x00, 0x03, 0xF8, 0x00, 0x00, 0x00, 0x00, 0x7F, 0xFF, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x01, 0xFF, 0x80, 0x00, 0x00, 0x03, 0xF0, 0x00, 0x00, 0x00, 0x00, 0x7F, 0xFF, 0xC0, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0xFF, 0x00, 0x00, 0x00, 0x01, 0xE0, 0x00, 0x00, 0x00, 0x00,
    0x7E, 0xFF, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xFF, 0x00, 0x00, 0x00, 0x01, 0xC0,
    0x00, 0x00, 0x00, 0x00, 0xF0, 0x7F, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0xFC, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x3E, 0x00, 0x40, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x01, 0xFC, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x3E, 0x00, 0x60,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xF0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xE0, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xF0, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0xE0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xF0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xF0, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x60, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x70, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00,
];

#[inline]
fn dot_map_is_land(row: usize, col: usize) -> bool {
    let idx = row * DOT_MAP_COLS + col;
    let byte = DOT_MAP_BITS[idx >> 3];
    ((byte >> (7 - (idx & 7))) & 1) != 0
}

/// Natural Earth forward projection `(lon_deg, lat_deg) -> normalized (u, v) in [0..1] × [0..1]`.
fn project_natural_earth(lon_deg: f32, lat_deg: f32) -> (f32, f32) {
    let lam = lon_deg.to_radians();
    let phi = lat_deg.to_radians();
    let phi2 = phi * phi;
    let phi4 = phi2 * phi2;
    let x = lam
        * (0.8707 - 0.131_979 * phi2 - 0.013_791 * phi4
            + phi4 * phi2 * (0.003_971 * phi4 - 0.001_529 * phi4 * phi2));
    let y = phi
        * (1.007_226
            + phi2 * (0.015_085 + phi4 * (-0.044_475 + 0.028_874 * phi2 - 0.005_916 * phi4)));
    let u = ((x - NE_X_MIN) / (NE_X_MAX - NE_X_MIN)).clamp(0.0, 1.0);
    let v = ((NE_Y_TOP - y) / (NE_Y_TOP - NE_Y_BOT)).clamp(0.0, 1.0);
    (u, v)
}

#[derive(Clone, Debug)]
pub(super) struct ActiveExitInfo {
    pub primary_group: Option<String>,
    pub leaf_node: Option<String>,
    pub delay_ms: Option<u32>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub flag: String,
    #[cfg_attr(not(test), allow(dead_code))]
    pub location_label: String,
    pub ip: Option<String>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub coord: Option<(f32, f32)>,
    pub is_direct: bool,
}

#[derive(Clone, Debug)]
pub(super) struct RouteHop {
    pub code: String,
    pub flag: String,
    pub label: String,
    pub ip: String,
    pub coord: (f32, f32),
    pub delay_ms: Option<u32>,
}

#[derive(Clone, Debug)]
pub(super) struct GeoRoute {
    pub policy: String,
    pub hops: Vec<RouteHop>,
    pub connections: usize,
    pub is_primary: bool,
    pub color_idx: usize,
}

#[derive(Clone, Debug)]
pub(super) struct MapTopology {
    pub mode: OutboundMode,
    pub origin_label: String,
    pub origin_coord: Option<(f32, f32)>,
    pub routes: Vec<GeoRoute>,
    pub is_direct_only: bool,
    pub direct_label: String,
    pub probing: bool,
}

fn geo_to_hop(geo: &NodeExitGeo, delay_ms: Option<u32>) -> RouteHop {
    let code = {
        let cc = geo.country_code.trim().to_ascii_uppercase();
        if cc.is_empty() { geo.ip.clone() } else { cc }
    };
    let flag = {
        let f = geo.flag_emoji();
        if f.is_empty() { "🌐".into() } else { f }
    };
    RouteHop {
        code,
        flag,
        label: geo.place_label(),
        ip: geo.ip.clone(),
        coord: (geo.longitude, geo.latitude),
        delay_ms,
    }
}

fn find_proxy_node<'a>(proxies: &'a ProxySnapshot, name: &str) -> Option<&'a ProxyNode> {
    proxies
        .groups
        .iter()
        .flat_map(|g| g.nodes.iter())
        .find(|n| n.name == name)
}

fn lookup_node_delay(proxies: &ProxySnapshot, name: &str) -> Option<u32> {
    find_proxy_node(proxies, name).and_then(|n| n.delay_ms)
}

/// Expands a proxy/group name into an ordered list of leaf proxy node names, handling:
/// - `Relay` groups (all nodes in order `[B, Exit]`)
/// - `dialer-proxy` chains (upstream transit prepended before landing node `[B, Exit]`)
/// - nested `Selector` / `URLTest` / `Fallback` groups
fn expand_proxy_target(
    proxies: &ProxySnapshot,
    target: &str,
    visited: &mut HashSet<String>,
    out: &mut Vec<String>,
) {
    let trimmed = target.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("direct")
        || trimmed.eq_ignore_ascii_case("reject")
        || !visited.insert(trimmed.to_owned())
    {
        return;
    }

    if let Some(group) = proxies.groups.iter().find(|g| g.name == trimmed) {
        if group.kind.eq_ignore_ascii_case("relay") {
            for node in &group.nodes {
                expand_proxy_target(proxies, &node.name, visited, out);
            }
            return;
        }
        if !group.selected.trim().is_empty() {
            expand_proxy_target(proxies, &group.selected, visited, out);
            return;
        }
    }

    if let Some(node) = find_proxy_node(proxies, trimmed)
        && let Some(dialer) = node.dialer_proxy.as_deref()
    {
        expand_proxy_target(proxies, dialer, visited, out);
    }

    out.push(trimmed.to_owned());
}

fn nodes_to_geo_hops(
    proxies: &ProxySnapshot,
    node_names: &[String],
    node_geo: &NodeGeoSnapshot,
) -> Vec<RouteHop> {
    let mut hops: Vec<RouteHop> = Vec::new();
    for name in node_names {
        let Some(geo) = node_geo.nodes.get(name) else {
            continue;
        };
        let delay = lookup_node_delay(proxies, name);
        if let Some(last) = hops.last_mut()
            && last.ip == geo.ip
        {
            if delay.is_some() {
                last.delay_ms = delay;
            }
            continue;
        }
        hops.push(geo_to_hop(geo, delay));
    }
    hops
}

pub(super) fn primary_selectable_group(proxies: &ProxySnapshot) -> Option<&ProxyGroup> {
    let is_selectable = |g: &ProxyGroup| g.kind.eq_ignore_ascii_case("selector");
    let preferred_names = [
        "proxy",
        "select",
        "节点选择",
        "代理",
        "选择节点",
        "手动选择",
        "global",
    ];
    proxies
        .groups
        .iter()
        .find(|g| {
            is_selectable(g)
                && preferred_names
                    .iter()
                    .any(|p| g.name.to_lowercase().contains(p))
        })
        .or_else(|| proxies.groups.iter().find(|g| is_selectable(g)))
        .or_else(|| proxies.groups.first())
}

fn resolve_leaf(
    proxies: &ProxySnapshot,
    start_group: &ProxyGroup,
) -> (Option<String>, Option<u32>) {
    let mut visited = HashSet::new();
    visited.insert(start_group.name.as_str());
    let mut current_group = start_group;
    loop {
        let selected = current_group.selected.trim();
        if selected.is_empty() {
            return (None, None);
        }
        if let Some(next) = proxies.groups.iter().find(|g| g.name == selected)
            && visited.insert(next.name.as_str())
        {
            current_group = next;
            continue;
        }
        let delay = current_group
            .nodes
            .iter()
            .find(|n| n.name == selected)
            .and_then(|n| n.delay_ms);
        return (Some(selected.to_owned()), delay);
    }
}

pub(super) fn resolve_active_exit(
    mode: OutboundMode,
    proxies: &ProxySnapshot,
    egress: Option<&Result<EgressReport, VelaError>>,
    node_geo: &NodeGeoSnapshot,
    locale: Locale,
) -> ActiveExitInfo {
    let is_zh = matches!(locale, Locale::ZhCn);
    if mode == OutboundMode::Direct {
        let origin = node_geo.origin.as_ref();
        let direct_addr = egress
            .and_then(|res| res.as_ref().ok())
            .and_then(|rep| rep.direct_address.as_ref().ok());
        let flag = origin
            .map(NodeExitGeo::flag_emoji)
            .filter(|f| !f.is_empty())
            .unwrap_or_else(|| "🌐".into());
        let location_label = origin
            .map(NodeExitGeo::place_label)
            .or_else(|| {
                direct_addr
                    .map(|a| a.location.clone())
                    .filter(|l| !l.trim().is_empty())
            })
            .unwrap_or_else(|| {
                if is_zh {
                    "直连出口".into()
                } else {
                    "Direct".into()
                }
            });
        return ActiveExitInfo {
            primary_group: None,
            leaf_node: Some(t(locale, Text::Direct).to_owned()),
            delay_ms: direct_addr.map(|addr| addr.elapsed_ms as u32),
            flag,
            location_label,
            ip: origin
                .map(|g| g.ip.clone())
                .or_else(|| direct_addr.map(|a| a.ip.to_string())),
            coord: origin.map(|g| (g.longitude, g.latitude)),
            is_direct: true,
        };
    }

    let primary = primary_selectable_group(proxies);
    let primary_group = primary.map(|g| g.name.clone());
    let (leaf_node, node_delay) = primary
        .map(|g| resolve_leaf(proxies, g))
        .unwrap_or((None, None));

    let is_direct = leaf_node
        .as_deref()
        .is_some_and(|name| name.eq_ignore_ascii_case("direct"));

    let measured = leaf_node
        .as_deref()
        .and_then(|name| node_geo.nodes.get(name));
    let egress_addr = egress.and_then(|res| res.as_ref().ok()).and_then(|rep| {
        if is_direct {
            rep.direct_address.as_ref().ok()
        } else {
            rep.address.as_ref().ok()
        }
    });
    let delay_ms = node_delay.or_else(|| egress_addr.map(|addr| addr.elapsed_ms as u32));

    if let Some(geo) = measured {
        let flag = geo.flag_emoji();
        ActiveExitInfo {
            primary_group,
            leaf_node,
            delay_ms,
            flag: if flag.is_empty() { "🌐".into() } else { flag },
            location_label: geo.place_label(),
            ip: Some(geo.ip.clone()),
            coord: Some((geo.longitude, geo.latitude)),
            is_direct,
        }
    } else if let Some(addr) = egress_addr
        && !addr.location.trim().is_empty()
    {
        ActiveExitInfo {
            primary_group,
            leaf_node,
            delay_ms,
            flag: "🌐".into(),
            location_label: addr.location.clone(),
            ip: Some(addr.ip.to_string()),
            coord: None,
            is_direct,
        }
    } else {
        ActiveExitInfo {
            primary_group,
            leaf_node,
            delay_ms,
            flag: "🌐".into(),
            location_label: if is_direct {
                t(locale, Text::Direct).to_owned()
            } else if is_zh {
                "自动路由".into()
            } else {
                "Auto Route".into()
            },
            ip: None,
            coord: None,
            is_direct,
        }
    }
}

/// Resolves the live multi-exit & multi-hop geographic routing topology strictly from objective
/// measured exit IP geolocation (`NodeGeoSnapshot`), never guessing locations from node names.
pub(super) fn resolve_map_topology(
    mode: OutboundMode,
    proxies: &ProxySnapshot,
    connections: &ConnectionSnapshot,
    node_geo: &NodeGeoSnapshot,
    primary_exit: &ActiveExitInfo,
    locale: Locale,
) -> MapTopology {
    let is_zh = matches!(locale, Locale::ZhCn);
    let origin = node_geo.origin.as_ref();
    // Global mode forces all traffic through the single global proxy and cannot objectively verify
    // Direct vs Rules, so do not fabricate a Direct origin anchor in Global mode.
    let origin_coord = if mode == OutboundMode::Global {
        None
    } else {
        origin.map(|g| (g.longitude, g.latitude))
    };
    let origin_label = "Direct".to_owned();
    let direct_label = if let Some(g) = origin {
        let flag = g.flag_emoji();
        if flag.is_empty() {
            format!("{} · {}", g.place_label(), g.ip)
        } else {
            format!("{} {} · {}", flag, g.place_label(), g.ip)
        }
    } else if is_zh {
        "🌐 直连出口".into()
    } else {
        "🌐 Direct".into()
    };
    let probing = !node_geo.probing.is_empty();

    if mode == OutboundMode::Direct || primary_exit.is_direct {
        return MapTopology {
            mode,
            origin_label,
            origin_coord,
            routes: Vec::new(),
            is_direct_only: true,
            direct_label,
            probing,
        };
    }

    // Global mode: single route from the primary selector (preserving Relay / dialer-proxy hops).
    if mode == OutboundMode::Global {
        let mut expanded = Vec::new();
        if let Some(group) = primary_selectable_group(proxies) {
            let mut visited = HashSet::new();
            expand_proxy_target(proxies, &group.name, &mut visited, &mut expanded);
        }
        let hops = nodes_to_geo_hops(proxies, &expanded, node_geo);
        let routes = if hops.is_empty() {
            Vec::new()
        } else {
            vec![GeoRoute {
                policy: primary_exit
                    .primary_group
                    .clone()
                    .unwrap_or_else(|| t(locale, Text::Global).to_owned()),
                hops,
                connections: connections.active.len(),
                is_primary: true,
                color_idx: 0,
            }]
        };
        return MapTopology {
            mode,
            origin_label,
            origin_coord,
            routes,
            is_direct_only: false,
            direct_label,
            probing,
        };
    }

    // Rule mode: aggregate real geographic paths from active connections first.
    struct AggRoute {
        policy_counts: HashMap<String, usize>,
        hops: Vec<RouteHop>,
        connections: usize,
    }

    let mut aggregated: HashMap<Vec<String>, AggRoute> = HashMap::new();
    for conn in &connections.active {
        if conn.chains.is_empty() {
            continue;
        }
        let last = conn.chains.last().map(String::as_str).unwrap_or_default();
        if last.eq_ignore_ascii_case("direct") || last.eq_ignore_ascii_case("reject") {
            continue;
        }

        let policy_name = conn
            .chains
            .first()
            .cloned()
            .unwrap_or_else(|| "Proxy".to_owned());

        let mut leaf_names: Vec<String> = Vec::new();
        let mut visited = HashSet::new();
        for (idx, seg) in conn.chains.iter().enumerate() {
            let is_group = proxies.groups.iter().any(|g| g.name == *seg);
            if idx == 0 && is_group && conn.chains.len() > 1 {
                continue;
            }
            expand_proxy_target(proxies, seg, &mut visited, &mut leaf_names);
        }
        let hops = nodes_to_geo_hops(proxies, &leaf_names, node_geo);
        if hops.is_empty() {
            continue;
        }

        let key: Vec<String> = hops.iter().map(|h| h.ip.clone()).collect();
        let entry = aggregated.entry(key).or_insert_with(|| AggRoute {
            policy_counts: HashMap::new(),
            hops: hops.clone(),
            connections: 0,
        });
        entry.connections += 1;
        *entry.policy_counts.entry(policy_name).or_insert(0) += 1;
    }

    let mut routes: Vec<GeoRoute> = aggregated
        .into_values()
        .map(|agg| {
            let policy = agg
                .policy_counts
                .into_iter()
                .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
                .map(|(name, _)| name)
                .unwrap_or_else(|| "Proxy".to_owned());
            GeoRoute {
                policy,
                hops: agg.hops,
                connections: agg.connections,
                is_primary: false,
                color_idx: 0,
            }
        })
        .collect();

    // Idle fallback: if no active proxy connections yet, preview distinct measured group exits.
    if routes.is_empty() {
        let mut seen_keys: HashSet<Vec<String>> = HashSet::new();
        for group in &proxies.groups {
            let mut expanded = Vec::new();
            let mut visited = HashSet::new();
            expand_proxy_target(proxies, &group.name, &mut visited, &mut expanded);
            let hops = nodes_to_geo_hops(proxies, &expanded, node_geo);
            if hops.is_empty() {
                continue;
            }
            let key: Vec<String> = hops.iter().map(|h| h.ip.clone()).collect();
            if seen_keys.insert(key) {
                routes.push(GeoRoute {
                    policy: group.name.clone(),
                    hops,
                    connections: 0,
                    is_primary: false,
                    color_idx: 0,
                });
            }
            if routes.len() >= 3 {
                break;
            }
        }
    }

    // Sort: highest connection count first, then primary exit IP match, then deterministic.
    let primary_ip = primary_exit.ip.as_deref();
    routes.sort_by(|a, b| {
        b.connections
            .cmp(&a.connections)
            .then_with(|| {
                let a_match =
                    primary_ip.is_some_and(|ip| a.hops.last().is_some_and(|h| h.ip == ip));
                let b_match =
                    primary_ip.is_some_and(|ip| b.hops.last().is_some_and(|h| h.ip == ip));
                b_match.cmp(&a_match)
            })
            .then_with(|| b.hops.len().cmp(&a.hops.len()))
            .then_with(|| a.policy.cmp(&b.policy))
    });
    routes.truncate(4);
    for (idx, route) in routes.iter_mut().enumerate() {
        route.is_primary = idx == 0;
        route.color_idx = idx;
    }

    MapTopology {
        mode,
        origin_label,
        origin_coord,
        routes,
        is_direct_only: false,
        direct_label,
        probing,
    }
}

pub(super) fn route_accent(color_idx: usize, connected: bool, cx: &App) -> Hsla {
    let theme = cx.theme();
    if !connected {
        return theme.muted_foreground;
    }
    // Reserve green (`theme.success`) exclusively for DIRECT; use distinct non-green accents for
    // RULE / RELAY / GLOBAL routes so roles stay instantly distinguishable by color alone.
    match color_idx {
        0 => theme.chart_1,
        1 => theme.chart_4,
        2 => theme.chart_2,
        _ => theme.chart_5,
    }
}

#[derive(Clone, Copy)]
struct RectF {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

impl RectF {
    fn intersects(self, other: Self, pad: f32) -> bool {
        !(self.x1 + pad <= other.x0
            || other.x1 + pad <= self.x0
            || self.y1 + pad <= other.y0
            || other.y1 + pad <= self.y0)
    }

    /// Exact Liang-Barsky slab test for whether line segment `a..b` touches this rectangle
    /// inflated by `pad`, preventing map labels from covering curved routing arcs.
    fn intersects_segment(self, a: (f32, f32), b: (f32, f32), pad: f32) -> bool {
        let min_x = self.x0 - pad;
        let max_x = self.x1 + pad;
        let min_y = self.y0 - pad;
        let max_y = self.y1 + pad;
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let mut t0 = 0.0_f32;
        let mut t1 = 1.0_f32;
        for (p, q) in [
            (-dx, a.0 - min_x),
            (dx, max_x - a.0),
            (-dy, a.1 - min_y),
            (dy, max_y - a.1),
        ] {
            if p.abs() < 1e-6 {
                if q < 0.0 {
                    return false;
                }
            } else {
                let r = q / p;
                if p < 0.0 {
                    if r > t1 {
                        return false;
                    }
                    t0 = t0.max(r);
                } else {
                    if r < t0 {
                        return false;
                    }
                    t1 = t1.min(r);
                }
            }
        }
        t0 <= t1
    }

    fn nearest_point(self, pt: (f32, f32)) -> (f32, f32) {
        (pt.0.clamp(self.x0, self.x1), pt.1.clamp(self.y0, self.y1))
    }
}

fn quad_bezier_points(p0: (f32, f32), p1: (f32, f32), steps: usize) -> Vec<(f32, f32)> {
    let dx = p1.0 - p0.0;
    let dy = p1.1 - p0.1;
    let dist = dx.hypot(dy).max(1.0);
    let mx = (p0.0 + p1.0) * 0.5;
    let my = (p0.1 + p1.1) * 0.5;
    // Perpendicular vector arching gently northward/upward (or outward for short vertical legs).
    let mut nx = -dy / dist;
    let mut ny = dx / dist;
    if ny > 0.15 {
        nx = -nx;
        ny = -ny;
    }
    let arch = (dist * 0.24).clamp(14.0, 54.0);
    let cx = mx + nx * arch;
    let cy = my + ny * arch;

    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let inv = 1.0 - t;
        let x = inv * inv * p0.0 + 2.0 * inv * t * cx + t * t * p1.0;
        let y = inv * inv * p0.1 + 2.0 * inv * t * cy + t * t * p1.1;
        pts.push((x, y));
    }
    pts
}

fn paint_solid_arc(
    window: &mut Window,
    pts: &[(f32, f32)],
    color: Hsla,
    core_w: f32,
    glow_alpha: f32,
    core_alpha: f32,
) {
    if pts.len() < 2 {
        return;
    }
    let mut glow = PathBuilder::stroke(px(core_w * 2.5));
    glow.move_to(point(px(pts[0].0), px(pts[0].1)));
    for &(x, y) in &pts[1..] {
        glow.line_to(point(px(x), px(y)));
    }
    if let Ok(path) = glow.build() {
        window.paint_path(path, color.opacity(glow_alpha));
    }

    let mut core = PathBuilder::stroke(px(core_w));
    core.move_to(point(px(pts[0].0), px(pts[0].1)));
    for &(x, y) in &pts[1..] {
        core.line_to(point(px(x), px(y)));
    }
    if let Ok(path) = core.build() {
        window.paint_path(path, color.opacity(core_alpha));
    }
}

fn paint_dashed_arc(
    window: &mut Window,
    pts: &[(f32, f32)],
    color: Hsla,
    width: f32,
    alpha: f32,
    phase: f32,
) {
    if pts.len() < 2 {
        return;
    }
    let seg_count = pts.len() - 1;
    let dash_period = 4.0_f32;
    let dash_len = 2.0_f32;
    let offset = (phase.rem_euclid(1.0)) * dash_period;
    let mut builder = PathBuilder::stroke(px(width));
    let mut t = -dash_period + offset;
    while t < seg_count as f32 {
        let s0 = t.clamp(0.0, seg_count as f32);
        let s1 = (t + dash_len).clamp(0.0, seg_count as f32);
        if s1 - s0 > 0.15 {
            let sample = |u: f32| -> (f32, f32) {
                let idx = (u.floor() as usize).min(seg_count - 1);
                let frac = (u - idx as f32).clamp(0.0, 1.0);
                let (x0, y0) = pts[idx];
                let (x1, y1) = pts[idx + 1];
                (x0 + (x1 - x0) * frac, y0 + (y1 - y0) * frac)
            };
            let p0 = sample(s0);
            let p1 = sample(s1);
            builder.move_to(point(px(p0.0), px(p0.1)));
            builder.line_to(point(px(p1.0), px(p1.1)));
        }
        t += dash_period;
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, color.opacity(alpha));
    }
}

/// Samples a point along a polyline by normalized arc-length `u ∈ [0..1]`.
fn sample_polyline(pts: &[(f32, f32)], cum_lens: &[f32], u: f32) -> (f32, f32) {
    let total = *cum_lens.last().unwrap_or(&0.0);
    if pts.len() < 2 || total <= 1e-3 {
        return pts.first().copied().unwrap_or((0.0, 0.0));
    }
    let target = u.clamp(0.0, 1.0) * total;
    let idx = match cum_lens.binary_search_by(|v| v.total_cmp(&target)) {
        Ok(i) => i.min(pts.len() - 2),
        Err(i) => i.saturating_sub(1).min(pts.len() - 2),
    };
    let seg_start = cum_lens[idx];
    let seg_len = (cum_lens[idx + 1] - seg_start).max(1e-3);
    let frac = ((target - seg_start) / seg_len).clamp(0.0, 1.0);
    let (x0, y0) = pts[idx];
    let (x1, y1) = pts[idx + 1];
    (x0 + (x1 - x0) * frac, y0 + (y1 - y0) * frac)
}

/// Paints a glowing directional flow packet (tapered luminous comet tail + bright white-core head)
/// moving continuously along a multi-hop polyline from origin toward the final exit.
fn paint_flow_comet(
    window: &mut Window,
    pts: &[(f32, f32)],
    cum_lens: &[f32],
    head_u: f32,
    color: Hsla,
    dark: bool,
    is_primary: bool,
) {
    let total_len = *cum_lens.last().unwrap_or(&0.0);
    if total_len < 16.0 {
        return;
    }
    let tail_u_len = (38.0 / total_len).clamp(0.08, 0.30);
    let tail_steps = 7_usize;
    let base_w = if is_primary { 2.5_f32 } else { 2.0_f32 };
    for s in 0..tail_steps {
        let f0 = s as f32 / tail_steps as f32;
        let f1 = (s + 1) as f32 / tail_steps as f32;
        let u0 = (head_u - tail_u_len * (1.0 - f0)).max(0.0);
        let u1 = (head_u - tail_u_len * (1.0 - f1)).max(0.0);
        if u1 - u0 <= 1e-4 {
            continue;
        }
        let p0 = sample_polyline(pts, cum_lens, u0);
        let p1 = sample_polyline(pts, cum_lens, u1);
        let w = base_w * (0.45 + 0.55 * f1);
        let alpha = (f1 * f1) * if dark { 0.85 } else { 0.78 };
        let mut seg = PathBuilder::stroke(px(w));
        seg.move_to(point(px(p0.0), px(p0.1)));
        seg.line_to(point(px(p1.0), px(p1.1)));
        if let Ok(path) = seg.build() {
            window.paint_path(path, color.opacity(alpha));
        }
    }

    // Soft glowing head halo + bright white hot core.
    let head = sample_polyline(pts, cum_lens, head_u);
    let halo_r = if is_primary { 4.2_f32 } else { 3.4_f32 };
    window.paint_quad(
        fill(
            Bounds {
                origin: point(px(head.0 - halo_r), px(head.1 - halo_r)),
                size: size(px(halo_r * 2.0), px(halo_r * 2.0)),
            },
            color.opacity(if dark { 0.45 } else { 0.36 }),
        )
        .corner_radii(Corners::all(px(halo_r))),
    );
    let core_r = if is_primary { 1.9_f32 } else { 1.5_f32 };
    window.paint_quad(
        fill(
            Bounds {
                origin: point(px(head.0 - core_r), px(head.1 - core_r)),
                size: size(px(core_r * 2.0), px(core_r * 2.0)),
            },
            hsla(0., 0., 1., 0.96),
        )
        .corner_radii(Corners::all(px(core_r))),
    );
}

fn paint_circle_ring(window: &mut Window, cx: f32, cy: f32, r: f32, width: f32, color: Hsla) {
    let mut ring = PathBuilder::stroke(px(width));
    let segs = 36_usize;
    for s in 0..=segs {
        let angle = (s as f32 / segs as f32) * std::f32::consts::TAU;
        let pt = point(px(cx + r * angle.cos()), px(cy + r * angle.sin()));
        if s == 0 {
            ring.move_to(pt);
        } else {
            ring.line_to(pt);
        }
    }
    if let Ok(path) = ring.build() {
        window.paint_path(path, color);
    }
}

/// Renders the full-bleed `160 × 69` Natural Earth 110m dot-matrix world map with live
/// multi-exit and multi-hop (`A → B → SG`, `A → B → HK`) curved routing arcs, transit rings,
/// exit sonar beacons, and zero-collision floating labels.
pub(super) fn render_world_map_canvas(
    topology: &MapTopology,
    active: bool,
    has_legend: bool,
    is_mock: bool,
    locale: Locale,
    anim_epoch: Instant,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let dark = theme.mode.is_dark();
    let is_zh = matches!(locale, Locale::ZhCn);
    let typo = typography(locale);
    let base_dot_color = theme.foreground;
    let base_alpha = if dark { 0.24_f32 } else { 0.28_f32 };
    let origin_color = if active {
        theme.success
    } else {
        theme.muted_foreground
    };
    let cutout_bg = if dark {
        theme.background
    } else {
        theme.group_box
    };
    let label_bg = if dark {
        theme.background.opacity(0.93)
    } else {
        theme.group_box.opacity(0.97)
    };
    let label_fg = theme.foreground;
    let route_colors: Vec<Hsla> = (0..4).map(|i| route_accent(i, active, cx)).collect();
    let topology = topology.clone();

    canvas(
        |_, _, _| (),
        move |bounds, (), window, cx| {
            let w = bounds.size.width.as_f32();
            let h = bounds.size.height.as_f32();
            if w < 60.0 || h < 60.0 {
                return;
            }
            let ox = bounds.origin.x.as_f32();
            let oy = bounds.origin.y.as_f32();

            // Full-bleed Natural Earth map preserving exact cartographic aspect ratio (`≈ 2.3216`).
            let aspect = (NE_X_MAX - NE_X_MIN) / (NE_Y_TOP - NE_Y_BOT);
            let top_pad = 12.0_f32;
            let bottom_pad = 18.0_f32;
            let avail_h = (h - top_pad - bottom_pad).max(80.0);
            let avail_w = (w - 24.0).max(160.0);
            let (map_w, map_h) = if avail_w / avail_h > aspect {
                (avail_h * aspect, avail_h)
            } else {
                (avail_w, avail_w / aspect)
            };
            let map_x0 = ox + (w - map_w) * 0.5;
            let map_y0 = oy + top_pad + (avail_h - map_h) * 0.5;

            let project = |coord: (f32, f32)| -> (f32, f32) {
                let (u, v) = project_natural_earth(coord.0, coord.1);
                (map_x0 + u * map_w, map_y0 + v * map_h)
            };

            let cell_w = map_w / DOT_MAP_COLS as f32;
            let cell_h = map_h / DOT_MAP_ROWS as f32;
            let base_dot_d = (cell_w * 0.45).clamp(1.9, 2.9);

            let origin_pt = topology.origin_coord.map(&project);

            // Standby state (System Proxy OFF and TUN OFF, or disconnected): render ONLY the calm
            // dot-matrix world map and a soft muted local origin dot — zero lit arcs or beacons.
            if !active {
                for row in 0..DOT_MAP_ROWS {
                    let py_pos = map_y0 + (row as f32 + 0.5) * cell_h;
                    let v_fade = ((py_pos - oy) / 18.0)
                        .min((oy + h - py_pos) / 22.0)
                        .clamp(0.55, 1.0);
                    for col in 0..DOT_MAP_COLS {
                        if !dot_map_is_land(row, col) {
                            continue;
                        }
                        let px_pos = map_x0 + (col as f32 + 0.5) * cell_w;
                        let edge_dist = (px_pos - ox).min(ox + w - px_pos);
                        let h_fade = (edge_dist / 36.0).clamp(0.55, 1.0);
                        let r = base_dot_d * 0.5;
                        window.paint_quad(
                            fill(
                                Bounds {
                                    origin: point(px(px_pos - r), px(py_pos - r)),
                                    size: size(px(base_dot_d), px(base_dot_d)),
                                },
                                base_dot_color.opacity(base_alpha * 0.85 * h_fade * v_fade),
                            )
                            .corner_radii(Corners::all(px(r))),
                        );
                    }
                }
                if let Some(opt) = origin_pt {
                    let ring_r = 5.0_f32;
                    window.paint_quad(
                        fill(
                            Bounds {
                                origin: point(px(opt.0 - ring_r), px(opt.1 - ring_r)),
                                size: size(px(ring_r * 2.0), px(ring_r * 2.0)),
                            },
                            origin_color.opacity(0.16),
                        )
                        .corner_radii(Corners::all(px(ring_r))),
                    );
                    let dot_r = 2.4_f32;
                    window.paint_quad(
                        fill(
                            Bounds {
                                origin: point(px(opt.0 - dot_r), px(opt.1 - dot_r)),
                                size: size(px(dot_r * 2.0), px(dot_r * 2.0)),
                            },
                            origin_color.opacity(0.52),
                        )
                        .corner_radii(Corners::all(px(dot_r))),
                    );
                }
                return;
            }

            // Collect final exits with same-city clustering (`< 18px` merged into one clean beacon)
            // and transit-only relay hops.
            struct ExitMarker {
                pt: (f32, f32),
                color: Hsla,
                is_primary: bool,
                role: &'static str,
                pill_text: String,
                ip_count: usize,
                ips: Vec<String>,
            }
            struct TransitMarker {
                pt: (f32, f32),
                color: Hsla,
                pill_text: String,
            }

            let exit_role = if topology.mode == OutboundMode::Global {
                "GLOBAL"
            } else {
                "RULE"
            };
            let mut exits: Vec<ExitMarker> = Vec::new();
            let mut seen_exit_ips: HashSet<String> = HashSet::new();
            for route in &topology.routes {
                if let Some(last) = route.hops.last()
                    && seen_exit_ips.insert(last.ip.clone())
                {
                    let pt = project(last.coord);
                    let color = route_colors[route.color_idx.min(route_colors.len() - 1)];
                    if let Some(cluster) = exits
                        .iter_mut()
                        .find(|m| (m.pt.0 - pt.0).hypot(m.pt.1 - pt.1) < 18.0)
                    {
                        cluster.ip_count += 1;
                        cluster.ips.push(last.ip.clone());
                        cluster.is_primary |= route.is_primary;
                        let count_label = if is_zh {
                            format!("{} 个出口", cluster.ip_count)
                        } else {
                            format!("{} IPs", cluster.ip_count)
                        };
                        cluster.pill_text =
                            format!("{} {} · {}", last.flag, last.label, count_label);
                    } else {
                        let pill_text = match last.delay_ms {
                            Some(ms) => format!("{} {} · {} ms", last.flag, last.label, ms),
                            None => format!("{} {} · {}", last.flag, last.label, last.ip),
                        };
                        exits.push(ExitMarker {
                            pt,
                            color,
                            is_primary: route.is_primary,
                            role: exit_role,
                            pill_text,
                            ip_count: 1,
                            ips: vec![last.ip.clone()],
                        });
                    }
                }
            }

            // If a RULE exit lands in the exact same city as the DIRECT origin (`< 18px`),
            // micro-offset them apart so both roles and the transition arc stay clearly legible.
            let mut origin_pt = origin_pt;
            let mut exit_pt_by_ip: HashMap<String, (f32, f32)> = HashMap::new();
            if let Some(opt) = origin_pt
                && !topology.is_direct_only
                && let Some(colliding) = exits
                    .iter_mut()
                    .find(|m| (m.pt.0 - opt.0).hypot(m.pt.1 - opt.1) < 18.0)
            {
                origin_pt = Some((opt.0 - 11.0, opt.1 - 8.0));
                colliding.pt = (colliding.pt.0 + 11.0, colliding.pt.1 + 8.0);
            }
            for exit in &exits {
                for ip in &exit.ips {
                    exit_pt_by_ip.insert(ip.clone(), exit.pt);
                }
            }

            let mut transits: Vec<TransitMarker> = Vec::new();
            let mut transit_ips: HashSet<String> = HashSet::new();
            for route in &topology.routes {
                if route.hops.len() >= 2 {
                    let color = route_colors[route.color_idx.min(route_colors.len() - 1)];
                    for hop in &route.hops[..route.hops.len() - 1] {
                        if !seen_exit_ips.contains(&hop.ip) && transit_ips.insert(hop.ip.clone()) {
                            transits.push(TransitMarker {
                                pt: project(hop.coord),
                                color,
                                pill_text: format!("{} {}", hop.flag, hop.label),
                            });
                        }
                    }
                }
            }

            // 1) Soft atmospheric radial blooms behind active measured exits (or direct origin).
            if topology.is_direct_only || exits.is_empty() {
                if let Some(opt) = origin_pt {
                    for (r, alpha) in [
                        (46.0_f32, if dark { 0.055 } else { 0.045 }),
                        (26.0_f32, if dark { 0.11 } else { 0.09 }),
                        (13.0_f32, if dark { 0.18 } else { 0.14 }),
                    ] {
                        window.paint_quad(
                            fill(
                                Bounds {
                                    origin: point(px(opt.0 - r), px(opt.1 - r)),
                                    size: size(px(r * 2.0), px(r * 2.0)),
                                },
                                origin_color.opacity(alpha),
                            )
                            .corner_radii(Corners::all(px(r))),
                        );
                    }
                }
            } else {
                for exit in &exits {
                    let scale = if exit.is_primary { 1.0 } else { 0.72 };
                    for (r, alpha) in [
                        (46.0_f32 * scale, if dark { 0.055 } else { 0.042 }),
                        (27.0_f32 * scale, if dark { 0.11 } else { 0.085 }),
                        (13.0_f32 * scale, if dark { 0.18 } else { 0.135 }),
                    ] {
                        window.paint_quad(
                            fill(
                                Bounds {
                                    origin: point(px(exit.pt.0 - r), px(exit.pt.1 - r)),
                                    size: size(px(r * 2.0), px(r * 2.0)),
                                },
                                exit.color.opacity(alpha),
                            )
                            .corner_radii(Corners::all(px(r))),
                        );
                    }
                }
            }

            // 2) Natural Earth 110m dot-matrix landmasses with organic local exit illumination.
            let glow_radius = (map_w * 0.055).clamp(28.0, 46.0);
            for row in 0..DOT_MAP_ROWS {
                let py_pos = map_y0 + (row as f32 + 0.5) * cell_h;
                let v_fade = ((py_pos - oy) / 18.0)
                    .min((oy + h - py_pos) / 22.0)
                    .clamp(0.55, 1.0);

                for col in 0..DOT_MAP_COLS {
                    if !dot_map_is_land(row, col) {
                        continue;
                    }
                    let px_pos = map_x0 + (col as f32 + 0.5) * cell_w;
                    let edge_dist = (px_pos - ox).min(ox + w - px_pos);
                    let h_fade = (edge_dist / 36.0).clamp(0.55, 1.0);

                    let mut best_glow: Option<(f32, Hsla)> = None;
                    if topology.is_direct_only || exits.is_empty() {
                        if let Some(opt) = origin_pt {
                            let d = (px_pos - opt.0).hypot(py_pos - opt.1);
                            if d < glow_radius {
                                best_glow = Some((1.0 - d / glow_radius, origin_color));
                            }
                        }
                    } else {
                        for exit in &exits {
                            let rad = if exit.is_primary {
                                glow_radius
                            } else {
                                glow_radius * 0.78
                            };
                            let d = (px_pos - exit.pt.0).hypot(py_pos - exit.pt.1);
                            if d < rad {
                                let strength =
                                    (1.0 - d / rad) * if exit.is_primary { 1.0 } else { 0.82 };
                                if best_glow.is_none_or(|(prev, _)| strength > prev) {
                                    best_glow = Some((strength, exit.color));
                                }
                            }
                        }
                    }

                    let (color, dot_d) = if let Some((t, glow_color)) = best_glow {
                        let ease = t * t;
                        let alpha =
                            (base_alpha + ease * (if dark { 0.72 } else { 0.68 })).clamp(0.0, 0.96);
                        (glow_color.opacity(alpha), base_dot_d + ease * 0.65)
                    } else {
                        (
                            base_dot_color.opacity(base_alpha * h_fade * v_fade),
                            base_dot_d,
                        )
                    };

                    let r = dot_d * 0.5;
                    window.paint_quad(
                        fill(
                            Bounds {
                                origin: point(px(px_pos - r), px(py_pos - r)),
                                size: size(px(dot_d), px(dot_d)),
                            },
                            color,
                        )
                        .corner_radii(Corners::all(px(r))),
                    );
                }
            }

            // 3) Curved Bezier geo-route arcs with continuous directional flow animation.
            let elapsed_secs = anim_epoch.elapsed().as_secs_f32();
            if !topology.routes.is_empty() {
                window.request_animation_frame();
            }
            let dash_phase = elapsed_secs * 0.55;
            let mut drawn_transit_legs: HashSet<(String, String)> = HashSet::new();
            let mut arc_segments: Vec<((f32, f32), (f32, f32))> = Vec::new();
            for (route_idx, route) in topology.routes.iter().enumerate() {
                let color = route_colors[route.color_idx.min(route_colors.len() - 1)];
                let mut prev_id: Option<String> = origin_pt.map(|_| "__ORIGIN__".to_owned());
                let mut prev_pt = origin_pt;
                let last_idx = route.hops.len().saturating_sub(1);
                let mut full_path: Vec<(f32, f32)> = Vec::new();

                for (idx, hop) in route.hops.iter().enumerate() {
                    let next_pt = if idx == last_idx {
                        exit_pt_by_ip
                            .get(&hop.ip)
                            .copied()
                            .unwrap_or_else(|| project(hop.coord))
                    } else {
                        project(hop.coord)
                    };
                    if let (Some(p_id), Some(p_pt)) = (&prev_id, prev_pt) {
                        let dist = (next_pt.0 - p_pt.0).hypot(next_pt.1 - p_pt.1);
                        if dist >= 6.0 {
                            let pts = quad_bezier_points(p_pt, next_pt, 28);
                            for seg in pts.windows(2) {
                                arc_segments.push((seg[0], seg[1]));
                            }
                            if idx < last_idx {
                                if drawn_transit_legs.insert((p_id.clone(), hop.ip.clone())) {
                                    paint_dashed_arc(
                                        window,
                                        &pts,
                                        color,
                                        1.45,
                                        if dark { 0.72 } else { 0.65 },
                                        dash_phase,
                                    );
                                }
                            } else {
                                let core_w = if route.is_primary { 1.65 } else { 1.30 };
                                let glow_a = if dark {
                                    if route.is_primary { 0.18 } else { 0.12 }
                                } else if route.is_primary {
                                    0.14
                                } else {
                                    0.10
                                };
                                let core_a = if route.is_primary { 0.80 } else { 0.68 };
                                paint_solid_arc(window, &pts, color, core_w, glow_a, core_a);
                            }
                            if full_path.is_empty() {
                                full_path.extend_from_slice(&pts);
                            } else {
                                full_path.extend_from_slice(&pts[1..]);
                            }
                        }
                    }
                    prev_id = Some(hop.ip.clone());
                    prev_pt = Some(next_pt);
                }

                // Luminous directional flow comets gliding along the entire multi-hop path.
                if full_path.len() >= 2 {
                    let mut cum_lens = Vec::with_capacity(full_path.len());
                    cum_lens.push(0.0_f32);
                    let mut acc = 0.0_f32;
                    for pair in full_path.windows(2) {
                        acc += (pair[1].0 - pair[0].0).hypot(pair[1].1 - pair[0].1);
                        cum_lens.push(acc);
                    }
                    let comet_count = if acc > 190.0 { 2_usize } else { 1_usize };
                    let speed = if acc > 190.0 { 0.34_f32 } else { 0.44_f32 };
                    let route_offset = route_idx as f32 * 0.29;
                    for c in 0..comet_count {
                        let u =
                            (elapsed_secs * speed + route_offset + c as f32 / comet_count as f32)
                                .rem_euclid(1.0);
                        paint_flow_comet(
                            window,
                            &full_path,
                            &cum_lens,
                            u,
                            color,
                            dark,
                            route.is_primary,
                        );
                    }
                }
            }

            // 4) Origin anchor `A` (only when real origin IP coordinates are known).
            if let Some(opt) = origin_pt {
                if topology.is_direct_only || exits.is_empty() {
                    paint_circle_ring(
                        window,
                        opt.0,
                        opt.1,
                        19.0,
                        1.0,
                        origin_color.opacity(if dark { 0.30 } else { 0.25 }),
                    );
                    paint_circle_ring(
                        window,
                        opt.0,
                        opt.1,
                        10.0,
                        1.15,
                        origin_color.opacity(if dark { 0.64 } else { 0.54 }),
                    );
                    let halo_r = 4.6_f32;
                    window.paint_quad(
                        fill(
                            Bounds {
                                origin: point(px(opt.0 - halo_r), px(opt.1 - halo_r)),
                                size: size(px(halo_r * 2.0), px(halo_r * 2.0)),
                            },
                            origin_color,
                        )
                        .corner_radii(Corners::all(px(halo_r))),
                    );
                    let core_r = 2.0_f32;
                    window.paint_quad(
                        fill(
                            Bounds {
                                origin: point(px(opt.0 - core_r), px(opt.1 - core_r)),
                                size: size(px(core_r * 2.0), px(core_r * 2.0)),
                            },
                            hsla(0., 0., 1., 0.98),
                        )
                        .corner_radii(Corners::all(px(core_r))),
                    );
                } else {
                    paint_circle_ring(
                        window,
                        opt.0,
                        opt.1,
                        7.5,
                        1.15,
                        origin_color.opacity(if dark { 0.52 } else { 0.44 }),
                    );
                    let dot_r = 3.4_f32;
                    window.paint_quad(
                        fill(
                            Bounds {
                                origin: point(px(opt.0 - dot_r), px(opt.1 - dot_r)),
                                size: size(px(dot_r * 2.0), px(dot_r * 2.0)),
                            },
                            origin_color.opacity(0.95),
                        )
                        .corner_radii(Corners::all(px(dot_r))),
                    );
                    let core_r = 1.4_f32;
                    window.paint_quad(
                        fill(
                            Bounds {
                                origin: point(px(opt.0 - core_r), px(opt.1 - core_r)),
                                size: size(px(core_r * 2.0), px(core_r * 2.0)),
                            },
                            hsla(0., 0., 1., 0.96),
                        )
                        .corner_radii(Corners::all(px(core_r))),
                    );
                }
            }

            // 5) Transit-only relay nodes `B`: crisp hollow ring to distinguish from final exits.
            for transit in &transits {
                let r_out = 5.5_f32;
                window.paint_quad(
                    fill(
                        Bounds {
                            origin: point(px(transit.pt.0 - r_out), px(transit.pt.1 - r_out)),
                            size: size(px(r_out * 2.0), px(r_out * 2.0)),
                        },
                        cutout_bg.opacity(0.92),
                    )
                    .corner_radii(Corners::all(px(r_out))),
                );
                paint_circle_ring(
                    window,
                    transit.pt.0,
                    transit.pt.1,
                    r_out,
                    1.6,
                    transit.color.opacity(0.90),
                );
                let inner_r = 1.9_f32;
                window.paint_quad(
                    fill(
                        Bounds {
                            origin: point(px(transit.pt.0 - inner_r), px(transit.pt.1 - inner_r)),
                            size: size(px(inner_r * 2.0), px(inner_r * 2.0)),
                        },
                        transit.color,
                    )
                    .corner_radii(Corners::all(px(inner_r))),
                );
            }

            // 6) Final exit sonar beacons (with gentle breathing ripple when active).
            for (exit_idx, exit) in exits.iter().enumerate() {
                let pulse_t = (elapsed_secs * 0.42 + exit_idx as f32 * 0.31).rem_euclid(1.0);
                let max_r = if exit.is_primary { 28.0_f32 } else { 19.0_f32 };
                let pulse_r = 7.0 + pulse_t * (max_r - 7.0);
                let pulse_a = (1.0 - pulse_t) * (1.0 - pulse_t) * if dark { 0.52 } else { 0.44 };
                paint_circle_ring(
                    window,
                    exit.pt.0,
                    exit.pt.1,
                    pulse_r,
                    1.1,
                    exit.color.opacity(pulse_a),
                );
                if exit.is_primary || exit.ip_count > 1 {
                    paint_circle_ring(
                        window,
                        exit.pt.0,
                        exit.pt.1,
                        20.0,
                        1.0,
                        exit.color.opacity(if dark { 0.30 } else { 0.25 }),
                    );
                    paint_circle_ring(
                        window,
                        exit.pt.0,
                        exit.pt.1,
                        10.5,
                        1.15,
                        exit.color.opacity(if dark { 0.64 } else { 0.54 }),
                    );
                } else {
                    paint_circle_ring(
                        window,
                        exit.pt.0,
                        exit.pt.1,
                        12.0,
                        1.05,
                        exit.color.opacity(if dark { 0.48 } else { 0.42 }),
                    );
                }
                let halo_r = if exit.is_primary { 4.6_f32 } else { 3.8_f32 };
                window.paint_quad(
                    fill(
                        Bounds {
                            origin: point(px(exit.pt.0 - halo_r), px(exit.pt.1 - halo_r)),
                            size: size(px(halo_r * 2.0), px(halo_r * 2.0)),
                        },
                        exit.color,
                    )
                    .corner_radii(Corners::all(px(halo_r))),
                );
                let core_r = if exit.is_primary { 2.0_f32 } else { 1.6_f32 };
                window.paint_quad(
                    fill(
                        Bounds {
                            origin: point(px(exit.pt.0 - core_r), px(exit.pt.1 - core_r)),
                            size: size(px(core_r * 2.0), px(core_r * 2.0)),
                        },
                        hsla(0., 0., 1., 0.98),
                    )
                    .corner_radii(Corners::all(px(core_r))),
                );
            }

            // 7) Zero-collision floating pills for exits (and transit-only relay hops).
            let mut occupied: Vec<RectF> = Vec::new();
            // Reserve status pill zone (bottom-right when legend is visible, bottom-center otherwise).
            if has_legend {
                occupied.push(RectF {
                    x0: ox + w - 280.0,
                    y0: oy + h - 56.0,
                    x1: ox + w,
                    y1: oy + h,
                });
                occupied.push(RectF {
                    x0: ox,
                    y0: oy + h - 108.0,
                    x1: ox + 370.0,
                    y1: oy + h,
                });
            } else {
                occupied.push(RectF {
                    x0: ox + w * 0.5 - 145.0,
                    y0: oy + h - 56.0,
                    x1: ox + w * 0.5 + 145.0,
                    y1: oy + h,
                });
            }
            // Reserve top-right vertical role color legend zone.
            occupied.push(RectF {
                x0: ox + w - 122.0,
                y0: oy,
                x1: ox + w,
                y1: oy + 96.0,
            });
            // Reserve top-left demo notice pill zone when mock is active.
            if is_mock {
                occupied.push(RectF {
                    x0: ox,
                    y0: oy,
                    x1: ox + 220.0,
                    y1: oy + 42.0,
                });
            }
            let mut anchor_dots: Vec<RectF> = Vec::new();
            if let Some(opt) = origin_pt {
                anchor_dots.push(RectF {
                    x0: opt.0 - 11.0,
                    y0: opt.1 - 11.0,
                    x1: opt.0 + 11.0,
                    y1: opt.1 + 11.0,
                });
            }
            if !topology.is_direct_only && !exits.is_empty() {
                for exit in &exits {
                    anchor_dots.push(RectF {
                        x0: exit.pt.0 - 11.0,
                        y0: exit.pt.1 - 11.0,
                        x1: exit.pt.0 + 11.0,
                        y1: exit.pt.1 + 11.0,
                    });
                }
                for transit in &transits {
                    anchor_dots.push(RectF {
                        x0: transit.pt.0 - 9.0,
                        y0: transit.pt.1 - 9.0,
                        x1: transit.pt.0 + 9.0,
                        y1: transit.pt.1 + 9.0,
                    });
                }
            }

            let mut paint_pill = |anchor: (f32, f32),
                                  role_badge: Option<&str>,
                                  label: &str,
                                  accent: Hsla,
                                  is_primary: bool,
                                  is_transit: bool| {
                let mut font = window.text_style().font();
                font.weight = if is_primary {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                };
                let font_size = if is_transit { typo.badge } else { typo.caption };
                let line_h = if is_transit { px(13.0) } else { px(15.0) };
                let shaped_label = window.text_system().shape_line(
                    SharedString::from(label.to_owned()),
                    font_size,
                    &[TextRun {
                        len: label.len(),
                        font: font.clone(),
                        color: label_fg,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }],
                    None,
                );
                let shaped_badge = role_badge.map(|badge| {
                    let mut bfont = window.text_style().font();
                    bfont.weight = FontWeight::BOLD;
                    window.text_system().shape_line(
                        SharedString::from(badge.to_owned()),
                        typo.micro,
                        &[TextRun {
                            len: badge.len(),
                            font: bfont,
                            color: accent,
                            background_color: None,
                            underline: None,
                            strikethrough: None,
                        }],
                        None,
                    )
                });
                let badge_pad_x = 4.5_f32;
                let badge_gap = 5.5_f32;
                let badge_w = shaped_badge
                    .as_ref()
                    .map_or(0.0, |b| b.width.as_f32() + badge_pad_x * 2.0 + badge_gap);
                let text_w = shaped_label.width.as_f32();
                let pill_px = if is_transit { 6.5_f32 } else { 7.5_f32 };
                let pill_py = if is_transit { 2.5_f32 } else { 3.2_f32 };
                let pill_w = badge_w + text_w + pill_px * 2.0;
                let pill_h = line_h.as_f32() + pill_py * 2.0;

                // Evaluate 24 compass candidates across 3 radial tiers, penalizing any overlap
                // with existing pills/HUDs, anchor dots, AND every Bezier route arc segment so
                // IP/region pills never obscure routing lines.
                let min_x = ox + 12.0;
                let max_x = (ox + w - 12.0 - pill_w).max(min_x);
                let min_y = oy + 10.0;
                let max_y = (oy + h - 12.0 - pill_h).max(min_y);

                let base_gap = if is_primary { 20.0_f32 } else { 15.0_f32 };
                let tiers = [base_gap, base_gap + 14.0, base_gap + 30.0];
                let mut best: Option<(f32, RectF)> = None;
                for (tier_idx, g) in tiers.iter().copied().enumerate() {
                    let diag = g * 0.78;
                    let candidates = [
                        (anchor.0 - pill_w * 0.5, anchor.1 + g),              // S
                        (anchor.0 + g, anchor.1 - pill_h * 0.5),              // E
                        (anchor.0 - pill_w - g, anchor.1 - pill_h * 0.5),     // W
                        (anchor.0 - pill_w * 0.5, anchor.1 - pill_h - g),     // N
                        (anchor.0 + diag, anchor.1 + diag),                   // SE
                        (anchor.0 - pill_w - diag, anchor.1 + diag),          // SW
                        (anchor.0 + diag, anchor.1 - pill_h - diag),          // NE
                        (anchor.0 - pill_w - diag, anchor.1 - pill_h - diag), // NW
                    ];
                    for (dir_idx, (cx_pos, cy_pos)) in candidates.into_iter().enumerate() {
                        let x0 = cx_pos.clamp(min_x, max_x);
                        let y0 = cy_pos.clamp(min_y, max_y);
                        let rect = RectF {
                            x0,
                            y0,
                            x1: x0 + pill_w,
                            y1: y0 + pill_h,
                        };
                        let mut score = (tier_idx as f32) * 18.0 + (dir_idx as f32) * 1.5;
                        // Penalize clamping shift so pills stay faithful to their anchor.
                        score += ((x0 - cx_pos).abs() + (y0 - cy_pos).abs()) * 4.0;
                        // Hard penalty for overlapping HUD panels or other pills.
                        for o in &occupied {
                            if rect.intersects(*o, 5.0) {
                                score += 10_000.0;
                            }
                        }
                        // Strong penalty for covering any beacon/origin/transit dot.
                        for dot in &anchor_dots {
                            if rect.intersects(*dot, 3.0) {
                                score += 3_500.0;
                            }
                        }
                        // Strong penalty for crossing or touching ANY Bezier route arc segment.
                        let mut arc_hits = 0_u32;
                        for &(sa, sb) in &arc_segments {
                            if rect.intersects_segment(sa, sb, 6.0) {
                                arc_hits += 1;
                            }
                        }
                        score += (arc_hits as f32) * 2_200.0;

                        if best.is_none_or(|(best_score, _)| score < best_score) {
                            best = Some((score, rect));
                        }
                    }
                }
                let Some((best_score, rect)) = best else {
                    return;
                };
                if is_transit && best_score >= 10_000.0 {
                    return;
                }
                occupied.push(rect);

                // If the pill stepped out to avoid an arc, connect it to its anchor with a crisp
                // hairline leader so the visual association stays unmistakable.
                let nearest = rect.nearest_point(anchor);
                let gap_dist = (nearest.0 - anchor.0).hypot(nearest.1 - anchor.1);
                if gap_dist > 22.0 {
                    let dx = nearest.0 - anchor.0;
                    let dy = nearest.1 - anchor.1;
                    let start_inset = 7.5_f32.min(gap_dist * 0.4);
                    let sx = anchor.0 + dx / gap_dist * start_inset;
                    let sy = anchor.1 + dy / gap_dist * start_inset;
                    let mut leader = PathBuilder::stroke(px(1.0));
                    leader.move_to(point(px(sx), px(sy)));
                    leader.line_to(point(px(nearest.0), px(nearest.1)));
                    if let Ok(path) = leader.build() {
                        window.paint_path(path, accent.opacity(if dark { 0.42 } else { 0.36 }));
                    }
                }

                let pill_bounds = Bounds {
                    origin: point(px(rect.x0), px(rect.y0)),
                    size: size(px(pill_w), px(pill_h)),
                };
                window.paint_quad(
                    fill(pill_bounds, label_bg)
                        .corner_radii(Corners::all(px(if is_transit { 5.5 } else { 7.0 })))
                        .border_widths(Edges::all(px(1.0)))
                        .border_color(accent.opacity(if dark {
                            if is_primary { 0.52 } else { 0.40 }
                        } else if is_primary {
                            0.45
                        } else {
                            0.35
                        })),
                );
                if let Some(badge) = shaped_badge {
                    let bx = rect.x0 + pill_px;
                    let bh = 14.5_f32;
                    let by = rect.y0 + (pill_h - bh) * 0.5;
                    let bw = badge.width.as_f32() + badge_pad_x * 2.0;
                    window.paint_quad(
                        fill(
                            Bounds {
                                origin: point(px(bx), px(by)),
                                size: size(px(bw), px(bh)),
                            },
                            accent.opacity(if dark { 0.22 } else { 0.14 }),
                        )
                        .corner_radii(Corners::all(px(3.5))),
                    );
                    let _ = badge.paint(
                        point(px(bx + badge_pad_x), px(by + 1.85)),
                        px(11.0),
                        TextAlign::Left,
                        None,
                        window,
                        cx,
                    );
                }
                let _ = shaped_label.paint(
                    point(px(rect.x0 + pill_px + badge_w), px(rect.y0 + pill_py)),
                    line_h,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            };

            if topology.is_direct_only {
                if let Some(opt) = origin_pt {
                    paint_pill(
                        opt,
                        Some("DIRECT"),
                        &topology.direct_label,
                        origin_color,
                        true,
                        false,
                    );
                }
            } else if exits.is_empty() {
                if topology.probing {
                    let probing_label = if is_zh {
                        "正在探测真实出口 IP…"
                    } else {
                        "Probing exit IP…"
                    };
                    paint_pill(
                        (ox + w * 0.5, oy + h * 0.46),
                        None,
                        probing_label,
                        route_colors[0],
                        false,
                        false,
                    );
                } else if let Some(opt) = origin_pt {
                    paint_pill(
                        opt,
                        Some("DIRECT"),
                        &topology.direct_label,
                        origin_color,
                        true,
                        false,
                    );
                }
            } else {
                // Always label the DIRECT origin explicitly in Rule mode alongside RULE exits.
                if let Some(opt) = origin_pt {
                    paint_pill(
                        opt,
                        Some("DIRECT"),
                        &topology.direct_label,
                        origin_color,
                        false,
                        false,
                    );
                }
                for exit in &exits {
                    paint_pill(
                        exit.pt,
                        Some(exit.role),
                        &exit.pill_text,
                        exit.color,
                        exit.is_primary,
                        false,
                    );
                }
                for transit in &transits {
                    paint_pill(
                        transit.pt,
                        Some("RELAY"),
                        &transit.pill_text,
                        transit.color,
                        false,
                        true,
                    );
                }
            }
        },
    )
    .size_full()
    .into_any_element()
}

/// Formats a compact human-readable route path string with objective exit IP, e.g.
/// `Direct → 🇭🇰 Hong Kong (203.0.113.11)`, `Direct → 🇯🇵 JP → 🇸🇬 SG (198.51.100.33)`,
/// or `Global · 🇸🇬 Singapore (198.51.100.33)`.
pub(super) fn format_route_hops(
    mode: OutboundMode,
    origin_label: &str,
    hops: &[RouteHop],
) -> String {
    let mut parts = Vec::with_capacity(hops.len() + 1);
    if mode != OutboundMode::Global {
        parts.push(origin_label.to_owned());
    }
    let multi = hops.len() >= 2;
    let last_idx = hops.len().saturating_sub(1);
    for (idx, hop) in hops.iter().enumerate() {
        let base = if multi {
            format!("{} {}", hop.flag, hop.code)
        } else {
            format!("{} {}", hop.flag, hop.label)
        };
        if idx == last_idx && !hop.ip.is_empty() {
            parts.push(format!("{base} ({})", hop.ip));
        } else {
            parts.push(base);
        }
    }
    if mode == OutboundMode::Global {
        format!("GLOBAL · {}", parts.join(" → "))
    } else {
        parts.join(" → ")
    }
}

/// Renders the symmetric dual-direction vertical bar equalizer waveform
/// (download extending upward in blue, upload extending downward in amber, with soft edge taper).
pub(super) fn render_mirror_waveform(samples: Vec<(u64, u64)>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let dark = theme.mode.is_dark();
    let down_color = theme.chart_1;
    let up_color = theme.chart_2;
    let axis_color = theme.border.opacity(if dark { 0.55 } else { 0.65 });

    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let w = bounds.size.width.as_f32();
            let h = bounds.size.height.as_f32();
            if w < 30.0 || h < 12.0 {
                return;
            }
            let bar_count = 64_usize;
            let stride = w / bar_count as f32;
            let bar_w = (stride * 0.50).clamp(2.0, 3.4);
            let mid_y = bounds.origin.y.as_f32() + h * 0.5;
            let half_h = (h * 0.5 - 2.5).max(5.0);

            window.paint_quad(fill(
                Bounds {
                    origin: point(bounds.origin.x, px(mid_y - 0.5)),
                    size: size(bounds.size.width, px(1.0)),
                },
                axis_color,
            ));

            let max_down = samples
                .iter()
                .map(|(d, _)| *d)
                .max()
                .unwrap_or(0)
                .max(64 * 1024);
            let max_up = samples
                .iter()
                .map(|(_, u)| *u)
                .max()
                .unwrap_or(0)
                .max(32 * 1024);

            for i in 0..bar_count {
                let (down, up) = if samples.len() >= bar_count {
                    samples[samples.len() - bar_count + i]
                } else if samples.len() >= 2 {
                    let pos = (i as f32 / (bar_count - 1) as f32) * (samples.len() - 1) as f32;
                    let idx0 = (pos.floor() as usize).min(samples.len() - 1);
                    let idx1 = (idx0 + 1).min(samples.len() - 1);
                    let frac = pos - idx0 as f32;
                    let (d0, u0) = samples[idx0];
                    let (d1, u1) = samples[idx1];
                    let env = 0.65
                        + 0.35 * ((i as f32 * 0.42).sin() * 0.6 + (i as f32 * 0.19).cos() * 0.4);
                    let d = ((d0 as f32 * (1.0 - frac) + d1 as f32 * frac) * env).max(0.0) as u64;
                    let u = ((u0 as f32 * (1.0 - frac) + u1 as f32 * frac) * env).max(0.0) as u64;
                    (d, u)
                } else if let Some(&(d0, u0)) = samples.first() {
                    let env = 0.55 + 0.45 * (i as f32 * 0.35).sin().abs();
                    ((d0 as f32 * env) as u64, (u0 as f32 * env) as u64)
                } else {
                    (0, 0)
                };

                let edge = (i.min(bar_count - 1 - i) as f32 / 9.0).clamp(0.16, 1.0);
                let norm_down = ((down as f64 / max_down as f64).clamp(0.0, 1.0)).sqrt() as f32;
                let norm_up = ((up as f64 / max_up as f64).clamp(0.0, 1.0)).sqrt() as f32;

                let dh = (2.0 + norm_down * (half_h - 2.0) * edge).clamp(1.8, half_h);
                let uh = (1.8 + norm_up * (half_h - 1.8) * edge * 0.85).clamp(1.6, half_h);

                let x = bounds.origin.x.as_f32() + i as f32 * stride + (stride - bar_w) * 0.5;
                let r = bar_w * 0.5;

                let d_alpha = (0.36 + 0.62 * norm_down) * edge;
                window.paint_quad(
                    fill(
                        Bounds {
                            origin: point(px(x), px(mid_y - dh - 0.8)),
                            size: size(px(bar_w), px(dh)),
                        },
                        down_color.opacity(d_alpha),
                    )
                    .corner_radii(Corners::all(px(r))),
                );

                let u_alpha = (0.30 + 0.66 * norm_up) * edge;
                window.paint_quad(
                    fill(
                        Bounds {
                            origin: point(px(x), px(mid_y + 0.8)),
                            size: size(px(bar_w), px(uh)),
                        },
                        up_color.opacity(u_alpha),
                    )
                    .corner_radii(Corners::all(px(r))),
                );
            }
        },
    )
    .size_full()
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use vela_domain::{Connection, ProxyNode};

    fn sample_geo(
        node: &str,
        ip: &str,
        cc: &str,
        country: &str,
        city: &str,
        lat: f32,
        lon: f32,
    ) -> NodeExitGeo {
        NodeExitGeo {
            node: node.into(),
            ip: ip.into(),
            country_code: cc.into(),
            country: country.into(),
            city: city.into(),
            latitude: lat,
            longitude: lon,
            isp: "Test ISP".into(),
            probed_at: 1_700_000_000,
            fingerprint: "fp".into(),
        }
    }

    #[::core::prelude::v1::test]
    fn uses_objective_exit_ip_location_ignoring_misleading_node_names() {
        let proxies = ProxySnapshot {
            groups: vec![ProxyGroup {
                name: "Proxy".into(),
                kind: "Selector".into(),
                selected: "🇭🇰 香港-但实际在新加坡".into(),
                nodes: vec![ProxyNode {
                    name: "🇭🇰 香港-但实际在新加坡".into(),
                    protocol: "Shadowsocks".into(),
                    delay_ms: Some(18),
                    dialer_proxy: None,
                }],
            }],
        };
        let mut nodes = BTreeMap::new();
        nodes.insert(
            "🇭🇰 香港-但实际在新加坡".into(),
            sample_geo(
                "🇭🇰 香港-但实际在新加坡",
                "198.51.100.33",
                "SG",
                "Singapore",
                "Singapore",
                1.29,
                103.85,
            ),
        );
        let geo = NodeGeoSnapshot {
            origin: Some(sample_geo(
                "__origin__",
                "192.0.2.10",
                "CN",
                "China",
                "Shanghai",
                31.23,
                121.47,
            )),
            nodes,
            ..Default::default()
        };

        let info = resolve_active_exit(OutboundMode::Rule, &proxies, None, &geo, Locale::ZhCn);
        assert_eq!(info.primary_group.as_deref(), Some("Proxy"));
        assert_eq!(info.delay_ms, Some(18));
        assert_eq!(info.flag, "🇸🇬");
        assert_eq!(info.location_label, "Singapore");
        assert_eq!(info.ip.as_deref(), Some("198.51.100.33"));
        assert_eq!(info.coord, Some((103.85, 1.29)));
    }

    #[::core::prelude::v1::test]
    fn unprobed_nodes_never_fabricate_coordinates_from_name() {
        let proxies = ProxySnapshot {
            groups: vec![ProxyGroup {
                name: "Proxy".into(),
                kind: "Selector".into(),
                selected: "🇺🇸 US-West-01".into(),
                nodes: vec![ProxyNode {
                    name: "🇺🇸 US-West-01".into(),
                    protocol: "Shadowsocks".into(),
                    delay_ms: Some(120),
                    dialer_proxy: None,
                }],
            }],
        };
        let geo = NodeGeoSnapshot {
            probing: vec!["🇺🇸 US-West-01".into()],
            ..Default::default()
        };
        let exit = resolve_active_exit(OutboundMode::Rule, &proxies, None, &geo, Locale::En);
        assert_eq!(exit.coord, None);
        let topo = resolve_map_topology(
            OutboundMode::Rule,
            &proxies,
            &ConnectionSnapshot::default(),
            &geo,
            &exit,
            Locale::En,
        );
        assert!(topo.routes.is_empty());
        assert!(topo.probing);
    }

    #[::core::prelude::v1::test]
    fn direct_mode_reports_direct_exit_without_proxy_group() {
        let info = resolve_active_exit(
            OutboundMode::Direct,
            &ProxySnapshot::default(),
            None,
            &NodeGeoSnapshot::default(),
            Locale::En,
        );
        assert!(info.is_direct);
        assert_eq!(info.location_label, "Direct");
    }

    #[::core::prelude::v1::test]
    fn resolves_multi_exit_and_multi_hop_relay_topology_from_measured_ips() {
        let proxies = ProxySnapshot {
            groups: vec![
                ProxyGroup {
                    name: "Proxy".into(),
                    kind: "Selector".into(),
                    selected: "Node-A".into(),
                    nodes: vec![
                        ProxyNode {
                            name: "Node-A".into(),
                            protocol: "Shadowsocks".into(),
                            delay_ms: Some(42),
                            dialer_proxy: None,
                        },
                        ProxyNode {
                            name: "Node-B".into(),
                            protocol: "VLESS".into(),
                            delay_ms: Some(86),
                            dialer_proxy: None,
                        },
                        ProxyNode {
                            name: "Node-C".into(),
                            protocol: "Trojan".into(),
                            delay_ms: Some(165),
                            dialer_proxy: Some("Node-B".into()),
                        },
                    ],
                },
                ProxyGroup {
                    name: "AI".into(),
                    kind: "Relay".into(),
                    selected: "Node-C".into(),
                    nodes: vec![
                        ProxyNode {
                            name: "Node-B".into(),
                            protocol: "VLESS".into(),
                            delay_ms: Some(86),
                            dialer_proxy: None,
                        },
                        ProxyNode {
                            name: "Node-C".into(),
                            protocol: "Trojan".into(),
                            delay_ms: Some(165),
                            dialer_proxy: Some("Node-B".into()),
                        },
                    ],
                },
            ],
        };
        let connections = ConnectionSnapshot {
            active: vec![
                Connection {
                    id: "1".into(),
                    chains: vec!["Development".into(), "Node-A".into()],
                    ..Default::default()
                },
                Connection {
                    id: "2".into(),
                    chains: vec!["Development".into(), "Node-A".into()],
                    ..Default::default()
                },
                Connection {
                    id: "3".into(),
                    chains: vec!["AI".into(), "Node-C".into()],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut nodes = BTreeMap::new();
        nodes.insert(
            "Node-A".into(),
            sample_geo(
                "Node-A",
                "203.0.113.11",
                "HK",
                "Hong Kong",
                "Hong Kong",
                22.32,
                114.17,
            ),
        );
        nodes.insert(
            "Node-B".into(),
            sample_geo(
                "Node-B",
                "203.0.113.22",
                "JP",
                "Japan",
                "Tokyo",
                35.68,
                139.65,
            ),
        );
        nodes.insert(
            "Node-C".into(),
            sample_geo(
                "Node-C",
                "198.51.100.33",
                "SG",
                "Singapore",
                "Singapore",
                1.29,
                103.85,
            ),
        );
        let geo = NodeGeoSnapshot {
            origin: Some(sample_geo(
                "__origin__",
                "192.0.2.10",
                "CN",
                "China",
                "Shanghai",
                31.23,
                121.47,
            )),
            nodes,
            ..Default::default()
        };
        let exit = resolve_active_exit(OutboundMode::Rule, &proxies, None, &geo, Locale::ZhCn);
        let topo = resolve_map_topology(
            OutboundMode::Rule,
            &proxies,
            &connections,
            &geo,
            &exit,
            Locale::ZhCn,
        );
        assert_eq!(topo.routes.len(), 2);
        assert_eq!(topo.routes[0].policy, "Development");
        assert_eq!(topo.routes[0].hops.len(), 1);
        assert_eq!(topo.routes[0].hops[0].code, "HK");
        assert_eq!(topo.routes[0].hops[0].ip, "203.0.113.11");
        assert_eq!(topo.routes[1].policy, "AI");
        let codes: Vec<&str> = topo.routes[1]
            .hops
            .iter()
            .map(|h| h.code.as_str())
            .collect();
        assert_eq!(codes, vec!["JP", "SG"]);
        assert_eq!(
            format_route_hops(topo.mode, &topo.origin_label, &topo.routes[1].hops),
            "Direct → 🇯🇵 JP → 🇸🇬 SG (198.51.100.33)"
        );
        // Global mode must omit Direct origin verification and format as GLOBAL single-exit.
        let global_topo = resolve_map_topology(
            OutboundMode::Global,
            &proxies,
            &connections,
            &geo,
            &exit,
            Locale::ZhCn,
        );
        assert_eq!(global_topo.origin_coord, None);
        assert_eq!(
            format_route_hops(
                global_topo.mode,
                &global_topo.origin_label,
                &global_topo.routes[0].hops
            ),
            "GLOBAL · 🇭🇰 Hong Kong (203.0.113.11)"
        );
    }

    #[::core::prelude::v1::test]
    fn natural_earth_dot_map_and_projection_cover_world_cleanly() {
        let mut land = 0_usize;
        for row in 0..DOT_MAP_ROWS {
            for col in 0..DOT_MAP_COLS {
                if dot_map_is_land(row, col) {
                    land += 1;
                }
            }
        }
        assert!(
            land > 3000 && land < 3600,
            "unexpected land dot count: {land}"
        );
        let (u_hk, v_hk) = project_natural_earth(114.2, 22.3);
        assert!((0.75..0.85).contains(&u_hk));
        assert!((0.35..0.45).contains(&v_hk));
        let (u_us, v_us) = project_natural_earth(-118.2, 35.0);
        assert!((0.12..0.24).contains(&u_us));
        assert!((0.25..0.38).contains(&v_us));
    }

    #[::core::prelude::v1::test]
    fn rect_segment_intersection_detects_crossings_and_clearance() {
        let rect = RectF {
            x0: 100.0,
            y0: 100.0,
            x1: 200.0,
            y1: 124.0,
        };
        // Diagonal segment slicing right through the pill.
        assert!(rect.intersects_segment((80.0, 90.0), (220.0, 140.0), 0.0));
        // Parallel segment grazing within 6px clearance pad.
        assert!(rect.intersects_segment((90.0, 96.0), (210.0, 96.0), 6.0));
        assert!(!rect.intersects_segment((90.0, 96.0), (210.0, 96.0), 2.0));
        // Distant segment completely clear of the pill.
        assert!(!rect.intersects_segment((10.0, 10.0), (60.0, 40.0), 6.0));
        // Nearest point clamping for leader lines.
        assert_eq!(rect.nearest_point((150.0, 80.0)), (150.0, 100.0));
        assert_eq!(rect.nearest_point((80.0, 110.0)), (100.0, 110.0));
    }
}
