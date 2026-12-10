//! macOS permission checks, System Settings deep-links, and Finder Service registration.

use std::path::PathBuf;
use std::process::Command;

use objc2_foundation::NSBundle;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionState {
    Granted,
    NotGranted,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacPrivacyPane {
    Notifications,
    FullDiskAccess,
    FilesAndFolders,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MacPermissionsStatus {
    pub full_disk_access: PermissionState,
    pub bundled_app: bool,
}

/// Inspect macOS Full Disk Access without triggering any blocking TCC prompt.
pub fn inspect_macos_permissions() -> MacPermissionsStatus {
    let bundled_app = NSBundle::mainBundle().bundleIdentifier().is_some();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let full_disk_access = match home {
        Some(h) => {
            // Reading ~/Library/Safari metadata succeeds only when Full Disk Access is granted.
            let safari = h.join("Library").join("Safari");
            match std::fs::read_dir(&safari) {
                Ok(_) => PermissionState::Granted,
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    PermissionState::NotGranted
                }
                Err(_) => PermissionState::Unknown,
            }
        }
        None => PermissionState::Unknown,
    };

    MacPermissionsStatus {
        full_disk_access,
        bundled_app,
    }
}

/// Open the corresponding macOS System Settings privacy pane.
pub fn open_macos_privacy_pane(pane: MacPrivacyPane) {
    let url = match pane {
        MacPrivacyPane::Notifications => {
            "x-apple.systempreferences:com.apple.Notifications-Settings.extension"
        }
        MacPrivacyPane::FullDiskAccess => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles"
        }
        MacPrivacyPane::FilesAndFolders => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders"
        }
    };
    let _ = Command::new("/usr/bin/open").arg(url).spawn();
}

/// Re-register the running `.app` bundle with Launch Services and refresh Finder Services (`pbs`).
pub fn register_finder_services_now() -> bool {
    let lsreg = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
    if let Some(bundle_path) = NSBundle::mainBundle().bundlePath().to_string().into() {
        let path: String = bundle_path;
        if path.ends_with(".app") {
            let _ = Command::new(lsreg).args(["-f", &path]).output();
        }
    }
    Command::new("/System/Library/CoreServices/pbs")
        .arg("-update")
        .output()
        .is_ok()
}
