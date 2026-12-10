//! Finder Services ("Open in Delphin", "New Delphin Window Here") provider via `NSServices`.

use std::path::PathBuf;
use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSPasteboard, NSPasteboardTypeFileURL, NSPasteboardTypeString};
use objc2_foundation::{NSArray, NSObject, NSString, NSURL};

/// Action triggered from macOS Finder right-click Services.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FinderServiceRequest {
    OpenTab(PathBuf),
    NewWindow(PathBuf),
}

static SERVICE_TX: OnceLock<smol::channel::Sender<FinderServiceRequest>> = OnceLock::new();

/// Resolve a file or directory path to a directory (regular files map to their parent folder).
pub fn normalize_finder_dir(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path = PathBuf::from(trimmed);
    if path.is_dir() {
        Some(path)
    } else if path.is_file() {
        path.parent().map(PathBuf::from)
    } else {
        Some(path)
    }
}

unsafe fn extract_pasteboard_dir(pboard: &NSPasteboard) -> Option<PathBuf> {
    // 1. Standard `public.file-url` (sent by Finder for single items).
    if let Some(url_str) = pboard.stringForType(unsafe { NSPasteboardTypeFileURL })
        && let Some(url) = NSURL::URLWithString(&url_str)
        && let Some(path) = url.path()
        && let Some(dir) = normalize_finder_dir(&path.to_string())
    {
        return Some(dir);
    }

    // 2. Legacy `NSFilenamesPboardType` array (sent by Finder when multiple items or older APIs).
    let filenames_type = NSString::from_str("NSFilenamesPboardType");
    if let Some(obj) = pboard.propertyListForType(&filenames_type) {
        let arr: &NSArray<NSString> = unsafe { &*(Retained::as_ptr(&obj).cast()) };
        if !arr.is_empty() {
            let first = arr.objectAtIndex(0);
            if let Some(dir) = normalize_finder_dir(&first.to_string()) {
                return Some(dir);
            }
        }
    }

    // 3. Plain path or file:// string fallback.
    if let Some(text) = pboard.stringForType(unsafe { NSPasteboardTypeString }) {
        let s = text.to_string();
        if let Some(url_path) = s.strip_prefix("file://")
            && let Some(url) = NSURL::URLWithString(&NSString::from_str(&format!("file://{url_path}")))
            && let Some(path) = url.path()
        {
            return normalize_finder_dir(&path.to_string());
        }
        if s.starts_with('/') {
            return normalize_finder_dir(&s);
        }
    }

    None
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "DelphinServiceProvider"]
    struct DelphinServiceProvider;

    impl DelphinServiceProvider {
        #[unsafe(method(openInDelphin:userData:error:))]
        fn open_in_delphin(
            &self,
            pboard: &NSPasteboard,
            _user_data: Option<&NSString>,
            _error: *mut *mut NSString,
        ) {
            if let Some(dir) = unsafe { extract_pasteboard_dir(pboard) }
                && let Some(tx) = SERVICE_TX.get()
            {
                let _ = tx.try_send(FinderServiceRequest::OpenTab(dir));
            }
        }

        #[unsafe(method(newTabHere:userData:error:))]
        fn new_tab_here(
            &self,
            pboard: &NSPasteboard,
            _user_data: Option<&NSString>,
            _error: *mut *mut NSString,
        ) {
            if let Some(dir) = unsafe { extract_pasteboard_dir(pboard) }
                && let Some(tx) = SERVICE_TX.get()
            {
                let _ = tx.try_send(FinderServiceRequest::OpenTab(dir));
            }
        }

        #[unsafe(method(newWindowHere:userData:error:))]
        fn new_window_here(
            &self,
            pboard: &NSPasteboard,
            _user_data: Option<&NSString>,
            _error: *mut *mut NSString,
        ) {
            if let Some(dir) = unsafe { extract_pasteboard_dir(pboard) }
                && let Some(tx) = SERVICE_TX.get()
            {
                let _ = tx.try_send(FinderServiceRequest::NewWindow(dir));
            }
        }
    }
);

impl DelphinServiceProvider {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        unsafe { msg_send![mtm.alloc::<Self>(), init] }
    }
}

/// Register the Finder Service provider on `NSApp` and return a channel of Finder requests.
pub fn register_finder_service() -> Option<smol::channel::Receiver<FinderServiceRequest>> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_file_to_parent_dir_and_keeps_dir() {
        let tmp = std::env::temp_dir();
        assert_eq!(normalize_finder_dir(tmp.to_str().unwrap()), Some(tmp.clone()));
        let file = tmp.join("delphin_finder_test_file.txt");
        let _ = std::fs::write(&file, b"ok");
        assert_eq!(normalize_finder_dir(file.to_str().unwrap()), Some(tmp));
        let _ = std::fs::remove_file(&file);
    }
}
