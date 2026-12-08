use objc2::{AnyThread as _, MainThreadMarker};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSImage};
use objc2_foundation::{NSBundle, NSString};

pub fn refresh_dock_artwork() {
    let Some(main) = MainThreadMarker::new() else {
        return;
    };
    let Some(url) = NSBundle::mainBundle().URLForResource_withExtension(
        Some(&NSString::from_str("Vela")),
        Some(&NSString::from_str("icns")),
    ) else {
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
