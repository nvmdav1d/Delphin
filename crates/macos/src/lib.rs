pub mod dock;
pub mod hotkey;
pub mod notify;
pub mod services;
pub mod vibrancy;

pub use dock::{is_app_active, set_dock_badge};
pub use hotkey::{parse_hotkey, rebind_global_hotkey, register_global_hotkey};
pub use notify::{init_notifications, is_bundled_app, send_notification};
pub use services::register_finder_service;
pub use vibrancy::is_dark_mode;
