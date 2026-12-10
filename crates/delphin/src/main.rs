mod actions;
mod app_state;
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
    init_notifications, register_finder_service, register_global_hotkey, set_dock_badge,
    trim_memory,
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

    let (open_dir_tx, open_dir_rx) = smol::channel::unbounded::<String>();
    let app = gpui_platform::application();
    app.on_open_urls(move |urls| {
        for url in urls {
            let path = url.strip_prefix("file://").unwrap_or(&url);
            let _ = open_dir_tx.try_send(path.to_string());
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

        // App-level Finder service listener ("New delphin Tab Here").
        if let Some(rx) = service_rx {
            cx.spawn(async move |cx| {
                while let Ok(dir) = rx.recv().await {
                    cx.update(|cx| {
                        open_tab_in_active_window(Some(PathBuf::from(dir)), cx);
                    });
                }
            })
            .detach();
        }

        // App-level Dock folder drop listener.
        cx.spawn(async move |cx| {
            while let Ok(dir) = open_dir_rx.recv().await {
                cx.update(|cx| {
                    open_tab_in_active_window(Some(PathBuf::from(dir)), cx);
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

        open_workspace_window(None, None, None, true, cx);
    });
}
