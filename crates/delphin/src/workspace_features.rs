//! Modular `Workspace` feature implementations:
//! - Startup scripts (app open, new window, new tab, split panes)
//! - Layout presets, Zen focus mode, and chrome customization setters
//! - Saved Workspace Layouts & Profiles
//! - Project / Git Repo Switcher
//! - Fuzzy Shell History Palette

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use delphin_config::{
    BarPosition, LayoutPreset, SidebarPosition, TabBarStyle, TabCloseMode, default_config_path,
    remove_config_key, resolve_startup_command, update_config_file,
};
use delphin_term::TerminalView;
use gpui::{Context, Entity, Focusable, Window};

use crate::layouts::{LayoutPaneNode, LayoutTab, SavedLayout, load_layouts, save_layouts};
use crate::palette::{OverlayMode, StartupDraft, StartupDraftField};
use crate::pane_tree::{PaneNode, SplitAxis, Tab};
use crate::projects::discover_projects;
use crate::shell_history::load_shell_history;
use crate::workspace::{Workspace, shell_quote};

impl Workspace {
    // ── Startup Scripts ────────────────────────────────────────────────────────

    pub(crate) fn schedule_startup_script(
        &self,
        view: &Entity<TerminalView>,
        script: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if !self.config.startup.enabled {
            return;
        }
        let Some(cmd) = script.and_then(resolve_startup_command) else {
            return;
        };
        let delay = Duration::from_millis(self.config.startup.delay_ms.clamp(20, 3_000));
        let term = view.read(cx).terminal.clone();
        cx.spawn(async move |_this, cx| {
            smol::Timer::after(delay).await;
            term.update(cx, |t, _| {
                let mut line = cmd;
                line.push('\r');
                t.write_bytes(line.into_bytes());
            });
        })
        .detach();
    }

    pub fn begin_edit_startup_script(&mut self, field: StartupDraftField, cx: &mut Context<Self>) {
        let current = match field {
            StartupDraftField::AppOpen => self.config.startup.on_app_open.clone(),
            StartupDraftField::NewWindow => self.config.startup.on_new_window.clone(),
            StartupDraftField::NewTab => self.config.startup.on_new_tab.clone(),
        }
        .unwrap_or_default();
        self.startup_draft = Some(StartupDraft {
            field,
            value: current,
        });
        cx.notify();
    }

    pub fn commit_startup_draft(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.startup_draft.take() else {
            return;
        };
        let trimmed = draft.value.trim().to_string();
        let val = (!trimmed.is_empty()).then_some(trimmed);
        self.set_startup_script(draft.field, val, cx);
    }

