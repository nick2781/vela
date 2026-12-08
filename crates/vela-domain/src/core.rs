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

impl CorePreference {
    pub fn installed(&self, channel: CoreChannel) -> Option<&str> {
        match channel {
            CoreChannel::Release => self.release.as_deref(),
            CoreChannel::Alpha => self.alpha.as_deref(),
        }
    }
    pub fn remember(&mut self, channel: CoreChannel, digest: String) {
        match channel {
            CoreChannel::Release => self.release = Some(digest),
            CoreChannel::Alpha => self.alpha = Some(digest),
        }
    }
}
