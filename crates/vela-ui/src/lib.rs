//! Presentation only. All commands cross RuntimeHandle; this crate performs no I/O.
extern crate gpui_kit as gpui;

pub mod i18n;
pub mod stores;
mod windows;

pub use windows::{
    MainWindow, Page, RestartForAppUpdate, dashboard_open, install_appearance, install_shortcuts,
    open_about, open_dashboard, open_process_dashboard, open_update_check,
    save_dashboard_placement, window_options,
};
