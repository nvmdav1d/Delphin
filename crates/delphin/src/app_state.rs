//! App-wide shared state (`AppState` global) coordinating multiple windows, agents, and the quick terminal.

use std::path::PathBuf;
use std::sync::Arc;

use delphin_agents::{AgentRegistry, AgyQuotaSnapshot, AgyUsageTracker, fetch_agy_quota};
use delphin_config::Config;
use delphin_macos::{is_app_active, is_dark_mode, send_notification, set_dock_badge};
use gpui::{
    App, Bounds, Global, Pixels, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowHandle, WindowOptions, point, prelude::*, px, size,
};

use crate::pane_tree::Tab;
use crate::quick_terminal::QuickTerminalController;
use crate::workspace::{Workspace, WorkspaceLaunchOpts, load_saved_window_bounds};

pub struct AppState {
    pub sock_path: String,
    pub config: Config,
    pub windows: Vec<WindowHandle<Workspace>>,
    pub agents: AgentRegistry,
    pub agy_usage: AgyUsageTracker,
    pub agy_quota: Option<Arc<AgyQuotaSnapshot>>,
    pub agy_quota_loading: bool,
    pub quick_terminal: QuickTerminalController,
    pub spinner_tick: usize,
    pub force_onboarding: bool,
}

impl Global for AppState {}

impl AppState {
    pub fn new(sock_path: String, config: Config, force_onboarding: bool) -> Self {
        let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
        let agy_usage = AgyUsageTracker::new(&home);
        Self {
            sock_path,
            config,
            windows: Vec::new(),
            agents: AgentRegistry::new(),
            agy_usage,
            agy_quota: None,
            agy_quota_loading: false,
            quick_terminal: QuickTerminalController::new(),
            spinner_tick: 0,
            force_onboarding,
        }
    }

    pub fn any_agent_active(&self) -> bool {
        self.agents
            .sessions()
            .iter()
            .any(|s| s.state == delphin_agents::AgentState::Working)
            || self
                .agy_usage
                .snapshot()
                .active
                .as_ref()
                .is_some_and(|u| u.is_running)
    }
}

/// Fetch live subscription 5h/weekly quota via `agy usage --json` off the UI thread.
pub fn refresh_agy_quota_async(cx: &mut App) {
    if cx.global::<AppState>().agy_quota_loading {
        return;
    }
    cx.global_mut::<AppState>().agy_quota_loading = true;

    let bg = cx.background_executor().spawn(async { fetch_agy_quota() });
    cx.spawn(async move |cx| {
        let res = bg.await;
        cx.update(|cx| {
            let app = cx.global_mut::<AppState>();
            app.agy_quota_loading = false;
            let mut changed = false;
            match res {
                Ok(snap) => {
                    let same = app
                        .agy_quota
                        .as_ref()
                        .is_some_and(|prev| prev.groups == snap.groups && prev.error.is_none());
                    app.agy_quota = Some(Arc::new(snap));
                    changed = !same;
                }
                Err(err) => {
                    if let Some(prev) = app.agy_quota.as_mut() {
                        if prev.error.as_deref() != Some(err.as_str()) {
                            let mut updated = (**prev).clone();
                            updated.error = Some(err);
                            *prev = Arc::new(updated);
                            changed = true;
                        }
                    } else {
                        let now = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs())
                            .unwrap_or(0);
                        app.agy_quota = Some(Arc::new(AgyQuotaSnapshot {
                            groups: Vec::new(),
                            fetched_unix_secs: now,
                            error: Some(err),
                        }));
                        changed = true;
                    }
                }
            }
            if changed {
                notify_all_workspaces(cx);
            }
        });
    })
    .detach();
}

pub fn prune_windows(cx: &mut App) {
    let alive: Vec<WindowHandle<Workspace>> = cx
        .global::<AppState>()
        .windows
        .iter()
        .copied()
        .filter(|h| h.read(cx).is_ok())
        .collect();
    cx.global_mut::<AppState>().windows = alive;
}

