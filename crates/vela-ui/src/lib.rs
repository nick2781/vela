//! Presentation only. All commands cross RuntimeHandle; this crate performs no I/O.
extern crate gpui_kit as gpui;

pub mod i18n;
pub mod stores;
pub(crate) mod tokens;
mod windows;

pub use windows::{
    MainWindow, Page, RestartForAppUpdate, dashboard_open, install_appearance, install_shortcuts,
    open_about, open_dashboard, open_process_dashboard, open_update_check, open_update_dialog,
    save_dashboard_placement, set_dashboard_external_hooks, window_options,
};
