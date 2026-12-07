//! OS integration boundary. Tests must inject controllers, never change host settings.
use gale_domain::GaleError;

#[derive(Clone, Debug)]
pub struct ProxyAddress {
    pub host: String,
    pub port: u16,
}

pub trait SystemProxy: Send + Sync {
    fn set_enabled(&self, address: &ProxyAddress, enabled: bool) -> Result<(), GaleError>;
}

pub struct PlatformSystemProxy;

impl SystemProxy for PlatformSystemProxy {
    fn set_enabled(&self, _: &ProxyAddress, _: bool) -> Result<(), GaleError> {
        Err(GaleError::Unavailable(
            "system proxy controller is not implemented".into(),
        ))
    }
}