pub fn open_workspace_window(
    initial_tab: Option<Tab>,
    initial_cwd: Option<PathBuf>,
    bounds: Option<Bounds<Pixels>>,
    restore_session_if_first: bool,
    cx: &mut App,
) {
    prune_windows(cx);
    let cfg = cx.global::<AppState>().config.clone();
    let is_first = cx.global::<AppState>().windows.is_empty();

    let resolved_bounds = bounds
        .or_else(|| {
            if is_first && cfg.window.restore_session && restore_session_if_first {
                load_saved_window_bounds()
            } else {
                None
            }
        })
        .unwrap_or_else(|| {
            let mut b = Bounds::centered(None, size(px(1140.0), px(740.0)), cx);
            if !is_first {
                let offset = px((cx.global::<AppState>().windows.len().min(6) as f32) * 26.0);
                b.origin.x += offset;
                b.origin.y += offset;
            }
            b
        });

    let clamped_bounds = clamp_bounds_to_display(resolved_bounds, cx);
    let initial_bg = if cfg.window.blur {
        WindowBackgroundAppearance::Blurred
    } else if cfg.window.opacity < 0.999 {
        WindowBackgroundAppearance::Transparent
    } else {
        WindowBackgroundAppearance::Opaque
    };

    let traffic_light_y = ((cfg.window.tab_bar_height.clamp(28.0, 48.0) - 14.0) / 2.0).max(7.0);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(clamped_bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("Delphin".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(12.0), px(traffic_light_y))),
        }),
        is_resizable: true,
        is_minimizable: true,
        app_owns_titlebar_drag: true,
        window_min_size: Some(size(px(520.0), px(320.0))),
        window_background: initial_bg,
        ..Default::default()
    };

    let sock_path = cx.global::<AppState>().sock_path.clone();
    let force_onboarding = if is_first && cx.global::<AppState>().force_onboarding {
        cx.global_mut::<AppState>().force_onboarding = false;
        true
    } else {
        false
    };
    let allow_restore = is_first && initial_tab.is_none() && restore_session_if_first;

    let open_task = cx.open_window(options, move |window, cx| {
        cx.new(|cx| {
            Workspace::new_with(
                WorkspaceLaunchOpts {
                    sock_path,
                    initial_tab,
                    initial_cwd,
                    is_first_window: is_first,
                    allow_restore,
                    force_onboarding,
                },
                window,
                cx,
            )
        })
    });

    cx.spawn(async move |cx| {
        if let Ok(handle) = open_task.await {
            cx.update(|cx| {
                cx.global_mut::<AppState>().windows.push(handle);
                cx.activate(true);
            });
        }
    })
    .detach();
}

fn clamp_bounds_to_display(mut b: Bounds<Pixels>, cx: &App) -> Bounds<Pixels> {
    let display = cx
        .displays()
        .into_iter()
        .find(|d| {
            let db = d.bounds();
            let center = point(
                b.origin.x + b.size.width / 2.0,
                b.origin.y + b.size.height / 2.0,
            );
            db.contains(&center)
        })
        .or_else(|| cx.primary_display());
    let Some(disp) = display else {
        return b;
    };
    let db = disp.bounds();
    b.size.width = b.size.width.max(px(520.0)).min(db.size.width);
    b.size.height = b.size.height.max(px(320.0)).min(db.size.height);
    let max_x = (db.origin.x + db.size.width - b.size.width).max(db.origin.x);
    let max_y = (db.origin.y + db.size.height - b.size.height).max(db.origin.y);
    b.origin.x = b.origin.x.clamp(db.origin.x, max_x);
    b.origin.y = b.origin.y.clamp(db.origin.y, max_y);
    b
}

pub fn notify_all_workspaces(cx: &mut App) {
    prune_windows(cx);
    let handles = cx.global::<AppState>().windows.clone();
    for h in handles {
        let _ = h.update(cx, |_, _, cx| cx.notify());
    }
}