    pub fn set_startup_script(
        &mut self,
        field: StartupDraftField,
        cmd: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.startup_draft = None;
        let key = match field {
            StartupDraftField::AppOpen => "on_app_open",
            StartupDraftField::NewWindow => "on_new_window",
            StartupDraftField::NewTab => "on_new_tab",
        };
        let path = default_config_path();
        let res = match cmd.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(v) => update_config_file(&path, &["startup", key], v.into()),
            None => remove_config_key(&path, &["startup", key]),
        };
        match res {
            Ok(()) => {
                self.reload_config(cx);
                let msg = match cmd {
                    Some(ref c) if !c.trim().is_empty() => format!("Startup script saved: {c}"),
                    _ => "Startup script cleared".to_string(),
                };
                self.show_toast(msg, cx);
            }
            Err(e) => self.show_toast(format!("Failed to save startup script: {e}"), cx),
        }
    }

    pub fn toggle_startup_enabled(&mut self, cx: &mut Context<Self>) {
        let next = !self.config.startup.enabled;
        if let Err(e) =
            update_config_file(&default_config_path(), &["startup", "enabled"], next.into())
        {
            self.show_toast(format!("Failed to save setting: {e}"), cx);
        } else {
            self.reload_config(cx);
        }
    }

    pub fn toggle_startup_run_on_split(&mut self, cx: &mut Context<Self>) {
        let next = !self.config.startup.run_on_split;
        if let Err(e) = update_config_file(
            &default_config_path(),
            &["startup", "run_on_split"],
            next.into(),
        ) {
            self.show_toast(format!("Failed to save setting: {e}"), cx);
        } else {
            self.reload_config(cx);
        }
    }

    pub fn set_startup_delay_ms(&mut self, ms: u64, cx: &mut Context<Self>) {
        if let Err(e) = update_config_file(
            &default_config_path(),
            &["startup", "delay_ms"],
            (ms as i64).into(),
        ) {
            self.show_toast(format!("Failed to save delay: {e}"), cx);
        } else {
            self.reload_config(cx);
        }
    }

    // ── Layout Presets, Zen Mode & Chrome Customization ───────────────────────

    pub fn apply_layout_preset(
        &mut self,
        preset: LayoutPreset,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = default_config_path();
        let mut updates: Vec<(&[&str], delphin_config::TomlValue)> =
            vec![(&["window", "layout_preset"], preset.as_str().into())];

        match preset {
            LayoutPreset::Balanced => {
                updates.push((&["window", "tab_bar_style"], "pills".into()));
                updates.push((&["window", "hide_tab_bar_when_single"], false.into()));
                updates.push((&["window", "show_statusbar"], true.into()));
                updates.push((&["window", "statusbar_position"], "bottom".into()));
                updates.push((&["window", "show_pane_headers"], true.into()));
                updates.push((&["window", "compact_chrome"], false.into()));
                updates.push((&["window", "pane_gap"], 0.0.into()));
                updates.push((&["window", "pane_corner_radius"], 0.0.into()));
                self.zen_saved_window = None;
            }
            LayoutPreset::Minimal => {
                updates.push((&["window", "tab_bar_style"], "minimal".into()));
                updates.push((&["window", "hide_tab_bar_when_single"], true.into()));
                updates.push((&["window", "show_statusbar"], true.into()));
                updates.push((&["window", "show_pane_headers"], false.into()));
                updates.push((&["window", "compact_chrome"], true.into()));
                updates.push((&["window", "pane_gap"], 4.0.into()));
                updates.push((&["window", "pane_corner_radius"], 6.0.into()));
                self.sidebar_open = false;
                self.zen_saved_window = None;
            }
            LayoutPreset::AgentCenter => {
                updates.push((&["window", "tab_bar_style"], "pills".into()));
                updates.push((&["window", "hide_tab_bar_when_single"], false.into()));
                updates.push((&["window", "show_statusbar"], true.into()));
                updates.push((&["window", "statusbar_position"], "bottom".into()));
                updates.push((&["window", "show_pane_headers"], true.into()));
                updates.push((&["window", "compact_chrome"], false.into()));
                updates.push((&["window", "pane_gap"], 6.0.into()));
                updates.push((&["window", "pane_corner_radius"], 8.0.into()));
                self.sidebar_open = true;
                self.zen_saved_window = None;
            }
            LayoutPreset::Zen => {
                if self.zen_saved_window.is_none() {
                    self.zen_saved_window = Some((
                        self.config.window.show_statusbar,
                        self.config.window.hide_tab_bar_when_single,
                        self.config.window.show_pane_headers,
                        self.sidebar_open,
                    ));
                }
                updates.push((&["window", "hide_tab_bar_when_single"], true.into()));
                updates.push((&["window", "show_statusbar"], false.into()));
                updates.push((&["window", "show_pane_headers"], false.into()));
                updates.push((&["window", "compact_chrome"], true.into()));
                self.sidebar_open = false;
            }
            LayoutPreset::Custom => {}
        }

        let mut err_msg = None;
        for (keys, val) in updates {
            if let Err(e) = update_config_file(&path, keys, val) {
                err_msg = Some(e.to_string());
                break;
            }
        }
        if let Some(e) = err_msg {
            self.show_toast(format!("Failed to apply layout preset: {e}"), cx);
        } else {
            self.reload_config(cx);
            self.show_toast(format!("Layout preset: {}", preset.display_name()), cx);
        }
        let _ = window;
    }

    pub fn toggle_zen_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.config.window.layout_preset == LayoutPreset::Zen {
            if let Some((show_sb, hide_single, show_hdr, sidebar)) = self.zen_saved_window.take() {
                let path = default_config_path();
                let _ = update_config_file(&path, &["window", "layout_preset"], "balanced".into());
                let _ = update_config_file(&path, &["window", "show_statusbar"], show_sb.into());
                let _ = update_config_file(
                    &path,
                    &["window", "hide_tab_bar_when_single"],
                    hide_single.into(),
                );
                let _ =
                    update_config_file(&path, &["window", "show_pane_headers"], show_hdr.into());
                self.sidebar_open = sidebar;
                self.reload_config(cx);
                self.show_toast("Exited Zen Focus Mode".to_string(), cx);
            } else {
                self.apply_layout_preset(LayoutPreset::Balanced, window, cx);
            }
        } else {
            self.apply_layout_preset(LayoutPreset::Zen, window, cx);
        }
    }

    fn write_window_custom(
        &mut self,
        key: &str,
        val: delphin_config::TomlValue,
        cx: &mut Context<Self>,
    ) {
        let path = default_config_path();
        if let Err(e) = update_config_file(&path, &["window", key], val) {
            self.show_toast(format!("Failed to save setting: {e}"), cx);
        } else {
            let _ = update_config_file(&path, &["window", "layout_preset"], "custom".into());
            self.reload_config(cx);
        }
    }

    pub fn set_tab_bar_style(&mut self, style: TabBarStyle, cx: &mut Context<Self>) {
        let val = match style {
            TabBarStyle::Pills => "pills",
            TabBarStyle::Underline => "underline",
            TabBarStyle::Minimal => "minimal",
        };
        self.write_window_custom("tab_bar_style", val.into(), cx);
    }

    pub fn toggle_show_statusbar(&mut self, cx: &mut Context<Self>) {
        let next = !self.config.window.show_statusbar;
        self.write_window_custom("show_statusbar", next.into(), cx);
    }

    pub fn set_tab_close_mode(&mut self, mode: TabCloseMode, cx: &mut Context<Self>) {
        self.write_window_custom("tab_show_close_button", mode.as_str().into(), cx);
    }

    pub fn toggle_hide_single_tab(&mut self, cx: &mut Context<Self>) {
        let next = !self.config.window.hide_tab_bar_when_single;
        self.write_window_custom("hide_tab_bar_when_single", next.into(), cx);
    }

    pub fn toggle_tab_show_index(&mut self, cx: &mut Context<Self>) {
        let next = !self.config.window.tab_show_index;
        self.write_window_custom("tab_show_index", next.into(), cx);
    }

    pub fn toggle_tab_show_agent_badge(&mut self, cx: &mut Context<Self>) {
        let next = !self.config.window.tab_show_agent_badge;
        self.write_window_custom("tab_show_agent_badge", next.into(), cx);
    }

    pub fn toggle_compact_chrome(&mut self, cx: &mut Context<Self>) {
        let next = !self.config.window.compact_chrome;
        self.write_window_custom("compact_chrome", next.into(), cx);
    }

    pub fn toggle_statusbar_show_cwd(&mut self, cx: &mut Context<Self>) {
        let next = !self.config.window.statusbar_show_cwd;
        self.write_window_custom("statusbar_show_cwd", next.into(), cx);
    }

    pub fn toggle_statusbar_show_pane_count(&mut self, cx: &mut Context<Self>) {
        let next = !self.config.window.statusbar_show_pane_count;
        self.write_window_custom("statusbar_show_pane_count", next.into(), cx);
    }

    pub fn set_pane_gap(&mut self, gap: f32, cx: &mut Context<Self>) {
        self.write_window_custom("pane_gap", (gap as f64).into(), cx);
    }

    pub fn set_pane_corner_radius(&mut self, radius: f32, cx: &mut Context<Self>) {
        self.write_window_custom("pane_corner_radius", (radius as f64).into(), cx);
    }

    pub fn set_statusbar_position_custom(&mut self, pos: BarPosition, cx: &mut Context<Self>) {
        let val = match pos {
            BarPosition::Bottom => "bottom",
            BarPosition::Top => "top",
        };
        self.write_window_custom("statusbar_position", val.into(), cx);
    }

    pub fn set_sidebar_position_custom(&mut self, pos: SidebarPosition, cx: &mut Context<Self>) {
        let val = match pos {
            SidebarPosition::Right => "right",
            SidebarPosition::Left => "left",
        };
        self.write_window_custom("sidebar_position", val.into(), cx);
    }

    // ── Project / Git Repo Switcher ────────────────────────────────────────────

    pub fn open_project_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.overlay, Some(OverlayMode::ProjectSwitcher { .. })) {
            self.overlay = None;
            self.focus_active_pane(window, cx);
            cx.notify();
            return;
        }
        let active_cwds: Vec<PathBuf> = self
            .tabs
            .iter()
            .filter_map(|t| {
                t.active_pane
                    .read(cx)
                    .terminal
                    .read(cx)
                    .cwd
                    .as_deref()
                    .map(PathBuf::from)
            })
            .collect();
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));

        self.overlay = Some(OverlayMode::ProjectSwitcher {
            query: String::new(),
            projects: Vec::new(),
            loading: true,
            selected: 0,
        });
        window.focus(&self.focus_handle, cx);
        cx.notify();

        let bg = cx
            .background_executor()
            .spawn(async move { discover_projects(&home, &active_cwds) });
        cx.spawn(async move |this, cx| {
            let found = bg.await;
            let _ = this.update(cx, |ws, cx| {
                if let Some(OverlayMode::ProjectSwitcher {
                    projects, loading, ..
                }) = ws.overlay.as_mut()
                {
                    *projects = found;
                    *loading = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn open_project_path(
        &mut self,
        path: PathBuf,
        split: bool,
        cd_in_place: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlay = None;
        if cd_in_place {
            if let Some(tab) = self.tabs.get(self.active_tab) {
                let cmd = format!("cd {}\r", shell_quote(&path.to_string_lossy()));
                let pane = tab.active_pane.clone();
                pane.update(cx, |v, cx| {
                    v.terminal
                        .update(cx, |t, _| t.write_bytes(cmd.into_bytes()));
                });
                self.focus_active_pane(window, cx);
            }
            cx.notify();
            return;
        }
        if split {
            self.split_active(SplitAxis::Vertical, Some(path), None, window, cx);
            return;
        }
        // If a tab is already in this exact directory, switch to it instead of duplicating!
        let existing = self.tabs.iter().position(|t| {
            t.active_pane
                .read(cx)
                .terminal
                .read(cx)
                .cwd
                .as_deref()
                .is_some_and(|c| Path::new(c) == path)
        });
        if let Some(idx) = existing {
            self.select_tab(idx, window, cx);
        } else {
            self.open_tab_in_and_focus(Some(path), None, window, cx);
        }
        cx.notify();
    }

    // ── Fuzzy Shell History Palette ────────────────────────────────────────────

    pub fn open_shell_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.overlay, Some(OverlayMode::ShellHistory { .. })) {
            self.overlay = None;
            self.focus_active_pane(window, cx);
            cx.notify();
            return;
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));

        self.overlay = Some(OverlayMode::ShellHistory {
            query: String::new(),
            entries: Vec::new(),
            loading: true,
            selected: 0,
        });
        window.focus(&self.focus_handle, cx);
        cx.notify();

        let bg = cx
            .background_executor()
            .spawn(async move { load_shell_history(&home, 2_500) });
        cx.spawn(async move |this, cx| {
            let loaded = bg.await;
            let _ = this.update(cx, |ws, cx| {
                if let Some(OverlayMode::ShellHistory {
                    entries, loading, ..
                }) = ws.overlay.as_mut()
                {
                    *entries = loaded;
                    *loading = false;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn insert_shell_history_command(
        &mut self,
        cmd: &str,
        execute: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlay = None;
        if let Some(tab) = self.tabs.get(self.active_tab) {
            let pane = tab.active_pane.clone();
            let mut bytes = cmd.as_bytes().to_vec();
            if execute {
                bytes.push(b'\r');
            }
            pane.update(cx, |v, cx| {
                v.terminal.update(cx, |t, _| t.write_bytes(bytes));
            });
            let focus = pane.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    // ── Saved Workspace Layouts & Profiles ────────────────────────────────────

    pub fn open_layouts_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.overlay, Some(OverlayMode::Layouts { .. })) {
            self.overlay = None;
            self.focus_active_pane(window, cx);
            cx.notify();
            return;
        }
        let layouts = load_layouts();
        self.overlay = Some(OverlayMode::Layouts {
            query: String::new(),
            layouts,
            selected: 0,
            saving_name: None,
        });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub fn open_save_layout_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let layouts = load_layouts();
        self.overlay = Some(OverlayMode::Layouts {
            query: String::new(),
            layouts,
            selected: 0,
            saving_name: Some(String::new()),
        });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub fn begin_save_layout_inline(&mut self, cx: &mut Context<Self>) {
        if let Some(OverlayMode::Layouts { saving_name, .. }) = self.overlay.as_mut() {
            *saving_name = Some(String::new());
            cx.notify();
        }
    }

    fn snapshot_node_for_layout(node: &PaneNode, cx: &gpui::App) -> LayoutPaneNode {
        match node {
            PaneNode::Leaf(view) => LayoutPaneNode::Leaf {
                cwd: view.read(cx).terminal.read(cx).cwd.clone(),
                command: None,
            },
            PaneNode::Split {
                axis,
                ratio,
                first,
                second,
            } => LayoutPaneNode::Split {
                vertical: *axis == SplitAxis::Vertical,
                ratio: *ratio,
                first: Box::new(Self::snapshot_node_for_layout(first, cx)),
                second: Box::new(Self::snapshot_node_for_layout(second, cx)),
            },
        }
    }

    pub fn confirm_save_layout(&mut self, cx: &mut Context<Self>) {
        let name = match self.overlay.as_mut() {
            Some(OverlayMode::Layouts { saving_name, .. }) => {
                saving_name.take().unwrap_or_default().trim().to_string()
            }
            _ => return,
        };
        if name.is_empty() {
            self.show_toast("Enter a name to save this layout".to_string(), cx);
            return;
        }
        let tabs: Vec<LayoutTab> = self
            .tabs
            .iter()
            .map(|t| LayoutTab {
                title: t.custom_title.clone(),
                root: Self::snapshot_node_for_layout(&t.root, cx),
            })
            .collect();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut layouts = load_layouts();
        layouts.retain(|l| !l.name.eq_ignore_ascii_case(&name));
        layouts.insert(
            0,
            SavedLayout {
                id: uuid::Uuid::new_v4().to_string(),
                name: name.clone(),
                description: String::new(),
                tabs,
                created_at_unix: now,
            },
        );
        if let Err(e) = save_layouts(&layouts) {
            self.show_toast(format!("Failed to save layout: {e}"), cx);
            return;
        }
        if let Some(OverlayMode::Layouts {
            layouts: list,
            selected,
            ..
        }) = self.overlay.as_mut()
        {
            *list = layouts;
            *selected = 0;
        }
        self.show_toast(format!("Saved workspace layout '{name}'"), cx);
        cx.notify();
    }

    pub fn delete_saved_layout(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut layouts = load_layouts();
        layouts.retain(|l| l.id != id);
        let _ = save_layouts(&layouts);
        if let Some(OverlayMode::Layouts {
            layouts: list,
            selected,
            ..
        }) = self.overlay.as_mut()
        {
            *list = layouts;
            *selected = 0;
        }
        self.show_toast("Deleted saved layout".to_string(), cx);
        cx.notify();
    }

    fn materialize_layout_node(
        &mut self,
        node: &LayoutPaneNode,
        cx: &mut Context<Self>,
    ) -> (PaneNode, Entity<TerminalView>) {
        match node {
            LayoutPaneNode::Leaf { cwd, command } => {
                let view = self.spawn_pane(cwd.as_deref().map(PathBuf::from), None, cx);
                if let Some(cmd) = command.as_deref() {
                    self.schedule_startup_script(&view, Some(cmd), cx);
                }
                (PaneNode::Leaf(view.clone()), view)
            }
            LayoutPaneNode::Split {
                vertical,
                ratio,
                first,
                second,
            } => {
                let (first_node, first_leaf) = self.materialize_layout_node(first, cx);
                let (second_node, _) = self.materialize_layout_node(second, cx);
                (
                    PaneNode::Split {
                        axis: if *vertical {
                            SplitAxis::Vertical
                        } else {
                            SplitAxis::Horizontal
                        },
                        ratio: ratio.clamp(0.15, 0.85),
                        first: Box::new(first_node),
                        second: Box::new(second_node),
                    },
                    first_leaf,
                )
            }
        }
    }

    pub fn launch_saved_layout(
        &mut self,
        layout: &SavedLayout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlay = None;
        let mut first_new_idx = None;
        for lt in &layout.tabs {
            let (root, active_pane) = self.materialize_layout_node(&lt.root, cx);
            let idx = self.tabs.len();
            if first_new_idx.is_none() {
                first_new_idx = Some(idx);
            }
            self.tabs.push(Tab {
                id: uuid::Uuid::new_v4().to_string(),
                custom_title: lt.title.clone(),
                root,
                active_pane,
                zoomed: false,
            });
        }
        if let Some(idx) = first_new_idx {
            self.active_tab = idx;
            self.focus_active_pane(window, cx);
        }
        self.show_toast(format!("Launched layout '{}'", layout.name), cx);
        cx.notify();
    }
}
