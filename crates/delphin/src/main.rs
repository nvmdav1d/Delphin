mod actions;
mod app_state;
mod layouts;
mod onboarding;
mod overlays_extra;
mod palette;
mod pane_tree;
mod projects;
mod quick_terminal;
mod settings_extra;
mod settings_ui;
mod shell_history;
#[cfg(test)]
#[path = "tests/support.rs"]
mod test_support;
mod widgets;
mod workspace;
mod workspace_features;

use std::path::PathBuf;
use std::time::Duration;

use delphin_config::{default_config_path, load_config, set_config_dir_override};
use delphin_ipc::{IpcMessage, IpcServer, default_socket_path};
use delphin_macos::{
    FinderServiceRequest, init_notifications, normalize_finder_dir, register_finder_service,
    register_global_hotkey, set_dock_badge, trim_memory,
};
use gpui::App;

use crate::actions::{register_keybindings, register_menus};
use crate::app_state::{
    AppState, focus_pane_across_windows, notify_agent_alert, notify_all_workspaces,
    open_tab_in_active_window, open_workspace_window, poll_app_background, prune_windows,
    refresh_agy_quota_async, toggle_quick_terminal_from_app,
};

#[derive(Debug, Default, PartialEq, Eq)]
struct LaunchOptions {
    force_onboarding: bool,
    config_dir: Option<PathBuf>,
}

fn parse_launch_options<I, S>(args: I, env_first_start: Option<&str>) -> LaunchOptions
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut opts = LaunchOptions {
        force_onboarding: env_first_start.is_some_and(|v| {
            matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes")
        }),
        config_dir: None,
    };
    let mut iter = args.into_iter().skip(1);
    while let Some(arg) = iter.next() {
        let s = arg.as_ref();
        match s {
            "--first-start" | "--setup-wizard" => opts.force_onboarding = true,
            "--config-dir" => {
                if let Some(dir) = iter.next()
                    && !dir.as_ref().is_empty()
                {
                    opts.config_dir = Some(PathBuf::from(dir.as_ref()));
                }
            }
            _ => {
                if let Some(dir) = s.strip_prefix("--config-dir=")
                    && !dir.is_empty()
                {
                    opts.config_dir = Some(PathBuf::from(dir));
                }
            }
        }
    }
    opts
}

