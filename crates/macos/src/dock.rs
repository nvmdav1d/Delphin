//! macOS Dock tile badge (`NSApp.dockTile.badgeLabel`) and app focus query.

use objc2::MainThreadMarker;
use objc2_app_kit::NSApplication;
use objc2_foundation::NSString;

/// Update the Dock icon badge to show how many agents need input (clears when `count == 0`).
pub fn set_dock_badge(count: usize) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    let tile = app.dockTile();
    if count == 0 {
        tile.setBadgeLabel(None);
    } else {
        let label = NSString::from_str(&count.to_string());
        tile.setBadgeLabel(Some(&label));
    }
}

/// Returns `true` if Delphin is currently the frontmost active macOS application.
pub fn is_app_active() -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    NSApplication::sharedApplication(mtm).isActive()
}
