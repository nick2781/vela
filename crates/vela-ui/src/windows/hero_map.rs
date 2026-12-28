use crate::{
    i18n::{Locale, Text, t},
    tokens::text,
};
use gpui_kit::{component::ActiveTheme, *};
use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};
use vela_domain::{
    ConnectionSnapshot, EgressReport, OutboundMode, ProxyGroup, ProxyNode, ProxySnapshot, VelaError,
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

#[derive(Clone, Copy, Debug)]
struct RegionDef {
    code: &'static str,
    flag: &'static str,
    name_en: &'static str,
    name_zh: &'static str,
    lon: f32,
    lat: f32,
    tokens: &'static [&'static str],
}

const REGIONS: &[RegionDef] = &[
    RegionDef {
        code: "HK",
        flag: "🇭🇰",
        name_en: "Hong Kong",
        name_zh: "香港",
        lon: 114.2,
        lat: 22.3,
        tokens: &["🇭🇰", "香港", "hong kong", "hongkong", "hk"],
    },
    RegionDef {
        code: "TW",
        flag: "🇹🇼",
        name_en: "Taiwan",
        name_zh: "台湾",
        lon: 121.5,
        lat: 25.0,
        tokens: &["🇹🇼", "台湾", "台北", "taiwan", "taipei", "tw"],
    },
    RegionDef {
        code: "JP",
        flag: "🇯🇵",
        name_en: "Japan",
        name_zh: "日本",
        lon: 139.7,
        lat: 35.7,
        tokens: &[
            "🇯🇵", "日本", "东京", "大阪", "japan", "tokyo", "osaka", "jp",
        ],
    },
    RegionDef {
        code: "SG",
        flag: "🇸🇬",
        name_en: "Singapore",
        name_zh: "新加坡",
        lon: 103.8,
        lat: 1.35,
        tokens: &["🇸🇬", "新加坡", "狮城", "singapore", "sg"],
    },
    RegionDef {
        code: "KR",
        flag: "🇰🇷",
        name_en: "South Korea",
        name_zh: "韩国",
        lon: 127.0,
        lat: 37.5,
        tokens: &["🇰🇷", "韩国", "首尔", "korea", "seoul", "kr"],
    },
    RegionDef {
        code: "US",
        flag: "🇺🇸",
        name_en: "United States",
        name_zh: "美国",
        lon: -118.2,
        lat: 35.0,
        tokens: &[
            "🇺🇸",
            "美国",
            "洛杉矶",
            "硅谷",
            "圣何塞",
            "西雅图",
            "纽约",
            "united states",
            "usa",
            "los angeles",
            "san jose",
            "silicon",
            "seattle",
            "new york",
            "dallas",
            "chicago",
            "us",
        ],
    },
    RegionDef {
        code: "UK",
        flag: "🇬🇧",
        name_en: "United Kingdom",
        name_zh: "英国",
        lon: -0.1,
        lat: 51.5,
        tokens: &["🇬🇧", "英国", "伦敦", "united kingdom", "london", "uk", "gb"],
    },
    RegionDef {
        code: "DE",
        flag: "🇩🇪",
        name_en: "Germany",
        name_zh: "德国",
        lon: 8.7,
        lat: 50.1,
        tokens: &["🇩🇪", "德国", "法兰克福", "germany", "frankfurt", "de"],
    },
    RegionDef {
        code: "FR",
        flag: "🇫🇷",
        name_en: "France",
        name_zh: "法国",
        lon: 2.35,
        lat: 48.8,
        tokens: &["🇫🇷", "法国", "巴黎", "france", "paris", "fr"],
    },
    RegionDef {
        code: "NL",
        flag: "🇳🇱",
        name_en: "Netherlands",
        name_zh: "荷兰",
        lon: 4.9,
        lat: 52.4,
        tokens: &["🇳🇱", "荷兰", "阿姆斯特丹", "netherlands", "amsterdam", "nl"],
    },
    RegionDef {
        code: "CA",
        flag: "🇨🇦",
        name_en: "Canada",
        name_zh: "加拿大",
        lon: -79.4,
        lat: 45.5,
        tokens: &[
            "🇨🇦",
            "加拿大",
            "多伦多",
            "温哥华",
            "canada",
            "toronto",
            "vancouver",
            "ca",
        ],
    },
    RegionDef {
        code: "AU",
        flag: "🇦🇺",
        name_en: "Australia",
        name_zh: "澳大利亚",
        lon: 151.2,
        lat: -33.9,
        tokens: &[
            "🇦🇺",
            "澳大利亚",
            "澳洲",
            "悉尼",
            "australia",
            "sydney",
            "au",
        ],
    },
    RegionDef {
        code: "IN",
        flag: "🇮🇳",
        name_en: "India",
        name_zh: "印度",
        lon: 72.9,
        lat: 19.1,
        tokens: &["🇮🇳", "印度", "孟买", "india", "mumbai", "in"],
    },
    RegionDef {
        code: "RU",
        flag: "🇷🇺",
        name_en: "Russia",
        name_zh: "俄罗斯",
        lon: 37.6,
        lat: 55.7,
        tokens: &["🇷🇺", "俄罗斯", "莫斯科", "russia", "moscow", "ru"],
    },
    RegionDef {
        code: "TR",
        flag: "🇹🇷",
        name_en: "Turkey",
        name_zh: "土耳其",
        lon: 29.0,
        lat: 41.0,
        tokens: &["🇹🇷", "土耳其", "伊斯坦布尔", "turkey", "istanbul", "tr"],
    },
    RegionDef {
        code: "BR",
        flag: "🇧🇷",
        name_en: "Brazil",
        name_zh: "巴西",
        lon: -46.6,
        lat: -23.5,
        tokens: &["🇧🇷", "巴西", "圣保罗", "brazil", "sao paulo", "br"],
    },
    RegionDef {
        code: "AE",
        flag: "🇦🇪",
        name_en: "UAE",
        name_zh: "阿联酋",
        lon: 55.3,
        lat: 25.2,
        tokens: &["🇦🇪", "阿联酋", "迪拜", "dubai", "uae", "ae"],
    },
    RegionDef {
        code: "MY",
        flag: "🇲🇾",
        name_en: "Malaysia",
        name_zh: "马来西亚",
        lon: 101.7,
        lat: 3.1,
        tokens: &["🇲🇾", "马来西亚", "马来", "吉隆坡", "malaysia", "my"],
    },
    RegionDef {
        code: "TH",
        flag: "🇹🇭",
        name_en: "Thailand",
        name_zh: "泰国",
        lon: 100.5,
        lat: 13.7,
        tokens: &["🇹🇭", "泰国", "曼谷", "thailand", "bangkok", "th"],
    },
    RegionDef {
        code: "VN",
        flag: "🇻🇳",
        name_en: "Vietnam",
        name_zh: "越南",
        lon: 106.7,
        lat: 10.8,
        tokens: &["🇻🇳", "越南", "胡志明", "河内", "vietnam", "vn"],
    },
    RegionDef {
        code: "PH",
        flag: "🇵🇭",
        name_en: "Philippines",
        name_zh: "菲律宾",
        lon: 121.0,
        lat: 14.6,
        tokens: &["🇵🇭", "菲律宾", "马尼拉", "philippines", "manila", "ph"],
    },
    RegionDef {
        code: "CH",
        flag: "🇨🇭",
        name_en: "Switzerland",
        name_zh: "瑞士",
        lon: 8.5,
        lat: 47.4,
        tokens: &["🇨🇭", "瑞士", "苏黎世", "switzerland", "zurich", "ch"],
    },
    RegionDef {
        code: "SE",
        flag: "🇸🇪",
        name_en: "Sweden",
        name_zh: "瑞典",
        lon: 18.1,
        lat: 59.3,
        tokens: &["🇸🇪", "瑞典", "斯德哥尔摩", "sweden", "stockholm", "se"],
    },
    RegionDef {
        code: "IE",
        flag: "🇮🇪",
        name_en: "Ireland",
        name_zh: "爱尔兰",
        lon: -6.3,
        lat: 53.3,
        tokens: &["🇮🇪", "爱尔兰", "都柏林", "ireland", "dublin", "ie"],
    },
    RegionDef {
        code: "IT",
        flag: "🇮🇹",
        name_en: "Italy",
        name_zh: "意大利",
        lon: 9.2,
        lat: 45.5,
        tokens: &["🇮🇹", "意大利", "米兰", "italy", "milan", "it"],
    },
    RegionDef {
        code: "ES",
        flag: "🇪🇸",
        name_en: "Spain",
        name_zh: "西班牙",
        lon: -3.7,
        lat: 40.4,
        tokens: &["🇪🇸", "西班牙", "马德里", "spain", "madrid", "es"],
    },
    RegionDef {
        code: "MO",
        flag: "🇲🇴",
        name_en: "Macau",
        name_zh: "澳门",
        lon: 113.5,
        lat: 22.2,
        tokens: &["🇲🇴", "澳门", "macau", "macao", "mo"],
    },
    RegionDef {
        code: "CN",
        flag: "🇨🇳",
        name_en: "China",
        name_zh: "中国",
        lon: 116.4,
        lat: 35.0,
        tokens: &["🇨🇳", "中国", "北京", "上海", "广州", "深圳", "china", "cn"],
    },
];

