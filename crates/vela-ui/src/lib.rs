//! Presentation only. All commands cross RuntimeHandle; this crate performs no I/O.
extern crate gpui_kit as gpui;

pub mod i18n;
pub mod stores;
mod windows;

pub use windows::{
    MainWindow, install_appearance, install_shortcuts, open_dashboard, save_dashboard_placement,
    window_options,
};
