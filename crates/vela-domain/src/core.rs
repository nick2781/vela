use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CoreChannel {
    #[default]
    Release,
    Alpha,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct CorePreference {
    pub channel: CoreChannel,
    pub release: Option<String>,
    pub alpha: Option<String>,
    pub custom: Option<std::path::PathBuf>,
}

/// Structured non-fatal warning reported by `concord -t` (e.g. a quarantined proxy node).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoreWarning {
    #[serde(default)]
    pub level: String,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub subject_name: Option<String>,
}

/// Supported module formats natively read by Concord's `mitm.modules` loader.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RouteModuleFormat {
    #[default]
    Sgmodule,
    Loon,
    QuantumultX,
    Stash,
}

impl RouteModuleFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sgmodule => "Surge",
            Self::Loon => "Loon",
            Self::QuantumultX => "QX",
            Self::Stash => "Stash",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Sgmodule => "sgmodule",
            Self::Loon => "plugin",
            Self::QuantumultX => "conf",
            Self::Stash => "stoverride",
        }
    }

    pub fn detect(name_or_source: &str, content: &str) -> Self {
        let lower = name_or_source.to_ascii_lowercase();
        if lower.ends_with(".plugin") || lower.contains("loon") {
            return Self::Loon;
        }
        if lower.ends_with(".stoverride") || lower.contains("stash") {
            return Self::Stash;
        }
        if lower.ends_with(".qx") || lower.contains("quantumult") {
            return Self::QuantumultX;
        }
        if content.contains("[rewrite_local]") || content.contains("[filter_local]") {
            return Self::QuantumultX;
        }
        if content.contains("http-request ")
            && content.contains("script-path=")
            && content.contains("#!name=")
            && content.contains("[Script]")
            && content.contains("tag=")
        {
            return Self::Loon;
        }
        Self::Sgmodule
    }
}

/// A managed Surge / Loon / Quantumult X / Stash module injected into Concord via `mitm.modules`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteModule {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub format: RouteModuleFormat,
    #[serde(default)]
    pub source: Option<String>,
    /// File stored under `<VELA_HOME>/mitm/<file_name>`.
    pub file_name: String,
    pub enabled: bool,
    pub updated_at: u64,
}