#[derive(Clone, Debug)]
pub(super) struct ActiveExitInfo {
    pub primary_group: Option<String>,
    pub leaf_node: Option<String>,
    pub delay_ms: Option<u32>,
    pub flag: &'static str,
    pub location_label: String,
    pub coord: Option<(f32, f32)>,
    pub is_direct: bool,
}

#[derive(Clone, Debug)]
pub(super) struct RouteHop {
    pub code: &'static str,
    pub flag: &'static str,
    pub label: String,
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
    pub origin_label: String,
    pub origin_coord: (f32, f32),
    pub routes: Vec<GeoRoute>,
    pub is_direct_only: bool,
    pub direct_label: String,
}

fn token_matches(haystack_lower: &str, token: &str) -> bool {
    if token.len() == 2 && token.is_ascii() {
        let bytes = haystack_lower.as_bytes();
        let needle = token.as_bytes();
        let mut idx = 0;
        while idx + 2 <= bytes.len() {
            if &bytes[idx..idx + 2] == needle {
                let left_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphabetic();
                let right_ok = idx + 2 == bytes.len() || !bytes[idx + 2].is_ascii_alphabetic();
                if left_ok && right_ok {
                    return true;
                }
            }
            idx += 1;
        }
        false
    } else {
        haystack_lower.contains(token)
    }
}

