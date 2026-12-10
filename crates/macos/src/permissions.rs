//! macOS permission checks, System Settings deep-links, and Finder Service / Quick Action registration.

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
    let home = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from);
    let full_disk_access = match home {
        Some(h) => {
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

const WORKFLOW_INFO_PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>NSServices</key>
    <array>
        <dict>
            <key>NSBackgroundColorName</key>
            <string>background</string>
            <key>NSIconName</key>
            <string>NSActionTemplate</string>
            <key>NSMenuItem</key>
            <dict>
                <key>default</key>
                <string>Open in Delphin</string>
            </dict>
            <key>NSMessage</key>
            <string>runWorkflowAsService</string>
            <key>NSRequiredContext</key>
            <dict>
                <key>NSApplicationIdentifier</key>
                <string>com.apple.finder</string>
            </dict>
            <key>NSSendFileTypes</key>
            <array>
                <string>public.item</string>
            </array>
        </dict>
    </array>
</dict>
</plist>
"#;

const WORKFLOW_DOCUMENT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>AMApplicationBuild</key>
    <string>523</string>
    <key>AMApplicationVersion</key>
    <string>2.10</string>
    <key>AMDocumentVersion</key>
    <string>2</string>
    <key>actions</key>
    <array>
        <dict>
            <key>action</key>
            <dict>
                <key>AMAccepts</key>
                <dict>
                    <key>Container</key>
                    <string>List</string>
                    <key>Optional</key>
                    <true/>
                    <key>Types</key>
                    <array>
                        <string>com.apple.cocoa.string</string>
                    </array>
                </dict>
                <key>AMActionVersion</key>
                <string>2.0.3</string>
                <key>AMApplication</key>
                <array>
                    <string>Automator</string>
                </array>
                <key>AMParameterProperties</key>
                <dict>
                    <key>COMMAND_STRING</key>
                    <dict/>
                    <key>CheckedForUserDefaultShell</key>
                    <dict/>
                    <key>inputMethod</key>
                    <dict/>
                    <key>shell</key>
                    <dict/>
                    <key>source</key>
                    <dict/>
                </dict>
                <key>AMProvides</key>
                <dict>
                    <key>Container</key>
                    <string>List</string>
                    <key>Types</key>
                    <array>
                        <string>com.apple.cocoa.string</string>
                    </array>
                </dict>
                <key>ActionBundlePath</key>
                <string>/System/Library/Automator/Run Shell Script.action</string>
                <key>ActionName</key>
                <string>Run Shell Script</string>
                <key>ActionParameters</key>
                <dict>
                    <key>COMMAND_STRING</key>
                    <string>for f in "$@"; do
  dir="$f"
  [ ! -d "$dir" ] &amp;&amp; [ -e "$dir" ] &amp;&amp; dir="$(dirname "$dir")"
  open -b dev.delphin.app "$dir"
  break
done</string>
                    <key>CheckedForUserDefaultShell</key>
                    <true/>
                    <key>inputMethod</key>
                    <integer>1</integer>
                    <key>shell</key>
                    <string>/bin/zsh</string>
                    <key>source</key>
                    <string></string>
                </dict>
                <key>BundleIdentifier</key>
                <string>com.apple.RunShellScript</string>
                <key>CFBundleVersion</key>
                <string>2.0.3</string>
                <key>CanShowSelectedItemsWhenRun</key>
                <false/>
                <key>CanShowWhenRun</key>
                <true/>
                <key>Category</key>
                <array>
                    <string>AMCategoryUtilities</string>
                </array>
                <key>Class Name</key>
                <string>RunShellScriptAction</string>
                <key>InputUUID</key>
                <string>6D5E0F58-59C2-4D4B-A1E7-4A27D9B40D01</string>
                <key>Keywords</key>
                <array>
                    <string>Shell</string>
                    <string>Script</string>
                </array>
                <key>OutputUUID</key>
                <string>7B3A8E12-4A0C-4A23-B12D-9834C0A15A02</string>
                <key>UUID</key>
                <string>C84F1E22-B3D1-4D87-A29E-90A2E140B703</string>
                <key>UnlocalizedApplications</key>
                <array>
                    <string>Automator</string>
                </array>
            </dict>
        </dict>
    </array>
    <key>connectors</key>
    <dict/>
    <key>workflowMetaData</key>
    <dict>
        <key>applicationBundleID</key>
        <string>com.apple.finder</string>
        <key>applicationBundleIDsByPath</key>
        <dict>
            <key>/System/Library/CoreServices/Finder.app</key>
            <string>com.apple.finder</string>
        </dict>
        <key>applicationPath</key>
        <string>/System/Library/CoreServices/Finder.app</string>
        <key>applicationPaths</key>
        <array>
            <string>/System/Library/CoreServices/Finder.app</string>
        </array>
        <key>inputTypeIdentifier</key>
        <string>com.apple.Automator.fileSystemObject</string>
        <key>outputTypeIdentifier</key>
        <string>com.apple.Automator.nothing</string>
        <key>presentationMode</key>
        <integer>15</integer>
        <key>processesInput</key>
        <false/>
        <key>serviceApplicationBundleID</key>
        <string>com.apple.finder</string>
        <key>serviceApplicationPath</key>
        <string>/System/Library/CoreServices/Finder.app</string>
        <key>serviceInputTypeIdentifier</key>
        <string>com.apple.Automator.fileSystemObject</string>
        <key>serviceOutputTypeIdentifier</key>
        <string>com.apple.Automator.nothing</string>
        <key>workflowTypeIdentifier</key>
        <string>com.apple.Automator.servicesMenu</string>
    </dict>
</dict>
</plist>
"#;

/// Install the macOS Finder Quick Action (`~/Library/Services/Open in Delphin.workflow`),
/// register the running `.app` bundle with Launch Services, and refresh `pbs`.
/// Heavy subprocesses (`lsregister`, `pluginkit`, `pbs`) run on a background thread so UI clicks
/// never block the main thread.
pub fn register_finder_services_now() -> bool {
    let bundle_path = NSBundle::mainBundle().bundlePath().to_string();

    let workflow_ok = if let Some(home) = std::env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
    {
        let wf_contents = home
            .join("Library")
            .join("Services")
            .join("Open in Delphin.workflow")
            .join("Contents");
        std::fs::create_dir_all(&wf_contents).is_ok()
            && std::fs::write(wf_contents.join("Info.plist"), WORKFLOW_INFO_PLIST).is_ok()
            && std::fs::write(wf_contents.join("document.wflow"), WORKFLOW_DOCUMENT).is_ok()
    } else {
        false
    };

    let _ = std::thread::Builder::new()
        .name("delphin-finder-register".into())
        .spawn(move || {
            let lsreg = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
            if bundle_path.ends_with(".app") {
                let _ = Command::new(lsreg).args(["-f", &bundle_path]).output();
                let appex = PathBuf::from(&bundle_path)
                    .join("Contents")
                    .join("PlugIns")
                    .join("DelphinFinder.appex");
                if appex.exists() {
                    let _ = Command::new("/usr/bin/pluginkit")
                        .args(["-a", &appex.to_string_lossy()])
                        .output();
                }
            }
            let _ = Command::new("/usr/bin/pluginkit")
                .args(["-e", "use", "-i", "dev.delphin.app.FinderSync"])
                .output();
            let _ = Command::new("/System/Library/CoreServices/pbs")
                .arg("-flush")
                .output();
            let _ = Command::new("/System/Library/CoreServices/pbs")
                .arg("-update")
                .output();
        });

    workflow_ok
}
