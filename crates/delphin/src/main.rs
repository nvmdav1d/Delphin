mod actions;
mod app_state;
mod onboarding;
mod palette;
mod pane_tree;
mod quick_terminal;
mod settings_ui;
mod widgets;
mod workspace;

use std::path::PathBuf;
use std::time::Duration;

use delphin_config::{default_config_path, load_config};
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

fn main() {
    let sock_path = default_socket_path();
    let ipc_server = IpcServer::bind(sock_path.clone()).expect("failed to bind Delphin IPC socket");
    let sock_str = sock_path.to_string_lossy().into_owned();
    let ipc_rx = ipc_server.rx.clone();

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

        cx.set_global(AppState::new(sock_str));
        register_keybindings(&initial_keybinds, cx);
        register_menus(cx);
        let notify_click_rx = init_notifications();

        let hotkey_rx = register_global_hotkey(&hotkey_spec);
        let service_rx = register_finder_service();

        // App-level IPC listener (`delphin-notify`).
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
                            pane_id,
                            agent,
                            event,
                            session_id,
                            cwd,
                            message,
                            tool_name,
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

        open_workspace_window(None, initial_cwd, None, true, cx);
    });
}

fn parse_open_url(url: &str) -> Option<FinderServiceRequest> {
    if let Some(rest) = url.strip_prefix("delphin://") {
        let (host, query) = rest.split_once('?').unwrap_or((rest, ""));
        for pair in query.split('&') {
            if let Some(val) = pair.strip_prefix("dir=") {
                let decoded = percent_decode_path(&val.replace('+', " "));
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
    let decoded = percent_decode_path(raw);
    normalize_finder_dir(&decoded).map(FinderServiceRequest::OpenTab)
}

fn percent_decode_path(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