fn main() {
    let launch_opts = parse_launch_options(
        std::env::args(),
        std::env::var("DELPHIN_FIRST_START").ok().as_deref(),
    );
    if let Some(dir) = launch_opts.config_dir {
        set_config_dir_override(dir);
    }
    let force_onboarding = launch_opts.force_onboarding;

    let mut sock_path = default_socket_path();
    let (ipc_server, ipc_rx) = match IpcServer::bind(sock_path.clone()) {
        Ok(srv) => {
            let rx = srv.rx.clone();
            (Some(srv), Some(rx))
        }
        Err(err) => {
            eprintln!("delphin: failed to bind primary IPC socket ({err}); trying pid fallback");
            sock_path = std::env::temp_dir().join(format!("delphin-{}.sock", std::process::id()));
            match IpcServer::bind(sock_path.clone()) {
                Ok(srv) => {
                    let rx = srv.rx.clone();
                    (Some(srv), Some(rx))
                }
                Err(err2) => {
                    eprintln!(
                        "delphin: fallback IPC socket bind failed ({err2}); running without IPC"
                    );
                    (None, None)
                }
            }
        }
    };
    let sock_str = if ipc_server.is_some() {
        sock_path.to_string_lossy().into_owned()
    } else {
        String::new()
    };

    let (initial_cfg, _) = load_config(&default_config_path());
    let hotkey_spec = initial_cfg.quick_terminal.hotkey.clone();
    let initial_keybinds = initial_cfg.keybind.clone();

    let (open_dir_tx, open_dir_rx) = smol::channel::unbounded::<FinderServiceRequest>();
    let app = gpui_platform::application();
    app.on_open_urls(move |urls| {
        for url in urls {
            if let Some(req) = parse_open_url(&url) {
                let _ = open_dir_tx.try_send(req);
            }
        }
    });
    app.on_reopen(|cx| {
        prune_windows(cx);
        if cx.global::<AppState>().windows.is_empty() {
            open_workspace_window(None, None, None, false, cx);
        }
    });

    app.run(move |cx: &mut App| {
        // Keep IPC server alive for the lifetime of the app.
        let _ipc_guard = ipc_server;

        cx.set_global(AppState::new(
            sock_str,
            initial_cfg.clone(),
            force_onboarding,
        ));
        register_keybindings(&initial_keybinds, cx);
        register_menus(cx);
        let notify_click_rx = init_notifications();

        let hotkey_rx = register_global_hotkey(&hotkey_spec);
        let service_rx = register_finder_service();

        // App-level IPC listener (`delphin-notify`).
        if let Some(ipc_rx) = ipc_rx {
            cx.spawn(async move |cx| {
                while let Ok(msg) = ipc_rx.recv().await {
                    cx.update(|cx| match msg {
                        IpcMessage::AgentEvent {
                            pane_id,
                            agent,
                            event,
                            session_id,
                            cwd,
                            message,
                            tool_name,
                        } => {
                            let alert = cx.global_mut::<AppState>().agents.apply_hook_event(
                                pane_id, agent, event, session_id, cwd, message, tool_name,
                            );
                            if let Some(alert) = alert {
                                notify_agent_alert(&alert, cx);
                            }
                            set_dock_badge(cx.global::<AppState>().agents.waiting_count());
                            notify_all_workspaces(cx);
                        }
                        IpcMessage::OpenTab { cwd } => {
                            open_tab_in_active_window(cwd.map(PathBuf::from), cx);
                        }
                        IpcMessage::NewWindow { cwd } => {
                            open_workspace_window(None, cwd.map(PathBuf::from), None, false, cx);
                        }
                        IpcMessage::ToggleQuickTerminal => {
                            toggle_quick_terminal_from_app(cx);
                        }
                    });
                }
            })
            .detach();
        }

        // App-level global hotkey listener (quick terminal).
        if let Some(rx) = hotkey_rx {
            cx.spawn(async move |cx| {
                while rx.recv().await.is_ok() {
                    cx.update(toggle_quick_terminal_from_app);
                }
            })
            .detach();
        }

        // App-level Finder service listener ("Open in Delphin" / "New Delphin Window Here").
        if let Some(rx) = service_rx {
            cx.spawn(async move |cx| {
                while let Ok(req) = rx.recv().await {
                    cx.update(|cx| {
                        cx.activate(true);
                        match req {
                            FinderServiceRequest::OpenTab(dir) => {
                                open_tab_in_active_window(Some(dir), cx);
                            }
                            FinderServiceRequest::NewWindow(dir) => {
                                open_workspace_window(None, Some(dir), None, false, cx);
                            }
                        }
                    });
                }
            })
            .detach();
        }

        // Consume any folder passed at cold launch (e.g. Finder Open With / Quick Action / FinderSync).
        let mut initial_cwd: Option<PathBuf> = None;
        if let Ok(req) = open_dir_rx.try_recv() {
            match req {
                FinderServiceRequest::OpenTab(dir) | FinderServiceRequest::NewWindow(dir) => {
                    initial_cwd = Some(dir);
                }
            }
        }

        // App-level Dock folder drop / "Open With -> Delphin" / FinderSync URL listener.
        cx.spawn(async move |cx| {
            while let Ok(req) = open_dir_rx.recv().await {
                cx.update(|cx| {
                    cx.activate(true);
                    match req {
                        FinderServiceRequest::OpenTab(dir) => {
                            open_tab_in_active_window(Some(dir), cx);
                        }
                        FinderServiceRequest::NewWindow(dir) => {
                            open_workspace_window(None, Some(dir), None, false, cx);
                        }
                    }
                });
            }
        })
        .detach();

        // App-level macOS notification click listener -> focus pane across any open window.
        cx.spawn(async move |cx| {
            while let Ok(pane_id) = notify_click_rx.recv().await {
                cx.update(|cx| {
                    focus_pane_across_windows(&pane_id, cx);
                });
            }
        })
        .detach();

        // 1000ms background poll across all windows.
        cx.spawn(async move |cx| {
            loop {
                smol::Timer::after(Duration::from_millis(1000)).await;
                cx.update(poll_app_background);
            }
        })
        .detach();

        // Lightweight 120ms spinner tick while an agent is active; backs off to 1s when idle.
        cx.spawn(async move |cx| {
            loop {
                let mut active = false;
                cx.update(|cx| {
                    if cx.global::<AppState>().any_agent_active() {
                        active = true;
                        let app = cx.global_mut::<AppState>();
                        app.spinner_tick = (app.spinner_tick + 1) % 10;
                        notify_all_workspaces(cx);
                    }
                });
                let wait = if active {
                    Duration::from_millis(120)
                } else {
                    Duration::from_millis(1000)
                };
                smol::Timer::after(wait).await;
            }
        })
        .detach();

        // Live 5h / weekly subscription quota poller (`agy usage --json`, every 60s).
        cx.spawn(async move |cx| {
            smol::Timer::after(Duration::from_millis(400)).await;
            loop {
                cx.update(refresh_agy_quota_async);
                smol::Timer::after(Duration::from_secs(60)).await;
            }
        })
        .detach();

        // Periodically return unused libmalloc heap pages to macOS (after startup burst + every 30s).
        cx.spawn(async move |_| {
            smol::Timer::after(Duration::from_millis(2500)).await;
            loop {
                trim_memory();
                smol::Timer::after(Duration::from_secs(30)).await;
            }
        })
        .detach();

        let initial_cwd = initial_cwd.or_else(|| {
            launch_dir(
                std::env::current_dir().ok(),
                std::env::var_os("HOME").map(PathBuf::from),
            )
        });
        open_workspace_window(None, initial_cwd, None, true, cx);
    });
}