fn match_region(text: &str) -> Option<&'static RegionDef> {
    let lower = text.to_lowercase();
    REGIONS
        .iter()
        .find(|region| region.tokens.iter().any(|tok| token_matches(&lower, tok)))
}

fn region_to_hop(region: &'static RegionDef, delay_ms: Option<u32>, is_zh: bool) -> RouteHop {
    RouteHop {
        code: region.code,
        flag: region.flag,
        label: if is_zh {
            region.name_zh
        } else {
            region.name_en
        }
        .to_owned(),
        coord: (region.lon, region.lat),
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

fn nodes_to_geo_hops(proxies: &ProxySnapshot, node_names: &[String], is_zh: bool) -> Vec<RouteHop> {
    let mut hops: Vec<RouteHop> = Vec::new();
    for name in node_names {
        let Some(region) = match_region(name) else {
            continue;
        };
        let delay = lookup_node_delay(proxies, name);
        if let Some(last) = hops.last_mut()
            && last.code == region.code
        {
            if delay.is_some() {
                last.delay_ms = delay;
            }
            continue;
        }
        hops.push(region_to_hop(region, delay, is_zh));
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
    locale: Locale,
) -> ActiveExitInfo {
    let is_zh = matches!(locale, Locale::ZhCn);
    if mode == OutboundMode::Direct {
        let direct_loc = egress
            .and_then(|res| res.as_ref().ok())
            .and_then(|rep| rep.direct_address.as_ref().ok())
            .map(|addr| addr.location.clone())
            .filter(|loc| !loc.trim().is_empty());
        let matched = direct_loc.as_deref().and_then(match_region);
        return ActiveExitInfo {
            primary_group: None,
            leaf_node: Some(t(locale, Text::Direct).to_owned()),
            delay_ms: egress
                .and_then(|res| res.as_ref().ok())
                .and_then(|rep| rep.direct_address.as_ref().ok())
                .map(|addr| addr.elapsed_ms as u32),
            flag: matched.map_or("🌐", |r| r.flag),
            location_label: direct_loc.unwrap_or_else(|| {
                if is_zh {
                    "直连出口".into()
                } else {
                    "Direct".into()
                }
            }),
            coord: matched.map(|r| (r.lon, r.lat)).or(Some((116.4, 35.0))),
            is_direct: true,
        };
    }

    let primary = primary_selectable_group(proxies);
    let primary_group = primary.map(|g| g.name.clone());
    let selected_entry = primary
        .map(|g| g.selected.clone())
        .filter(|s| !s.trim().is_empty());
    let (leaf_node, node_delay) = primary
        .map(|g| resolve_leaf(proxies, g))
        .unwrap_or((None, None));

    let is_direct = leaf_node
        .as_deref()
        .is_some_and(|name| name.eq_ignore_ascii_case("direct"));

    let egress_addr = egress.and_then(|res| res.as_ref().ok()).and_then(|rep| {
        if is_direct {
            rep.direct_address.as_ref().ok()
        } else {
            rep.address.as_ref().ok()
        }
    });

    let region = leaf_node
        .as_deref()
        .and_then(match_region)
        .or_else(|| selected_entry.as_deref().and_then(match_region))
        .or_else(|| egress_addr.and_then(|addr| match_region(&addr.location)));

    let delay_ms = node_delay.or_else(|| egress_addr.map(|addr| addr.elapsed_ms as u32));

    if let Some(r) = region {
        ActiveExitInfo {
            primary_group,
            leaf_node,
            delay_ms,
            flag: r.flag,
            location_label: if is_zh { r.name_zh } else { r.name_en }.to_owned(),
            coord: Some((r.lon, r.lat)),
            is_direct,
        }
    } else if let Some(addr) = egress_addr
        && !addr.location.trim().is_empty()
    {
        ActiveExitInfo {
            primary_group,
            leaf_node,
            delay_ms,
            flag: "🌐",
            location_label: addr.location.clone(),
            coord: Some((114.2, 22.3)),
            is_direct,
        }
    } else {
        ActiveExitInfo {
            primary_group,
            leaf_node,
            delay_ms,
            flag: "🌐",
            location_label: if is_direct {
                t(locale, Text::Direct).to_owned()
            } else if is_zh {
                "自动路由".into()
            } else {
                "Auto Route".into()
            },
            coord: Some((114.2, 22.3)),
            is_direct,
        }
    }
}

/// Resolves the live multi-exit & multi-hop geographic routing topology (`A → Exit`, `A → B → SG`,
/// `A → B → HK`) from active connections, `Relay` groups, and `dialer-proxy` chains.
pub(super) fn resolve_map_topology(
    mode: OutboundMode,
    proxies: &ProxySnapshot,
    connections: &ConnectionSnapshot,
    egress: Option<&Result<EgressReport, VelaError>>,
    primary_exit: &ActiveExitInfo,
    locale: Locale,
) -> MapTopology {
    let is_zh = matches!(locale, Locale::ZhCn);
    let direct_loc = egress
        .and_then(|res| res.as_ref().ok())
        .and_then(|rep| rep.direct_address.as_ref().ok())
        .map(|addr| addr.location.clone())
        .filter(|loc| !loc.trim().is_empty());
    let origin_region = direct_loc.as_deref().and_then(match_region);
    let origin_coord = origin_region
        .map(|r| (r.lon, r.lat))
        .unwrap_or((118.8, 32.0));
    let origin_label = if is_zh { "本机" } else { "Local" }.to_owned();
    let direct_label = if is_zh {
        format!(
            "{} {}",
            origin_region.map_or("🌐", |r| r.flag),
            direct_loc.as_deref().unwrap_or("直连出口")
        )
    } else {
        format!(
            "{} {}",
            origin_region.map_or("🌐", |r| r.flag),
            direct_loc.as_deref().unwrap_or("Direct")
        )
    };

    if mode == OutboundMode::Direct || primary_exit.is_direct {
        return MapTopology {
            origin_label,
            origin_coord,
            routes: Vec::new(),
            is_direct_only: true,
            direct_label,
        };
    }

    // Global mode: single route from the primary selector (preserving Relay / dialer-proxy hops).
    if mode == OutboundMode::Global {
        let mut expanded = Vec::new();
        if let Some(group) = primary_selectable_group(proxies) {
            let mut visited = HashSet::new();
            expand_proxy_target(proxies, &group.name, &mut visited, &mut expanded);
        }
        let mut hops = nodes_to_geo_hops(proxies, &expanded, is_zh);
        if hops.is_empty()
            && let Some(coord) = primary_exit.coord
        {
            hops.push(RouteHop {
                code: "EXIT",
                flag: primary_exit.flag,
                label: primary_exit.location_label.clone(),
                coord,
                delay_ms: primary_exit.delay_ms,
            });
        }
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
            origin_label,
            origin_coord,
            routes,
            is_direct_only: false,
            direct_label,
        };
    }

    // Rule mode: aggregate real geographic paths from active connections first.
    struct AggRoute {
        policy_counts: HashMap<String, usize>,
        hops: Vec<RouteHop>,
        connections: usize,
    }

    let mut aggregated: HashMap<Vec<&'static str>, AggRoute> = HashMap::new();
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

        // Extract hop chain from `conn.chains`: skip pure group names that resolve to regions via
        // later elements, expand Relay groups and dialer-proxy chains cleanly.
        let mut leaf_names: Vec<String> = Vec::new();
        let mut visited = HashSet::new();
        for (idx, seg) in conn.chains.iter().enumerate() {
            let is_group = proxies.groups.iter().any(|g| g.name == *seg);
            if idx == 0 && is_group && conn.chains.len() > 1 {
                // Policy group prefix; concrete hop nodes follow in `conn.chains`.
                continue;
            }
            expand_proxy_target(proxies, seg, &mut visited, &mut leaf_names);
        }
        let hops = nodes_to_geo_hops(proxies, &leaf_names, is_zh);
        if hops.is_empty() {
            continue;
        }

        let key: Vec<&'static str> = hops.iter().map(|h| h.code).collect();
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

    // Idle fallback: if no active proxy connections yet, preview distinct configured group exits.
    if routes.is_empty() {
        let mut seen_keys: HashSet<Vec<&'static str>> = HashSet::new();
        for group in &proxies.groups {
            let mut expanded = Vec::new();
            let mut visited = HashSet::new();
            expand_proxy_target(proxies, &group.name, &mut visited, &mut expanded);
            let hops = nodes_to_geo_hops(proxies, &expanded, is_zh);
            if hops.is_empty() {
                continue;
            }
            let key: Vec<&'static str> = hops.iter().map(|h| h.code).collect();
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

    // Fallback to primary_exit if still empty.
    if routes.is_empty()
        && let Some(coord) = primary_exit.coord
    {
        routes.push(GeoRoute {
            policy: primary_exit
                .primary_group
                .clone()
                .unwrap_or_else(|| "Proxy".into()),
            hops: vec![RouteHop {
                code: "EXIT",
                flag: primary_exit.flag,
                label: primary_exit.location_label.clone(),
                coord,
                delay_ms: primary_exit.delay_ms,
            }],
            connections: 0,
            is_primary: true,
            color_idx: 0,
        });
    }

    // Sort: highest connection count first, then primary exit match, then shorter/deterministic.
    let primary_region_code = primary_exit
        .leaf_node
        .as_deref()
        .and_then(match_region)
        .map(|r| r.code);
    routes.sort_by(|a, b| {
        b.connections
            .cmp(&a.connections)
            .then_with(|| {
                let a_match =
                    primary_region_code.is_some_and(|c| a.hops.last().is_some_and(|h| h.code == c));
                let b_match =
                    primary_region_code.is_some_and(|c| b.hops.last().is_some_and(|h| h.code == c));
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
        origin_label,
        origin_coord,
        routes,
        is_direct_only: false,
        direct_label,
    }
}

pub(super) fn route_accent(color_idx: usize, connected: bool, cx: &App) -> Hsla {
    let theme = cx.theme();
    if !connected {
        return theme.muted_foreground;
    }
    match color_idx {
        0 => theme.chart_1,
        1 => theme.chart_3,
        2 => theme.chart_2,
        _ => theme.chart_4,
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
    connected: bool,
    has_legend: bool,
    is_mock: bool,
    locale: Locale,
    anim_epoch: Instant,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme();
    let dark = theme.mode.is_dark();
    let is_zh = matches!(locale, Locale::ZhCn);
    let base_dot_color = theme.foreground;
    let base_alpha = if dark { 0.24_f32 } else { 0.23_f32 };
    let origin_color = if connected {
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
        theme.background.opacity(0.90)
    } else {
        theme.group_box.opacity(0.96)
    };
    let label_fg = theme.foreground;
    let route_colors: Vec<Hsla> = (0..4).map(|i| route_accent(i, connected, cx)).collect();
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

            let origin_pt = project(topology.origin_coord);

            // Collect unique final exits (with strongest route color/priority) and transit-only hops.
            struct ExitMarker {
                code: &'static str,
                pt: (f32, f32),
                color: Hsla,
                is_primary: bool,
                pill_text: String,
            }
            struct TransitMarker {
                pt: (f32, f32),
                color: Hsla,
                pill_text: String,
            }

            let mut exits: Vec<ExitMarker> = Vec::new();
            let mut exit_codes: HashSet<&'static str> = HashSet::new();
            for route in &topology.routes {
                if let Some(last) = route.hops.last()
                    && exit_codes.insert(last.code)
                {
                    let color = route_colors[route.color_idx.min(route_colors.len() - 1)];
                    let pill_text = match last.delay_ms {
                        Some(ms) => format!("{} {} · {} ms", last.flag, last.label, ms),
                        None => format!("{} {}", last.flag, last.label),
                    };
                    exits.push(ExitMarker {
                        code: last.code,
                        pt: project(last.coord),
                        color,
                        is_primary: route.is_primary,
                        pill_text,
                    });
                }
            }

            let mut transits: Vec<TransitMarker> = Vec::new();
            let mut transit_codes: HashSet<&'static str> = HashSet::new();
            for route in &topology.routes {
                if route.hops.len() >= 2 {
                    let color = route_colors[route.color_idx.min(route_colors.len() - 1)];
                    for hop in &route.hops[..route.hops.len() - 1] {
                        if !exit_codes.contains(hop.code) && transit_codes.insert(hop.code) {
                            let tag = if is_zh { "中转" } else { "Relay" };
                            transits.push(TransitMarker {
                                pt: project(hop.coord),
                                color,
                                pill_text: format!("{} {} {}", hop.flag, hop.code, tag),
                            });
                        }
                    }
                }
            }

            // 1) Soft atmospheric radial blooms behind active exits (or direct origin).
            if topology.is_direct_only || exits.is_empty() {
                for (r, alpha) in [
                    (46.0_f32, if dark { 0.055 } else { 0.045 }),
                    (26.0_f32, if dark { 0.11 } else { 0.09 }),
                    (13.0_f32, if dark { 0.18 } else { 0.14 }),
                ] {
                    window.paint_quad(
                        fill(
                            Bounds {
                                origin: point(px(origin_pt.0 - r), px(origin_pt.1 - r)),
                                size: size(px(r * 2.0), px(r * 2.0)),
                            },
                            origin_color.opacity(alpha),
                        )
                        .corner_radii(Corners::all(px(r))),
                    );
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
                        let d = (px_pos - origin_pt.0).hypot(py_pos - origin_pt.1);
                        if d < glow_radius {
                            best_glow = Some((1.0 - d / glow_radius, origin_color));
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

            // 3) Curved Bezier geo-route arcs with continuous directional flow animation:
            // marching dashed transit legs (`A → B`), glowing solid landing legs (`B → SG` /
            // `A → HK`), and luminous tapered flow comets gliding along the full multi-hop path.
            let elapsed_secs = anim_epoch.elapsed().as_secs_f32();
            if connected && !topology.routes.is_empty() {
                window.request_animation_frame();
            }
            let dash_phase = elapsed_secs * 0.55;
            let mut drawn_transit_legs: HashSet<(&'static str, &'static str)> = HashSet::new();
            for (route_idx, route) in topology.routes.iter().enumerate() {
                let color = route_colors[route.color_idx.min(route_colors.len() - 1)];
                let mut prev_code: &'static str = "__ORIGIN__";
                let mut prev_pt = origin_pt;
                let last_idx = route.hops.len().saturating_sub(1);
                let mut full_path: Vec<(f32, f32)> = Vec::new();

                for (idx, hop) in route.hops.iter().enumerate() {
                    let next_pt = project(hop.coord);
                    let dist = (next_pt.0 - prev_pt.0).hypot(next_pt.1 - prev_pt.1);
                    if dist >= 6.0 {
                        let pts = quad_bezier_points(prev_pt, next_pt, 28);
                        if idx < last_idx {
                            if drawn_transit_legs.insert((prev_code, hop.code)) {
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
                    prev_code = hop.code;
                    prev_pt = next_pt;
                }

                // Luminous directional flow comets gliding along the entire multi-hop path.
                if connected && full_path.len() >= 2 {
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

            // 4) Origin anchor `A` (local Mac / direct point).
            if topology.is_direct_only || exits.is_empty() {
                paint_circle_ring(
                    window,
                    origin_pt.0,
                    origin_pt.1,
                    19.0,
                    1.0,
                    origin_color.opacity(if dark { 0.30 } else { 0.25 }),
                );
                paint_circle_ring(
                    window,
                    origin_pt.0,
                    origin_pt.1,
                    10.0,
                    1.15,
                    origin_color.opacity(if dark { 0.64 } else { 0.54 }),
                );
                let halo_r = 4.6_f32;
                window.paint_quad(
                    fill(
                        Bounds {
                            origin: point(px(origin_pt.0 - halo_r), px(origin_pt.1 - halo_r)),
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
                            origin: point(px(origin_pt.0 - core_r), px(origin_pt.1 - core_r)),
                            size: size(px(core_r * 2.0), px(core_r * 2.0)),
                        },
                        hsla(0., 0., 1., 0.98),
                    )
                    .corner_radii(Corners::all(px(core_r))),
                );
            } else {
                // Subtle origin anchor dot `A`.
                let ring_r = 5.5_f32;
                window.paint_quad(
                    fill(
                        Bounds {
                            origin: point(px(origin_pt.0 - ring_r), px(origin_pt.1 - ring_r)),
                            size: size(px(ring_r * 2.0), px(ring_r * 2.0)),
                        },
                        origin_color.opacity(if dark { 0.22 } else { 0.18 }),
                    )
                    .corner_radii(Corners::all(px(ring_r))),
                );
                let dot_r = 2.8_f32;
                window.paint_quad(
                    fill(
                        Bounds {
                            origin: point(px(origin_pt.0 - dot_r), px(origin_pt.1 - dot_r)),
                            size: size(px(dot_r * 2.0), px(dot_r * 2.0)),
                        },
                        origin_color.opacity(0.92),
                    )
                    .corner_radii(Corners::all(px(dot_r))),
                );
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

            // 6) Final exit sonar beacons (with gentle breathing ripple when connected).
            for (exit_idx, exit) in exits.iter().enumerate() {
                if connected {
                    let pulse_t = (elapsed_secs * 0.42 + exit_idx as f32 * 0.31).rem_euclid(1.0);
                    let max_r = if exit.is_primary { 28.0_f32 } else { 19.0_f32 };
                    let pulse_r = 7.0 + pulse_t * (max_r - 7.0);
                    let pulse_a =
                        (1.0 - pulse_t) * (1.0 - pulse_t) * if dark { 0.52 } else { 0.44 };
                    paint_circle_ring(
                        window,
                        exit.pt.0,
                        exit.pt.1,
                        pulse_r,
                        1.1,
                        exit.color.opacity(pulse_a),
                    );
                }
                if exit.is_primary {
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
            // Reserve bottom-center status pill zone.
            occupied.push(RectF {
                x0: ox + w * 0.5 - 145.0,
                y0: oy + h - 56.0,
                x1: ox + w * 0.5 + 145.0,
                y1: oy + h,
            });
            // Reserve bottom-left active route legend zone when visible.
            if has_legend {
                occupied.push(RectF {
                    x0: ox,
                    y0: oy + h - 108.0,
                    x1: ox + 275.0,
                    y1: oy + h,
                });
            }
            // Reserve top-right demo notice pill zone.
            if is_mock {
                occupied.push(RectF {
                    x0: ox + w - 220.0,
                    y0: oy,
                    x1: ox + w,
                    y1: oy + 42.0,
                });
            }
            if !topology.is_direct_only && !exits.is_empty() {
                for exit in &exits {
                    occupied.push(RectF {
                        x0: exit.pt.0 - 9.0,
                        y0: exit.pt.1 - 9.0,
                        x1: exit.pt.0 + 9.0,
                        y1: exit.pt.1 + 9.0,
                    });
                }
                for transit in &transits {
                    occupied.push(RectF {
                        x0: transit.pt.0 - 8.0,
                        y0: transit.pt.1 - 8.0,
                        x1: transit.pt.0 + 8.0,
                        y1: transit.pt.1 + 8.0,
                    });
                }
            }

            let mut paint_pill = |anchor: (f32, f32),
                                  label: &str,
                                  border_color: Hsla,
                                  is_primary: bool,
                                  is_transit: bool| {
                let mut font = window.text_style().font();
                font.weight = if is_primary {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                };
                let font_size = if is_transit {
                    text::BADGE
                } else {
                    text::CAPTION
                };
                let line_h = if is_transit { px(13.0) } else { px(15.0) };
                let shaped = window.text_system().shape_line(
                    SharedString::from(label.to_owned()),
                    font_size,
                    &[TextRun {
                        len: label.len(),
                        font,
                        color: label_fg,
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    }],
                    None,
                );
                let text_w = shaped.width.as_f32();
                let pill_px = if is_transit { 7.0_f32 } else { 8.5_f32 };
                let pill_py = if is_transit { 2.5_f32 } else { 3.2_f32 };
                let pill_w = text_w + pill_px * 2.0;
                let pill_h = line_h.as_f32() + pill_py * 2.0;

                let gap = if is_primary { 21.0 } else { 15.0 };
                let candidates = [
                    (anchor.0 - pill_w * 0.5, anchor.1 + gap),          // Below
                    (anchor.0 + gap, anchor.1 - pill_h * 0.5),          // Right
                    (anchor.0 - pill_w - gap, anchor.1 - pill_h * 0.5), // Left
                    (anchor.0 - pill_w * 0.5, anchor.1 - pill_h - gap), // Above
                    (anchor.0 + 13.0, anchor.1 + 13.0),                 // Below-Right
                    (anchor.0 - pill_w - 13.0, anchor.1 + 13.0),        // Below-Left
                    (anchor.0 + 13.0, anchor.1 - pill_h - 13.0),        // Above-Right
                    (anchor.0 - pill_w - 13.0, anchor.1 - pill_h - 13.0), // Above-Left
                ];

                let min_x = ox + 12.0;
                let max_x = (ox + w - 12.0 - pill_w).max(min_x);
                let min_y = oy + 10.0;
                let max_y = (oy + h - 12.0 - pill_h).max(min_y);

                let mut chosen: Option<RectF> = None;
                for (cx_pos, cy_pos) in candidates {
                    let x0 = cx_pos.clamp(min_x, max_x);
                    let y0 = cy_pos.clamp(min_y, max_y);
                    let rect = RectF {
                        x0,
                        y0,
                        x1: x0 + pill_w,
                        y1: y0 + pill_h,
                    };
                    if !occupied.iter().any(|o| rect.intersects(*o, 5.0)) {
                        chosen = Some(rect);
                        break;
                    }
                }
                let Some(rect) = chosen.or_else(|| {
                    if is_transit {
                        None
                    } else {
                        let x0 = (anchor.0 - pill_w * 0.5).clamp(min_x, max_x);
                        let y0 = (anchor.1 + gap).clamp(min_y, max_y);
                        Some(RectF {
                            x0,
                            y0,
                            x1: x0 + pill_w,
                            y1: y0 + pill_h,
                        })
                    }
                }) else {
                    return;
                };
                occupied.push(rect);

                let pill_bounds = Bounds {
                    origin: point(px(rect.x0), px(rect.y0)),
                    size: size(px(pill_w), px(pill_h)),
                };
                window.paint_quad(
                    fill(pill_bounds, label_bg)
                        .corner_radii(Corners::all(px(if is_transit { 5.5 } else { 7.0 })))
                        .border_widths(Edges::all(px(1.0)))
                        .border_color(border_color.opacity(if dark {
                            if is_primary { 0.50 } else { 0.38 }
                        } else if is_primary {
                            0.42
                        } else {
                            0.32
                        })),
                );
                let _ = shaped.paint(
                    point(px(rect.x0 + pill_px), px(rect.y0 + pill_py)),
                    line_h,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            };

            if topology.is_direct_only || exits.is_empty() {
                paint_pill(origin_pt, &topology.direct_label, origin_color, true, false);
            } else {
                for exit in &exits {
                    let _ = exit.code;
                    paint_pill(exit.pt, &exit.pill_text, exit.color, exit.is_primary, false);
                }
                for transit in &transits {
                    paint_pill(transit.pt, &transit.pill_text, transit.color, false, true);
                }
            }
        },
    )
    .size_full()
    .into_any_element()
}

/// Formats a compact human-readable route path string such as
/// `本机 → 🇭🇰 香港` or `本机 → 🇯🇵 JP → 🇸🇬 SG`.
pub(super) fn format_route_hops(origin_label: &str, hops: &[RouteHop]) -> String {
    let mut parts = Vec::with_capacity(hops.len() + 1);
    parts.push(origin_label.to_owned());
    let multi = hops.len() >= 2;
    for hop in hops {
        if multi {
            parts.push(format!("{} {}", hop.flag, hop.code));
        } else {
            parts.push(format!("{} {}", hop.flag, hop.label));
        }
    }
    parts.join(" → ")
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
    use vela_domain::{Connection, ProxyNode};

    #[::core::prelude::v1::test]
    fn resolves_nested_proxy_group_and_region_keywords() {
        let proxies = ProxySnapshot {
            groups: vec![
                ProxyGroup {
                    name: "Proxy".into(),
                    kind: "Selector".into(),
                    selected: "Auto".into(),
                    nodes: vec![ProxyNode {
                        name: "Auto".into(),
                        protocol: "URLTest".into(),
                        delay_ms: None,
                        dialer_proxy: None,
                    }],
                },
                ProxyGroup {
                    name: "Auto".into(),
                    kind: "URLTest".into(),
                    selected: "🇭🇰 香港-1x-高速".into(),
                    nodes: vec![ProxyNode {
                        name: "🇭🇰 香港-1x-高速".into(),
                        protocol: "Shadowsocks".into(),
                        delay_ms: Some(18),
                        dialer_proxy: None,
                    }],
                },
            ],
        };

        let info = resolve_active_exit(OutboundMode::Rule, &proxies, None, Locale::ZhCn);
        assert_eq!(info.primary_group.as_deref(), Some("Proxy"));
        assert_eq!(info.leaf_node.as_deref(), Some("🇭🇰 香港-1x-高速"));
        assert_eq!(info.delay_ms, Some(18));
        assert_eq!(info.location_label, "香港");
        assert!(!info.is_direct);
    }

    #[::core::prelude::v1::test]
    fn two_letter_iso_codes_do_not_false_match_substrings() {
        assert_eq!(
            match_region("Cloudflare Custom").map(|r| r.name_en),
            None,
            "`us` inside `Custom` must not trigger United States"
        );
        assert_eq!(
            match_region("US-West-01").map(|r| r.name_en),
            Some("United States")
        );
        assert_eq!(
            match_region("JP_Tokyo_02").map(|r| r.name_en),
            Some("Japan")
        );
    }

    #[::core::prelude::v1::test]
    fn direct_mode_reports_direct_exit_without_proxy_group() {
        let info = resolve_active_exit(
            OutboundMode::Direct,
            &ProxySnapshot::default(),
            None,
            Locale::En,
        );
        assert!(info.is_direct);
        assert_eq!(info.location_label, "Direct");
    }

    #[::core::prelude::v1::test]
    fn resolves_multi_exit_and_multi_hop_relay_topology() {
        let proxies = ProxySnapshot {
            groups: vec![
                ProxyGroup {
                    name: "Proxy".into(),
                    kind: "Selector".into(),
                    selected: "HK-01".into(),
                    nodes: vec![
                        ProxyNode {
                            name: "HK-01".into(),
                            protocol: "Shadowsocks".into(),
                            delay_ms: Some(42),
                            dialer_proxy: None,
                        },
                        ProxyNode {
                            name: "JP-01".into(),
                            protocol: "VLESS".into(),
                            delay_ms: Some(86),
                            dialer_proxy: None,
                        },
                        ProxyNode {
                            name: "SG-01".into(),
                            protocol: "Trojan".into(),
                            delay_ms: Some(165),
                            dialer_proxy: Some("JP-01".into()),
                        },
                    ],
                },
                ProxyGroup {
                    name: "AI".into(),
                    kind: "Relay".into(),
                    selected: "SG-01".into(),
                    nodes: vec![
                        ProxyNode {
                            name: "JP-01".into(),
                            protocol: "VLESS".into(),
                            delay_ms: Some(86),
                            dialer_proxy: None,
                        },
                        ProxyNode {
                            name: "SG-01".into(),
                            protocol: "Trojan".into(),
                            delay_ms: Some(165),
                            dialer_proxy: Some("JP-01".into()),
                        },
                    ],
                },
            ],
        };
        let connections = ConnectionSnapshot {
            active: vec![
                Connection {
                    id: "1".into(),
                    chains: vec!["Development".into(), "HK-01".into()],
                    ..Default::default()
                },
                Connection {
                    id: "2".into(),
                    chains: vec!["Development".into(), "HK-01".into()],
                    ..Default::default()
                },
                Connection {
                    id: "3".into(),
                    chains: vec!["AI".into(), "SG-01".into()],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let exit = resolve_active_exit(OutboundMode::Rule, &proxies, None, Locale::ZhCn);
        let topo = resolve_map_topology(
            OutboundMode::Rule,
            &proxies,
            &connections,
            None,
            &exit,
            Locale::ZhCn,
        );
        assert_eq!(topo.routes.len(), 2);
        // Primary route: Development -> HK (2 connections)
        assert_eq!(topo.routes[0].policy, "Development");
        assert_eq!(topo.routes[0].hops.len(), 1);
        assert_eq!(topo.routes[0].hops[0].code, "HK");
        // Multi-hop route via dialer-proxy: AI -> JP -> SG
        assert_eq!(topo.routes[1].policy, "AI");
        let codes: Vec<&str> = topo.routes[1].hops.iter().map(|h| h.code).collect();
        assert_eq!(codes, vec!["JP", "SG"]);
        assert_eq!(
            format_route_hops(&topo.origin_label, &topo.routes[1].hops),
            "本机 → 🇯🇵 JP → 🇸🇬 SG"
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
}
