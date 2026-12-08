use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LanguagePreference {
    #[default]
    System,
    En,
    ZhCn,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct DesktopPreferences {
    pub theme: ThemePreference,
    pub language: LanguagePreference,
    pub keep_running: bool,
    pub menu_bar_rates: bool,
    pub hide_dock: bool,
    pub system_proxy_guard: bool,
}

impl Default for DesktopPreferences {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            language: LanguagePreference::System,
            keep_running: cfg!(target_os = "macos"),
            menu_bar_rates: cfg!(target_os = "macos"),
            hide_dock: cfg!(target_os = "macos"),
            system_proxy_guard: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopSetting {
    Theme(ThemePreference),
    Language(LanguagePreference),
    KeepRunning(bool),
    MenuBarRates(bool),
    HideDock(bool),
    SystemProxyGuard(bool),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LoginItemStatus {
    #[default]
    Unavailable,
    Disabled,
    Enabled,
    NeedsApproval,
}

impl DesktopPreferences {
    pub fn set(&mut self, setting: DesktopSetting) {
        match setting {
            DesktopSetting::Theme(theme) => self.theme = theme,
            DesktopSetting::Language(language) => self.language = language,
            DesktopSetting::KeepRunning(value) => self.keep_running = value,
            DesktopSetting::MenuBarRates(value) => self.menu_bar_rates = value,
            DesktopSetting::HideDock(value) => self.hide_dock = value,
            DesktopSetting::SystemProxyGuard(value) => self.system_proxy_guard = value,
        }
    }
}
