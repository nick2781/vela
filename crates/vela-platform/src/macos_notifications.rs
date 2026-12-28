use block2::{DynBlock, RcBlock};
use objc2::{
    AnyThread as _, define_class, msg_send,
    rc::{Retained, autoreleasepool},
    runtime::{AnyClass, AnyObject, Bool, NSObject},
};
use objc2_app_kit::NSRunningApplication;
use objc2_foundation::{NSBundle, NSString};
use std::{
    ptr,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}

const UN_AUTH_OPTION_BADGE: usize = 1 << 0;
const UN_AUTH_OPTION_SOUND: usize = 1 << 1;
const UN_AUTH_OPTION_ALERT: usize = 1 << 2;

const UN_PRESENTATION_SOUND: usize = 1 << 1;
const UN_PRESENTATION_LIST: usize = 1 << 3;
const UN_PRESENTATION_BANNER: usize = 1 << 4;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "VelaNotificationDelegate"]
    struct VelaNotificationDelegate;

    impl VelaNotificationDelegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &AnyObject,
            _notification: &AnyObject,
            completion: &DynBlock<dyn Fn(usize)>,
        ) {
            completion.call((
                UN_PRESENTATION_BANNER | UN_PRESENTATION_LIST | UN_PRESENTATION_SOUND,
            ));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &AnyObject,
            _response: &AnyObject,
            completion: &DynBlock<dyn Fn()>,
        ) {
            // Activate Vela when the user clicks the notification banner.
            let current = NSRunningApplication::currentApplication();
            #[allow(deprecated)]
            let _ = current.activateWithOptions(
                objc2_app_kit::NSApplicationActivationOptions::ActivateIgnoringOtherApps,
            );
            completion.call(());
        }
    }
);

struct DelegateHolder(Retained<VelaNotificationDelegate>);
// SAFETY: Objective-C delegate object is immutable and safe to reference across threads once installed.
unsafe impl Send for DelegateHolder {}
unsafe impl Sync for DelegateHolder {}

static DELEGATE: OnceLock<DelegateHolder> = OnceLock::new();

fn install_delegate(center: &AnyObject) {
    let holder = DELEGATE.get_or_init(|| {
        let obj: Retained<VelaNotificationDelegate> =
            unsafe { msg_send![VelaNotificationDelegate::alloc(), init] };
        DelegateHolder(obj)
    });
    let delegate: &VelaNotificationDelegate = &holder.0;
    // SAFETY: UNUserNotificationCenter.delegate accepts an NSObject implementing UNUserNotificationCenterDelegate.
    let _: () = unsafe { msg_send![center, setDelegate: delegate] };
}

fn post_via_user_notifications(title: String, subtitle: String, body: String) -> bool {
    autoreleasepool(|_| {
        // UNUserNotificationCenter throws an Objective-C exception when the process is not a
        // bundled .app with a CFBundleIdentifier (such as `cargo run` dev builds).
        if NSBundle::mainBundle().bundleIdentifier().is_none() {
            return false;
        }
        let Some(center_cls) = AnyClass::get(c"UNUserNotificationCenter") else {
            return false;
        };
        // SAFETY: currentNotificationCenter returns the shared UNUserNotificationCenter for this bundle.
        let center: Option<Retained<AnyObject>> =
            unsafe { msg_send![center_cls, currentNotificationCenter] };
        let Some(center) = center else {
            return false;
        };
        install_delegate(&center);

        let options = UN_AUTH_OPTION_BADGE | UN_AUTH_OPTION_SOUND | UN_AUTH_OPTION_ALERT;
        let block = RcBlock::new(move |granted: Bool, _error: *mut AnyObject| {
            if !granted.as_bool() {
                return;
            }
            autoreleasepool(|_| {
                let (Some(content_cls), Some(req_cls), Some(sound_cls), Some(center_cls)) = (
                    AnyClass::get(c"UNMutableNotificationContent"),
                    AnyClass::get(c"UNNotificationRequest"),
                    AnyClass::get(c"UNNotificationSound"),
                    AnyClass::get(c"UNUserNotificationCenter"),
                ) else {
                    return;
                };
                // SAFETY: Standard UserNotifications creation and delivery calls.
                unsafe {
                    let content: Option<Retained<AnyObject>> = msg_send![content_cls, new];
                    let Some(content) = content else {
                        return;
                    };
                    let ns_title = NSString::from_str(&title);
                    let ns_subtitle = NSString::from_str(&subtitle);
                    let ns_body = NSString::from_str(&body);
                    let _: () = msg_send![&*content, setTitle: &*ns_title];
                    if !subtitle.is_empty() {
                        let _: () = msg_send![&*content, setSubtitle: &*ns_subtitle];
                    }
                    let _: () = msg_send![&*content, setBody: &*ns_body];
                    let sound: Option<Retained<AnyObject>> = msg_send![sound_cls, defaultSound];
                    if let Some(sound) = sound {
                        let _: () = msg_send![&*content, setSound: &*sound];
                    }
                    let id = format!("vela-notify-{}", NEXT_ID.fetch_add(1, Ordering::Relaxed));
                    let ns_id = NSString::from_str(&id);
                    let req: Option<Retained<AnyObject>> = msg_send![
                        req_cls,
                        requestWithIdentifier: &*ns_id,
                        content: &*content,
                        trigger: ptr::null::<AnyObject>(),
                    ];
                    let center: Option<Retained<AnyObject>> =
                        msg_send![center_cls, currentNotificationCenter];
                    if let (Some(center), Some(req)) = (center, req) {
                        let _: () = msg_send![
                            &*center,
                            addNotificationRequest: &*req,
                            withCompletionHandler: ptr::null::<AnyObject>(),
                        ];
                    }
                }
            });
        });

        // SAFETY: requestAuthorizationWithOptions:completionHandler: takes UNAuthorizationOptions and a (BOOL, NSError*) block.
        unsafe {
            let _: () = msg_send![
                &*center,
                requestAuthorizationWithOptions: options,
                completionHandler: &*block,
            ];
        }
        true
    })
}

fn post_via_osascript(title: String, subtitle: String, body: String) {
    let _ = std::thread::Builder::new()
        .name("vela-os-notify".into())
        .spawn(move || {
            let script = "on run argv\ndisplay notification (item 3 of argv) with title (item 1 of argv) subtitle (item 2 of argv)\nend run";
            let _ = std::process::Command::new("/usr/bin/osascript")
                .args(["-e", script, "--", &title, &subtitle, &body])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        });
}

/// Posts a native macOS notification banner using `UNUserNotificationCenter` inside `Vela.app`
/// (displaying Vela's real app icon), falling back to `osascript` for unbundled dev binaries.
pub fn send_system_notification(title: &str, subtitle: &str, body: &str) {
    let title = title.to_owned();
    let subtitle = subtitle.to_owned();
    let body = body.to_owned();
    if !post_via_user_notifications(title.clone(), subtitle.clone(), body.clone()) {
        post_via_osascript(title, subtitle, body);
    }
}
