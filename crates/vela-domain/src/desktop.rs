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

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct DesktopPreferences {
    pub theme: ThemePreference,
    pub language: LanguagePreference,
    pub keep_running: bool,
    pub menu_bar_rates: bool,
    pub hide_dock: bool,
    pub system_proxy_guard: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped_update_version: Option<String>,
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
            skipped_update_version: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DesktopSetting {
    Theme(ThemePreference),
    Language(LanguagePreference),
    KeepRunning(bool),
    MenuBarRates(bool),
    HideDock(bool),
    SystemProxyGuard(bool),
    SkippedUpdateVersion(Option<String>),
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
            DesktopSetting::SkippedUpdateVersion(version) => {
                self.skipped_update_version = version
                    .map(|value| value.trim().trim_start_matches('v').to_owned())
                    .filter(|value| !value.is_empty());
            }
        }
    }

    pub fn is_version_skipped(&self, version: &str) -> bool {
        let normalized = version.trim().trim_start_matches('v');
        self.skipped_update_version
            .as_deref()
            .is_some_and(|skipped| skipped.trim().trim_start_matches('v') == normalized)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skipped_update_version_normalizes_and_round_trips() -> Result<(), serde_json::Error> {
        let mut prefs = DesktopPreferences::default();
        assert!(!prefs.is_version_skipped("1.4.1"));
        prefs.set(DesktopSetting::SkippedUpdateVersion(Some("v1.4.1".into())));
        assert_eq!(prefs.skipped_update_version.as_deref(), Some("1.4.1"));
        assert!(prefs.is_version_skipped("1.4.1"));
        assert!(prefs.is_version_skipped("v1.4.1"));
        assert!(!prefs.is_version_skipped("1.4.2"));
        let raw = serde_json::to_string(&prefs)?;
        let parsed: DesktopPreferences = serde_json::from_str(&raw)?;
        assert_eq!(parsed, prefs);
        prefs.set(DesktopSetting::SkippedUpdateVersion(Some("  ".into())));
        assert_eq!(prefs.skipped_update_version, None);
        Ok(())
    }
}
