use objc2::{AnyThread as _, MainThreadMarker};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSImage, NSRunningApplication};
use objc2_foundation::{NSBundle, NSString};
use std::{path::PathBuf, process::Command};

pub const DASHBOARD_BUNDLE_ID: &str = "dev.vela.app.dashboard";

fn is_dashboard_bundle() -> bool {
    NSBundle::mainBundle()
        .bundleIdentifier()
        .is_some_and(|id| id.to_string() == DASHBOARD_BUNDLE_ID)
}

pub fn refresh_dock_artwork(dark: bool) {
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let (primary, fallback) = if is_dashboard_bundle() {
        if dark {
            ("VelaDashboardDark", "VelaDashboard")
        } else {
            ("VelaDashboard", "VelaDashboard")
        }
    } else if dark {
        ("VelaDark", "Vela")
    } else {
        ("Vela", "Vela")
    };
    let bundle = NSBundle::mainBundle();
    let ext = NSString::from_str("icns");
    let Some(url) = bundle
        .URLForResource_withExtension(Some(&NSString::from_str(primary)), Some(&ext))
        .or_else(|| {
            bundle.URLForResource_withExtension(Some(&NSString::from_str(fallback)), Some(&ext))
        })
    else {
        return;
    };
    let image = NSImage::initByReferencingURL(NSImage::alloc(), &url);
    // SAFETY: AppKit is accessed on the main thread and receives a non-null image.
    unsafe { NSApplication::sharedApplication(main).setApplicationIconImage(Some(&image)) };
}

pub fn dock_visible() -> bool {
    MainThreadMarker::new().is_some_and(|main| {
        NSApplication::sharedApplication(main).activationPolicy()
            == NSApplicationActivationPolicy::Regular
    })
}

fn helper_dashboard_app_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let contents = exe.parent()?.parent()?;
    let helper = contents.join("Helpers").join("Vela Dashboard.app");
    helper.is_dir().then_some(helper)
}

/// Launches or activates the bundled `Vela Dashboard.app` helper (giving Dashboard its own Dock icon).
/// Returns `false` when running outside a packaged `Vela.app` bundle so callers can fall back cleanly.
pub fn launch_helper_dashboard(mock: bool) -> bool {
    let Some(helper) = helper_dashboard_app_path() else {
        return false;
    };
    let mut command = Command::new("/usr/bin/open");
    command.arg("-a").arg(&helper);
    if mock {
        command.arg("--args").arg("--mock");
    }
    command.status().is_ok_and(|status| status.success())
}

pub fn helper_dashboard_running() -> bool {
    let id = NSString::from_str(DASHBOARD_BUNDLE_ID);
    let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(&id);
    !apps.is_empty()
}

pub fn terminate_helper_dashboard() {
    let id = NSString::from_str(DASHBOARD_BUNDLE_ID);
    let apps = NSRunningApplication::runningApplicationsWithBundleIdentifier(&id);
    for app in apps {
        let _ = app.terminate();
    }
}
