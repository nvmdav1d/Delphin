//! Finder Service ("New delphin Tab Here") provider registration via `NSServices`.

use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSPasteboard, NSPasteboardTypeFileURL};
use objc2_foundation::{NSObject, NSString, NSURL};

static SERVICE_TX: OnceLock<smol::channel::Sender<String>> = OnceLock::new();

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DelphinServiceProvider"]
    struct DelphinServiceProvider;

    impl DelphinServiceProvider {
        #[unsafe(method(newTabHere:userData:error:))]
        fn new_tab_here(
            &self,
            pboard: &NSPasteboard,
            _user_data: Option<&NSString>,
            _error: *mut *mut NSString,
        ) {
            unsafe {
                if let Some(url_str) = pboard.stringForType(NSPasteboardTypeFileURL)
                    && let Some(url) = NSURL::URLWithString(&url_str)
                    && let Some(path) = url.path()
                    && let Some(tx) = SERVICE_TX.get()
                {
                    let _ = tx.try_send(path.to_string());
                }
            }
        }
    }
);

impl DelphinServiceProvider {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![mtm.alloc::<Self>(), init] }
    }
}

/// Register the Finder Service provider on `NSApp` and return a channel of folder paths to open.
pub fn register_finder_service() -> Option<smol::channel::Receiver<String>> {
    let mtm = MainThreadMarker::new()?;
    let (tx, rx) = smol::channel::unbounded();
    let _ = SERVICE_TX.set(tx);
    let provider = DelphinServiceProvider::new(mtm);
    let app = NSApplication::sharedApplication(mtm);
    unsafe {
        app.setServicesProvider(Some(&provider));
    }
    // Keep the provider alive for the lifetime of the app.
    std::mem::forget(provider);
    Some(rx)
}
