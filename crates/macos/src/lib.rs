pub mod dock;
pub mod hotkey;
pub mod notify;
pub mod permissions;
pub mod services;
pub mod vibrancy;

pub use dock::{is_app_active, set_dock_badge};
pub use hotkey::{parse_hotkey, rebind_global_hotkey, register_global_hotkey};
pub use notify::{
    init_notifications, is_bundled_app, request_notification_permission, send_notification,
};
pub use permissions::{
    MacPermissionsStatus, MacPrivacyPane, PermissionState, inspect_macos_permissions,
    open_macos_privacy_pane, register_finder_services_now,
};
pub use services::{FinderServiceRequest, normalize_finder_dir, register_finder_service};
pub use vibrancy::is_dark_mode;

/// Ask macOS `libmalloc` to immediately return unused free heap pages to the OS (`MADV_FREE`).
pub fn trim_memory() {
    #[cfg(target_os = "macos")]
    unsafe {
        unsafe extern "C" {
            fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
        }
        malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
    }
}
