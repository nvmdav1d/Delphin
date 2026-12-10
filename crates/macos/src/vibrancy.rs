//! macOS appearance detection (`NSApp.effectiveAppearance`) and vibrancy helpers.

use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;

/// Returns `true` if macOS is currently using a dark appearance.
pub fn is_dark_mode() -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return true;
    };
    let app = NSApplication::sharedApplication(mtm);
    let appearance = app.effectiveAppearance();
    let name = appearance.name().to_string();
    name.contains("Dark")
}
