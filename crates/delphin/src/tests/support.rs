//! Shared fixture for headless UI tests.
//!
//! Every test runs against a throwaway `$HOME` and config directory, and panes run a
//! fake shell that only echoes input, so no test can launch a real agent CLI or touch
//! the developer's own Delphin configuration or agent hooks.

use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};

use delphin_config::{default_config_path, load_config, set_config_dir_override};
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::app_state::AppState;
use crate::workspace::{Workspace, WorkspaceLaunchOpts};

static LOCK: Mutex<()> = Mutex::new(());
static HOME: OnceLock<PathBuf> = OnceLock::new();

pub struct Fixture {
    _guard: MutexGuard<'static, ()>,
}

fn home_dir() -> PathBuf {
    HOME.get_or_init(|| {
        let home = std::env::temp_dir().join(format!("delphin-ui-test-{}", std::process::id()));
        std::fs::create_dir_all(home.join(".config/delphin")).unwrap();
        let shell = home.join("fake-shell");
        // Builtins only, so the pane's foreground process stays a shell.
        std::fs::write(
            &shell,
            "#!/bin/sh\nwhile IFS= read -r line; do [ \"$line\" = exit ] && exit 0; printf '%s\\n' \"$line\"; done\n",
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
        // SAFETY: runs once, under LOCK, before any test in this binary spawns a thread
        // that reads the environment.
        unsafe {
            std::env::set_var("HOME", &home);
            std::env::set_var("SHELL", &shell);
            std::env::remove_var("XDG_CONFIG_HOME");
            std::env::remove_var("DELPHIN_CONFIG_DIR");
        }
        set_config_dir_override(home.join(".config/delphin"));
        home
    })
    .clone()
}

/// Reset the sandbox. `extra` is appended to the generated `config.toml`.
pub fn sandbox(extra: &str) -> Fixture {
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = home_dir();
    let dir = home.join(".config/delphin");
    let _ = std::fs::remove_file(dir.join("session.json"));
    write_config(&home, extra);
    Fixture { _guard: guard }
}

pub fn write_config(home: &std::path::Path, extra: &str) {
    let shell = home.join("fake-shell");
    std::fs::write(
        default_config_path(),
        format!(
            "shell = \"{}\"\nsetup_completed = true\n{extra}",
            shell.display()
        ),
    )
    .unwrap();
}

/// Install the `AppState` global the way `main` does.
pub fn init_app(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    cx.update(|cx| {
        let (cfg, err) = load_config(&default_config_path());
        assert!(err.is_none(), "{err:?}");
        crate::actions::register_keybindings(&cfg.keybind, cx);
        cx.set_global(AppState::new(String::new(), cfg, false));
    });
}

/// Open one workspace window and register it in `AppState`.
pub fn open_workspace(cx: &mut TestAppContext) -> (Entity<Workspace>, &mut VisualTestContext) {
    init_app(cx);
    let (ws, vcx) = cx.add_window_view(|window, cx| {
        let opts = WorkspaceLaunchOpts {
            sock_path: String::new(),
            initial_tab: None,
            initial_cwd: None,
            is_first_window: true,
            allow_restore: false,
            force_onboarding: false,
        };
        Workspace::new_with(opts, window, cx)
    });
    vcx.update(|window, cx| {
        let handle = window.window_handle().downcast::<Workspace>().unwrap();
        cx.global_mut::<AppState>().windows.push(handle);
    });
    vcx.run_until_parked();
    (ws, vcx)
}
