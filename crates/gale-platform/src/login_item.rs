use gale_domain::{GaleError, LoginItemStatus};
use objc2::{
    msg_send,
    rc::{Retained, autoreleasepool},
    runtime::{AnyClass, AnyObject},
};
use objc2_foundation::{NSBundle, NSError};

#[link(name = "ServiceManagement", kind = "framework")]
unsafe extern "C" {}

fn main_service() -> Option<Retained<AnyObject>> {
    NSBundle::mainBundle().bundleIdentifier()?;
    let class = AnyClass::get(c"SMAppService")?;
    // SAFETY: ServiceManagement defines mainAppService as a class property
    // returning an SMAppService object on macOS 13 and later.
    unsafe { msg_send![class, mainAppService] }
}

fn status(service: &AnyObject) -> LoginItemStatus {
    // SAFETY: service is the SMAppService returned by mainAppService.
    // SMAppServiceStatus is an NS_ENUM with NSInteger representation.
    let status: isize = unsafe { msg_send![service, status] };
    match status {
        // A new app bundle may not have a login item record yet.
        0 | 3 => LoginItemStatus::Disabled,
        1 => LoginItemStatus::Enabled,
        2 => LoginItemStatus::NeedsApproval,
        _ => LoginItemStatus::Unavailable,
    }
}

pub fn login_item_status() -> LoginItemStatus {
    autoreleasepool(|_| {
        main_service().map_or(LoginItemStatus::Unavailable, |service| status(&service))
    })
}

pub fn set_login_item(enabled: bool) -> Result<LoginItemStatus, GaleError> {
    autoreleasepool(|_| {
        let service = main_service().ok_or_else(|| {
            GaleError::Unavailable("Open Gale.app to manage login startup".into())
        })?;
        let current = status(&service);
        if current == LoginItemStatus::Enabled && enabled
            || current == LoginItemStatus::Disabled && !enabled
        {
            return Ok(current);
        }
        // SAFETY: both methods take an NSError out pointer and return BOOL.
        // objc2's error syntax supplies and owns the temporary out value.
        let result: Result<(), Retained<NSError>> = unsafe {
            if enabled {
                msg_send![&*service, registerAndReturnError: _]
            } else {
                msg_send![&*service, unregisterAndReturnError: _]
            }
        };
        let current = status(&service);
        if current == LoginItemStatus::NeedsApproval && enabled {
            return Ok(current);
        }
        result.map_err(|error| {
            GaleError::Unavailable(format!("macOS login item error {}", error.code()))
        })?;
        Ok(current)
    })
}

pub fn open_login_items_settings() -> Result<(), GaleError> {
    let class = AnyClass::get(c"SMAppService").ok_or_else(|| {
        GaleError::Unavailable("macOS Login Items settings are unavailable".into())
    })?;
    // SAFETY: ServiceManagement declares +openSystemSettingsLoginItems as a void class method.
    let _: () = unsafe { msg_send![class, openSystemSettingsLoginItems] };
    Ok(())
}