pub fn open_tab_in_active_window(cwd: Option<PathBuf>, cx: &mut App) {
    prune_windows(cx);
    let target = active_workspace_handle(cx);
    if let Some(h) = target {
        let _ = h.update(cx, |ws, window, cx| {
            ws.open_tab_in_and_focus(cwd, None, window, cx);
            window.activate_window();
        });
        cx.activate(true);
    } else {
        open_workspace_window(None, cwd, None, false, cx);
    }
}

pub fn active_workspace_handle(cx: &App) -> Option<WindowHandle<Workspace>> {
    if let Some(active) = cx.active_window()
        && let Some(h) = cx
            .global::<AppState>()
            .windows
            .iter()
            .copied()
            .find(|h| h.window_id() == active.window_id())
    {
        return Some(h);
    }
    cx.global::<AppState>().windows.first().copied()
}

pub fn focus_pane_across_windows(pane_id: &str, cx: &mut App) -> bool {
    prune_windows(cx);
    let handles = cx.global::<AppState>().windows.clone();
    for h in handles {
        if let Ok(true) = h.update(cx, |ws, window, cx| {
            if ws.focus_pane_by_id(pane_id, window, cx) {
                window.activate_window();
                true
            } else {
                false
            }
        }) {
            cx.activate(true);
            return true;
        }
    }
    false
}

pub fn find_tab_drop_target(
    source_window_id: gpui::WindowId,
    screen_pos: gpui::Point<Pixels>,
    cx: &App,
) -> Option<WindowHandle<Workspace>> {
    for &h in &cx.global::<AppState>().windows {
        if h.window_id() == source_window_id {
            continue;
        }
        if let Ok(ws) = h.read(cx) {
            let b = ws.window_bounds;
            if b.size.width <= px(0.0) || b.size.height <= px(0.0) {
                continue;
            }
            let tabbar_h = ws.config.window.tab_bar_height.clamp(28.0, 48.0);
            let in_x = screen_pos.x >= b.origin.x && screen_pos.x <= b.origin.x + b.size.width;
            let in_y = screen_pos.y >= b.origin.y - px(8.0)
                && screen_pos.y <= b.origin.y + px(tabbar_h + 24.0);
            if in_x && in_y {
                return Some(h);
            }
        }
    }
    None
}

pub fn set_tab_drop_highlight(target: Option<gpui::WindowId>, cx: &mut App) {
    prune_windows(cx);
    let handles = cx.global::<AppState>().windows.clone();
    for h in handles {
        let should_highlight = target == Some(h.window_id());
        let _ = h.update(cx, |ws, _, cx| {
            if ws.tab_drop_highlight != should_highlight {
                ws.tab_drop_highlight = should_highlight;
                cx.notify();
            }
        });
    }
}

pub fn merge_all_windows_into(target: WindowHandle<Workspace>, cx: &mut App) {
    prune_windows(cx);
    let others: Vec<WindowHandle<Workspace>> = cx
        .global::<AppState>()
        .windows
        .iter()
        .copied()
        .filter(|&h| h != target)
        .collect();
    if others.is_empty() {
        return;
    }

    let mut collected_tabs = Vec::new();
    for h in others {
        if let Ok(tabs) = h.update(cx, |ws, window, _cx| {
            let tabs = std::mem::take(&mut ws.tabs);
            window.remove_window();
            tabs
        }) {
            collected_tabs.extend(tabs);
        }
    }
    if !collected_tabs.is_empty() {
        let _ = target.update(cx, |ws, window, cx| {
            ws.adopt_tabs(collected_tabs, window, cx);
            window.activate_window();
        });
    }
    prune_windows(cx);
}

