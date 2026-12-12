//! macOS User Notifications (`UNUserNotificationCenter`) + click-to-focus delegate.
//! Safely no-ops when launched outside a `.app` bundle (e.g. `cargo run`).

use std::sync::{Mutex, OnceLock};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSBundle, NSObject, NSObjectProtocol, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest,
    UNNotificationResponse, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

static CLICK_TX: Mutex<Option<smol::channel::Sender<String>>> = Mutex::new(None);
static DELEGATE_INSTALLED: OnceLock<()> = OnceLock::new();

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DelphinNotificationDelegate"]
    struct DelphinNotificationDelegate;

    unsafe impl NSObjectProtocol for DelphinNotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for DelphinNotificationDelegate {
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive_response(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion_handler: &block2::DynBlock<dyn Fn()>,
        ) {
            let pane_id = response.notification().request().identifier().to_string();
            if let Ok(guard) = CLICK_TX.try_lock()
                && let Some(tx) = guard.as_ref()
            {
                let _ = tx.try_send(pane_id);
            }
            completion_handler.call(());
        }
    }
);

impl DelphinNotificationDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

/// Returns `true` when running inside a proper `.app` bundle with a bundle identifier.
pub fn is_bundled_app() -> bool {
    NSBundle::mainBundle().bundleIdentifier().is_some()
}

/// Request notification permission and install click-to-focus delegate (when inside `delphin.app`).
/// Returns a receiver that yields `pane_id` whenever the user clicks a Delphin notification.
pub fn init_notifications() -> smol::channel::Receiver<String> {
    let (tx, rx) = smol::channel::unbounded();
    if let Ok(mut guard) = CLICK_TX.lock() {
        *guard = Some(tx);
    }

    if !is_bundled_app() {
        return rx;
    }

    let center = UNUserNotificationCenter::currentNotificationCenter();
    if DELEGATE_INSTALLED.get().is_none()
        && let Some(mtm) = MainThreadMarker::new()
    {
        let delegate = DelphinNotificationDelegate::new(mtm);
        let proto = ProtocolObject::from_ref(&*delegate);
        center.setDelegate(Some(proto));
        std::mem::forget(delegate);
        let _ = DELEGATE_INSTALLED.set(());
    }

    let opts = UNAuthorizationOptions::Alert
        | UNAuthorizationOptions::Sound
        | UNAuthorizationOptions::Badge;
    let block = block2::RcBlock::new(
        |_granted: objc2::runtime::Bool, _err: *mut objc2_foundation::NSError| {},
    );
    center.requestAuthorizationWithOptions_completionHandler(opts, &block);
    rx
}

/// Prompt macOS for notification authorization on demand (from Setup Wizard / Settings).
pub fn request_notification_permission() {
    if !is_bundled_app() {
        return;
    }
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let opts = UNAuthorizationOptions::Alert
        | UNAuthorizationOptions::Sound
        | UNAuthorizationOptions::Badge;
    let block = block2::RcBlock::new(
        |_granted: objc2::runtime::Bool, _err: *mut objc2_foundation::NSError| {},
    );
    center.requestAuthorizationWithOptions_completionHandler(opts, &block);
}

/// Post a macOS notification for an agent event or long-running command.
pub fn send_notification(id: &str, title: &str, body: &str) {
    if !is_bundled_app() {
        return;
    }
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));

    let req_id = NSString::from_str(id);
    let request =
        UNNotificationRequest::requestWithIdentifier_content_trigger(&req_id, &content, None);
    center.addNotificationRequest_withCompletionHandler(&request, None);
}