/// Directory the app was started from, if that says anything: Finder and the
/// Dock start apps in `/`, and `$HOME` is already the default.
fn launch_dir(current: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    current.filter(|dir| dir.as_os_str() != "/" && Some(dir) != home.as_ref())
}

fn parse_open_url(url: &str) -> Option<FinderServiceRequest> {
    if let Some(rest) = url.strip_prefix("delphin://") {
        let (host, query) = rest.split_once('?').unwrap_or((rest, ""));
        for pair in query.split('&') {
            if let Some(val) = pair.strip_prefix("dir=") {
                let decoded = delphin_term::osc::percent_decode(&val.replace('+', " "));
                if let Some(dir) = normalize_finder_dir(&decoded) {
                    return Some(if host.eq_ignore_ascii_case("new-window") {
                        FinderServiceRequest::NewWindow(dir)
                    } else {
                        FinderServiceRequest::OpenTab(dir)
                    });
                }
            }
        }
        return None;
    }

    let raw = url.strip_prefix("file://").unwrap_or(url);
    let decoded = delphin_term::osc::percent_decode(raw);
    normalize_finder_dir(&decoded).map(FinderServiceRequest::OpenTab)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_first_start_and_config_dir_flags() {
        let opts = parse_launch_options(
            ["delphin", "--first-start", "--config-dir", "/tmp/dev-cfg"],
            None,
        );
        assert!(opts.force_onboarding);
        assert_eq!(opts.config_dir, Some(PathBuf::from("/tmp/dev-cfg")));

        let opts_eq = parse_launch_options(
            ["delphin", "--setup-wizard", "--config-dir=/tmp/dev-eq"],
            None,
        );
        assert!(opts_eq.force_onboarding);
        assert_eq!(opts_eq.config_dir, Some(PathBuf::from("/tmp/dev-eq")));

        let opts_env = parse_launch_options(["delphin"], Some("1"));
        assert!(opts_env.force_onboarding);
        assert_eq!(opts_env.config_dir, None);

        let opts_default = parse_launch_options(["delphin"], Some("0"));
        assert!(!opts_default.force_onboarding);
        assert_eq!(opts_default.config_dir, None);
    }

    #[test]
    fn parses_delphin_open_and_new_window_urls() {
        let tmp = std::env::temp_dir();
        let tmp_str = tmp.to_string_lossy();
        let encoded = tmp_str.replace(' ', "%20");
        let open_url = format!("delphin://open?dir={encoded}");
        let new_win_url = format!("delphin://new-window?dir={encoded}");

        assert!(matches!(
            parse_open_url(&open_url),
            Some(FinderServiceRequest::OpenTab(_))
        ));
        assert!(matches!(
            parse_open_url(&new_win_url),
            Some(FinderServiceRequest::NewWindow(_))
        ));
        assert!(parse_open_url("delphin://open").is_none());
        assert!(parse_open_url("delphin://open?dir=").is_none());
    }

    #[test]
    fn launch_dir_ignores_root_and_home() {
        let home = Some(PathBuf::from("/Users/me"));
        let dir = |p: &str| launch_dir(Some(PathBuf::from(p)), home.clone());
        assert_eq!(dir("/"), None);
        assert_eq!(dir("/Users/me"), None);
        assert_eq!(dir("/Users/me/proj"), Some(PathBuf::from("/Users/me/proj")));
    }
}