pub fn send_to_pane_across_windows(pane_id: &str, bytes: Vec<u8>, cx: &mut App) {
    prune_windows(cx);
    let handles = cx.global::<AppState>().windows.clone();
    for h in handles {
        if let Ok(true) = h.update(cx, |ws, _, cx| ws.write_bytes_to_pane(pane_id, &bytes, cx)) {
            return;
        }
    }
}

pub fn toggle_quick_terminal_from_app(cx: &mut App) {
    prune_windows(cx);
    let target = active_workspace_handle(cx);
    if let Some(h) = target {
        let _ = h.update(cx, |ws, _, cx| ws.toggle_quick_terminal(cx));
    } else {
        let cfg = cx.global::<AppState>().config.clone();
        let style =
            crate::workspace::Workspace::terminal_style_from_config(&cfg, is_dark_mode(), 0.0);
        let opts = crate::workspace::Workspace::spawn_options_from_config(
            &cfg,
            &cx.global::<AppState>().sock_path,
            None,
            None,
        );
        let mut qt = cx.global::<AppState>().quick_terminal.clone();
        qt.toggle(opts, style, cfg.quick_terminal.height, cfg.window.blur, cx);
    }
}

pub fn notify_agent_alert(alert: &delphin_agents::AgentAlert, cx: &mut App) {
    let cfg = cx.global::<AppState>().config.clone();
    let should_notify = match alert.state {
        delphin_agents::AgentState::NeedsInput => {
            cfg.agents.notify_on.iter().any(|s| s == "needs_input")
        }
        delphin_agents::AgentState::Done => cfg.agents.notify_on.iter().any(|s| s == "done"),
        _ => false,
    };
    if !should_notify {
        return;
    }
    if cfg.agents.notify_only_when_unfocused
        && is_app_active()
        && let Some(active_h) = active_workspace_handle(cx)
        && let Ok(Some(active_pane_id)) = active_h.read_with(cx, |ws, cx| ws.active_pane_id(cx))
        && active_pane_id == alert.pane_id
    {
        return;
    }
    let loc = alert
        .cwd
        .as_deref()
        .and_then(|p| p.rsplit('/').next())
        .unwrap_or("terminal");
    let title = match alert.state {
        delphin_agents::AgentState::NeedsInput => {
            format!("{} needs input in {loc}", alert.agent.display_name())
        }
        delphin_agents::AgentState::Done => {
            format!("{} finished in {loc}", alert.agent.display_name())
        }
        _ => alert.agent.display_name().to_string(),
    };
    let body = alert
        .message
        .as_deref()
        .unwrap_or("Click to return to Delphin");
    send_notification(&alert.pane_id, &title, body);
    set_dock_badge(cx.global::<AppState>().agents.waiting_count());
}

pub fn poll_app_background(cx: &mut App) {
    prune_windows(cx);
    let handles = cx.global::<AppState>().windows.clone();
    let dark = is_dark_mode();

    let mut all_panes = Vec::new();
    let mut active_agy_session: Option<String> = None;
    let active_h = active_workspace_handle(cx);

    for h in &handles {
        let _ = h.update(cx, |ws, _, cx| {
            ws.sync_dark_mode(dark, cx);
            ws.refresh_pane_cwds(cx);
            all_panes.extend(ws.pane_poll_infos(cx));
            if Some(*h) == active_h {
                active_agy_session = ws.active_agy_session_id(cx);
            }
        });
    }

    let mut changed = false;
    {
        let app = cx.global_mut::<AppState>();
        for (pane_id, raw_fd, cwd) in &all_panes {
            if app.agents.poll_pane(pane_id, *raw_fd, cwd.clone()) {
                changed = true;
            }
        }
        if app.agy_usage.refresh(active_agy_session.as_deref()) {
            changed = true;
        }
    }

    let waiting = cx.global::<AppState>().agents.waiting_count();
    set_dock_badge(waiting);

    for h in &handles {
        let _ = h.update(cx, |ws, _, cx| {
            if ws.poll_window_background(cx) || changed {
                cx.notify();
            }
        });
    }
}
