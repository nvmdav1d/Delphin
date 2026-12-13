//! Main Delphin workspace window: tabs, splits, tear-off windows, agent sidebar, overlays, config hot reload.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use delphin_agents::{
    AgentSession, AgentState, AgyQuotaSnapshot, format_tokens, is_agent_installed,
};
use delphin_config::{
    AppearanceMode, BadgeMode, BarPosition, Config, ConfigWatcher, CursorStyle, HooksConsent,
    KeybindConfig, OptionAsMetaConfig, SidebarPosition, TabBarStyle, TabCloseMode, Theme,
    WidgetConfig, WidgetDisplayMode, WidgetKind, WidgetLocation, create_starter_custom_theme,
    default_config_dir, default_config_path, load_config, load_theme, remove_config_key,
    save_keybinds_to_config, save_widgets_to_config, update_config_file,
};
use delphin_ipc::AgentKind;
use delphin_macos::{
    is_app_active, is_dark_mode, rebind_global_hotkey, send_notification, set_dock_badge,
};
use delphin_term::{
    CursorStyleConfig, OptionAsMeta, SearchMatch, SpawnOptions, Terminal, TerminalNotification,
    TerminalPalette, TerminalStyle, TerminalView, compute_frame_schedule, frame_index_at,
    load_image_from_path, next_frame_wait_at, parse_hex_color,
};
use gpui::{
    Animation, AnimationExt, AnyElement, AnyWindowHandle, Bounds, ContentMask, Context, Corners,
    Element, ElementId, Entity, FocusHandle, FocusOutEvent, Focusable, GlobalElementId, Hsla,
    InspectorElementId, KeyDownEvent, LayoutId, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels,
    Point, Render, RenderImage, Style, Window, WindowBackgroundAppearance, div, ease_out_quint,
    fill, point, prelude::*, px, size,
};

use crate::actions::*;
use crate::app_state::{
    AppState, find_tab_drop_target, focus_pane_across_windows, merge_all_windows_into,
    notify_agent_alert, notify_all_workspaces, open_workspace_window, prune_windows,
    refresh_agy_quota_async, send_to_pane_across_windows, set_tab_drop_highlight,
};
use crate::palette::{
    AGENT_ITEMS, CloseTarget, LaunchTarget, OverlayMode, PaletteCommand, SettingsTab, StartupDraft,
    WidgetDraft, WidgetDraftField, filter_commands,
};
use crate::pane_tree::{
    FocusDir, PaneChrome, PaneNode, SplitAxis, Tab, cached_home, format_cwd_label,
    is_login_shell_name,
};
use crate::settings_ui::{SettingsColors, SettingsPanelState, render_settings_panel};
use crate::widgets::{WidgetManager, run_widget_command_once};

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedWindowBounds {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedSession {
    active_tab: usize,
    tabs: Vec<SavedTab>,
    #[serde(default)]
    window_bounds: Option<SavedWindowBounds>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SavedTab {
    custom_title: Option<String>,
    root: SavedPaneNode,
}

#[derive(serde::Serialize, serde::Deserialize)]
enum SavedPaneNode {
    Leaf {
        cwd: Option<String>,
    },
    Split {
        vertical: bool,
        ratio: f32,
        first: Box<SavedPaneNode>,
        second: Box<SavedPaneNode>,
    },
}

fn snapshot_pane_node(node: &PaneNode, cx: &gpui::App) -> SavedPaneNode {
    match node {
        PaneNode::Leaf(view) => SavedPaneNode::Leaf {
            cwd: view.read(cx).terminal.read(cx).cwd.clone(),
        },
        PaneNode::Split {
            axis,
            ratio,
            first,
            second,
        } => SavedPaneNode::Split {
            vertical: *axis == SplitAxis::Vertical,
            ratio: *ratio,
            first: Box::new(snapshot_pane_node(first, cx)),
            second: Box::new(snapshot_pane_node(second, cx)),
        },
    }
}

pub fn load_saved_window_bounds() -> Option<Bounds<Pixels>> {
    let raw = std::fs::read_to_string(Workspace::session_file_path()).ok()?;
    let saved = serde_json::from_str::<SavedSession>(&raw).ok()?;
    let wb = saved.window_bounds?;
    if wb.width >= 520.0 && wb.height >= 320.0 {
        Some(Bounds::new(
            point(px(wb.x), px(wb.y)),
            size(px(wb.width), px(wb.height)),
        ))
    } else {
        None
    }
}

fn contains_token(haystack: &str, pat: &str) -> bool {
    if pat.contains('@') || pat.contains('/') || pat.contains('-') || pat.contains('.') {
        return haystack.contains(pat);
    }
    haystack
        .split(|c: char| !c.is_alphanumeric())
        .any(|tok| tok == pat)
}

fn tab_is_dangerous(
    tab: &Tab,
    pane_processes: &HashMap<String, String>,
    patterns: &[String],
    cx: &gpui::App,
) -> bool {
    if patterns.is_empty() {
        return false;
    }
    let term = tab.active_pane.read(cx).terminal.read(cx);
    let title = tab.title(pane_processes, None, cx).to_ascii_lowercase();
    let cwd = term.cwd.as_deref().unwrap_or("").to_ascii_lowercase();
    let proc_name = pane_processes
        .get(&term.pane_id)
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    patterns.iter().any(|p| {
        let pat = p.trim().to_ascii_lowercase();
        !pat.is_empty()
            && (contains_token(&title, &pat)
                || contains_token(&cwd, &pat)
                || contains_token(&proc_name, &pat))
    })
}

const SPINNER_FRAMES: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

struct SplitDrag {
    path: Vec<bool>,
    axis: SplitAxis,
    last_pos: Point<Pixels>,
}

struct TabDrag {
    tab_index: usize,
    title: String,
    start_pos: Point<Pixels>,
    current_pos: Point<Pixels>,
    active: bool,
    detached_preview: bool,
    drop_target_window: Option<gpui::WindowId>,
}

struct SearchState {
    query: String,
    matches: Vec<SearchMatch>,
    current: usize,
}

struct BackgroundImageState {
    path: String,
    render_image: Arc<RenderImage>,
    frame_delays_ms: Vec<u64>,
    total_duration_ms: u64,
    started_at: Instant,
}

struct BackgroundImageElement {
    render_image: Arc<RenderImage>,
    frame_index: usize,
    opacity: f32,
    bg_tint: Hsla,
}

impl Element for BackgroundImageElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = gpui::relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut gpui::App,
    ) {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut gpui::App,
    ) {
        let sz = self.render_image.size(self.frame_index);
        let iw = (sz.width.0.max(1)) as f32;
        let ih = (sz.height.0.max(1)) as f32;
        let bw = f32::from(bounds.size.width).max(1.0);
        let bh = f32::from(bounds.size.height).max(1.0);
        let scale = (bw / iw).max(bh / ih);
        let dw = px(iw * scale);
        let dh = px(ih * scale);
        let img_bounds = Bounds::new(
            point(
                bounds.origin.x + (bounds.size.width - dw) / 2.0,
                bounds.origin.y + (bounds.size.height - dh) / 2.0,
            ),
            size(dw, dh),
        );
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            let _ = window.paint_image(
                bounds,
                img_bounds,
                Corners::default(),
                self.render_image.clone(),
                self.frame_index,
                false,
            );
            let overlay_alpha = (1.0 - self.opacity).clamp(0.0, 0.98);
            window.paint_quad(fill(bounds, self.bg_tint.opacity(overlay_alpha)));
        });
    }
}

pub struct Workspace {
    pub(crate) config: Config,
    config_error: Option<String>,
    toast: Option<String>,
    toast_gen: u64,
    dark_mode: bool,
    theme: Theme,
    cached_palette: delphin_term::TerminalPalette,
    cached_accent: Hsla,
    sock_path: String,
    pub tabs: Vec<Tab>,
    pub(crate) active_tab: usize,
    pub(crate) sidebar_open: bool,
    sidebar_anim_gen: u64,
    sidebar_added_width: f32,
    sidebar_expected_width: Option<f32>,
    focused_widget: Option<String>,
    sidebar_agent_tab: Option<AgentKind>,
    pub overlay: Option<OverlayMode>,
    last_overlay_open: bool,
    recording_keybind: Option<String>,
    widget_draft: Option<WidgetDraft>,
    pub(crate) startup_draft: Option<StartupDraft>,
    pub(crate) zen_saved_window: Option<(bool, bool, bool, bool)>,
    pane_processes: HashMap<String, String>,
    subscribed_panes: HashSet<String>,
    window_handle: AnyWindowHandle,
    closed_tabs: Vec<(Option<PathBuf>, Option<String>)>,
    paste_history: Vec<String>,
    search: Option<SearchState>,
    font_zoom_delta: f32,
    broadcast_input: bool,
    widgets: WidgetManager,
    split_drag: Option<SplitDrag>,
    tab_drag: Option<TabDrag>,
    pub(crate) window_bounds: Bounds<Pixels>,
    pub(crate) tab_drop_highlight: bool,
    last_viewport_size: Option<(f32, f32)>,
    resize_hud: Option<String>,
    resize_hud_gen: u64,
    bg_image: Option<BackgroundImageState>,
    retired_bg_images: Vec<Arc<RenderImage>>,
    bg_anim_active: bool,
    last_bg_appearance: Option<WindowBackgroundAppearance>,
    pub(crate) focus_handle: FocusHandle,
    _watcher: Option<ConfigWatcher>,
}

impl Focusable for Workspace {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

pub struct WorkspaceLaunchOpts {
    pub sock_path: String,
    pub initial_tab: Option<Tab>,
    pub initial_cwd: Option<PathBuf>,
    pub is_first_window: bool,
    pub allow_restore: bool,
    pub force_onboarding: bool,
}

impl Workspace {
    pub fn new_with(
        opts: WorkspaceLaunchOpts,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let WorkspaceLaunchOpts {
            sock_path,
            initial_tab,
            initial_cwd,
            is_first_window,
            allow_restore,
            force_onboarding,
        } = opts;
        let cfg_path = default_config_path();
        let (config, config_error) = load_config(&cfg_path);
        let dark_mode = is_dark_mode();
        let theme = resolve_theme(&config, dark_mode);
        let cached_palette = theme_to_palette(&theme);
        let cached_accent = config
            .window
            .accent_color
            .as_deref()
            .and_then(parse_hex_color)
            .unwrap_or(cached_palette.ansi[4]);
        let watcher = ConfigWatcher::watch(default_config_dir()).ok();

        if let Some(ref w) = watcher {
            let rx = w.rx.clone();
            cx.spawn(async move |this, cx| {
                while rx.recv().await.is_ok() {
                    let _ = this.update(cx, |ws, cx| ws.reload_config(cx));
                }
            })
            .detach();
        }

        // Window bounds observer: shows crisp `cols × rows` resize HUD during live window resize.
        cx.observe_window_bounds(window, |ws, window, cx| {
            let sz = window.viewport_size();
            let (w, h) = (f32::from(sz.width), f32::from(sz.height));
            if let Some((pw, ph)) = ws.last_viewport_size
                && ((w - pw).abs() >= 4.0 || (h - ph).abs() >= 4.0)
                && let Some(tab) = ws.tabs.get(ws.active_tab)
            {
                let term = tab.active_pane.read(cx).terminal.read(cx);
                ws.resize_hud = Some(format!("{} × {}", term.cols, term.rows));
                ws.resize_hud_gen = ws.resize_hud_gen.wrapping_add(1);
                let hud_gen = ws.resize_hud_gen;
                cx.spawn(async move |this, cx| {
                    smol::Timer::after(Duration::from_millis(900)).await;
                    let _ = this.update(cx, |ws, cx| {
                        if ws.resize_hud_gen == hud_gen {
                            ws.resize_hud = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
                cx.notify();
            }
            ws.last_viewport_size = Some((w, h));
        })
        .detach();

        let focus_handle = cx.focus_handle();

        // Cancel keybind recording if focus leaves the workspace.
        cx.on_focus_out(&focus_handle, window, |ws, _: FocusOutEvent, _, cx| {
            if ws.recording_keybind.is_some() {
                ws.recording_keybind = None;
                cx.notify();
            }
        })
        .detach();

        // Check first-launch Initial Setup Wizard (or forced via `--first-start` / `DELPHIN_FIRST_START=1`).
        let initial_overlay = if force_onboarding
            || (allow_restore
                && !config.setup_completed
                && config.agents.hooks_consent == HooksConsent::Ask)
        {
            Some(OverlayMode::Onboarding(
                crate::onboarding::build_initial_onboarding_state(),
            ))
        } else {
            None
        };

        let widgets = WidgetManager::new();
        let custom_widget_rx = widgets.custom_rx.clone();
        cx.spawn(async move |this, cx| {
            while let Ok((id, val)) = custom_widget_rx.recv().await {
                let _ = this.update(cx, |ws, cx| {
                    ws.widgets.apply_custom_result(id, val);
                    cx.notify();
                });
            }
        })
        .detach();

        let mut ws = Self {
            config,
            config_error,
            toast: None,
            toast_gen: 0,
            dark_mode,
            theme,
            cached_palette,
            cached_accent,
            sock_path,
            tabs: Vec::new(),
            active_tab: 0,
            sidebar_open: false,
            sidebar_anim_gen: 0,
            sidebar_added_width: 0.0,
            sidebar_expected_width: None,
            focused_widget: None,
            sidebar_agent_tab: None,
            overlay: initial_overlay,
            last_overlay_open: false,
            recording_keybind: None,
            widget_draft: None,
            startup_draft: None,
            zen_saved_window: None,
            pane_processes: HashMap::new(),
            subscribed_panes: HashSet::new(),
            window_handle: window.window_handle(),
            closed_tabs: Vec::new(),
            paste_history: Vec::new(),
            search: None,
            font_zoom_delta: 0.0,
            broadcast_input: false,
            widgets,
            split_drag: None,
            tab_drag: None,
            window_bounds: window.bounds(),
            tab_drop_highlight: false,
            last_viewport_size: None,
            resize_hud: None,
            resize_hud_gen: 0,
            bg_image: None,
            retired_bg_images: Vec::new(),
            bg_anim_active: false,
            last_bg_appearance: None,
            focus_handle,
            _watcher: watcher,
        };

        ws.sync_background_image(cx);

        if let Some(tab) = initial_tab {
            for leaf in tab.root.leaves() {
                ws.ensure_pane_subscribed(&leaf, cx);
            }
            let focus = tab.active_pane.read(cx).focus_handle(cx);
            ws.tabs.push(tab);
            ws.active_tab = 0;
            ws.apply_style_to_all_panes(cx);
            window.focus(&focus, cx);
        } else {
            let restored = allow_restore
                && ws.config.window.restore_session
                && ws.restore_session_from_disk(window, cx);
            if restored {
                // A requested folder opens alongside the restored session.
                if let Some(dir) = initial_cwd {
                    ws.open_tab_in_and_focus(Some(dir), None, window, cx);
                }
            } else {
                let first_view = ws.spawn_pane(initial_cwd, None, cx);
                let startup_cmd = if is_first_window {
                    ws.config
                        .startup
                        .on_app_open
                        .clone()
                        .or_else(|| ws.config.startup.on_new_window.clone())
                        .or_else(|| ws.config.startup.on_new_tab.clone())
                } else {
                    ws.config
                        .startup
                        .on_new_window
                        .clone()
                        .or_else(|| ws.config.startup.on_new_tab.clone())
                };
                ws.schedule_startup_script(&first_view, startup_cmd.as_deref(), cx);
                let focus = first_view.read(cx).focus_handle(cx);
                ws.tabs.push(Tab {
                    id: uuid::Uuid::new_v4().to_string(),
                    custom_title: None,
                    root: PaneNode::Leaf(first_view.clone()),
                    active_pane: first_view,
                    zoomed: false,
                });
                window.focus(&focus, cx);
            }
        }
        ws
    }

    pub fn terminal_style_from_config(
        cfg: &Config,
        system_dark: bool,
        font_zoom_delta: f32,
    ) -> TerminalStyle {
        let theme = resolve_theme(cfg, system_dark);
        let palette = theme_to_palette(&theme);
        let cursor_style = match cfg.cursor.style {
            CursorStyle::Block => CursorStyleConfig::Block,
            CursorStyle::Beam => CursorStyleConfig::Beam,
            CursorStyle::Underline => CursorStyleConfig::Underline,
        };
        let has_bg_img = cfg
            .window
            .background_image
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let opacity = if has_bg_img {
            cfg.window.opacity.min(0.86)
        } else {
            cfg.window.opacity
        };
        TerminalStyle {
            font_family: cfg.font.family.clone().into(),
            font_size: (cfg.font.size + font_zoom_delta).clamp(9.0, 40.0),
            line_height: cfg.font.line_height,
            ligatures: cfg.font.ligatures,
            cursor_style,
            cursor_blink: cfg.cursor.blink,
            padding: cfg.window.padding,
            opacity,
            palette,
        }
    }

    pub fn spawn_options_from_config(
        cfg: &Config,
        sock_path: &str,
        cwd: Option<PathBuf>,
        command: Option<String>,
    ) -> SpawnOptions {
        let cwd = cwd
            .filter(|p| p.as_os_str() != "/" && p.exists())
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .filter(|p| p.exists())
            });
        let shell_args = match command {
            Some(cmd) => vec!["-l".to_string(), "-c".to_string(), cmd],
            None => vec!["-l".to_string()],
        };
        SpawnOptions {
            shell: cfg.shell.clone(),
            shell_args,
            working_directory: cwd,
            pane_id: uuid::Uuid::new_v4().to_string(),
            sock_path: Some(sock_path.to_string()),
            scrollback: cfg.scrollback,
            ..SpawnOptions::default()
        }
    }

    fn build_terminal_style(&self) -> TerminalStyle {
        Self::terminal_style_from_config(&self.config, self.dark_mode, self.font_zoom_delta)
    }

    fn option_as_meta(&self) -> OptionAsMeta {
        match self.config.option_as_meta {
            OptionAsMetaConfig::Left => OptionAsMeta::Left,
            OptionAsMetaConfig::Both => OptionAsMeta::Both,
            OptionAsMetaConfig::None => OptionAsMeta::None,
        }
    }

    fn spawn_options(&self, cwd: Option<PathBuf>, command: Option<String>) -> SpawnOptions {
        Self::spawn_options_from_config(&self.config, &self.sock_path, cwd, command)
    }

    fn ensure_pane_subscribed(&mut self, view: &Entity<TerminalView>, cx: &mut Context<Self>) {
        let term = view.read(cx).terminal.clone();
        let pane_id = term.read(cx).pane_id.clone();
        if self.subscribed_panes.insert(pane_id.clone()) {
            cx.subscribe(&term, move |ws, term, event: &TerminalNotification, cx| {
                ws.handle_terminal_event(&pane_id, event, cx);
                ws.close_pane_on_exit(&pane_id, &term, event, cx);
            })
            .detach();
        }
    }

    pub(crate) fn spawn_pane(
        &mut self,
        cwd: Option<PathBuf>,
        command: Option<String>,
        cx: &mut Context<Self>,
    ) -> Entity<TerminalView> {
        let opts = self.spawn_options(cwd, command);
        let pane_id = opts.pane_id.clone();
        let meta = self.option_as_meta();
        let inline_enabled = self.config.window.inline_images;
        let runs_command = opts.shell_args.iter().any(|a| a == "-c");
        let terminal = cx.new(|cx| {
            let mut t = Terminal::spawn(opts, cx).expect("failed to spawn PTY");
            t.option_as_meta = meta;
            t.inline_images_enabled = inline_enabled;
            t.runs_command = runs_command;
            t
        });

        self.subscribed_panes.insert(pane_id.clone());
        cx.subscribe(
            &terminal,
            move |ws, term, event: &TerminalNotification, cx| {
                ws.handle_terminal_event(&pane_id, event, cx);
                ws.close_pane_on_exit(&pane_id, &term, event, cx);
            },
        )
        .detach();

        let style = self.build_terminal_style();
        cx.new(|cx| TerminalView::new(terminal, style, cx))
    }

    fn sync_background_image(&mut self, cx: &mut Context<Self>) {
        let desired = self
            .config
            .window
            .background_image
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(expand_tilde);

        if desired.as_deref() == self.bg_image.as_ref().map(|b| b.path.as_str()) {
            return;
        }
        if let Some(old) = self.bg_image.take() {
            self.retired_bg_images.push(old.render_image);
        }
        let Some(path_str) = desired else {
            return;
        };
        match load_image_from_path(std::path::Path::new(&path_str), Some(cx.svg_renderer())) {
            Ok(render_image) => {
                let (frame_delays_ms, total_duration_ms) = compute_frame_schedule(&render_image);
                let is_animated = frame_delays_ms.len() > 1;
                self.bg_image = Some(BackgroundImageState {
                    path: path_str,
                    render_image,
                    frame_delays_ms,
                    total_duration_ms,
                    started_at: Instant::now(),
                });
                if is_animated && !self.bg_anim_active {
                    self.start_bg_gif_ticker(cx);
                }
            }
            Err(e) => {
                self.show_toast(format!("Failed to load background image: {e}"), cx);
            }
        }
    }

    fn start_bg_gif_ticker(&mut self, cx: &mut Context<Self>) {
        self.bg_anim_active = true;
        cx.spawn(async move |this, cx| {
            loop {
                let wait_opt = this
                    .update(cx, |ws, _| {
                        let now = Instant::now();
                        ws.bg_image.as_ref().and_then(|b| {
                            next_frame_wait_at(
                                &b.frame_delays_ms,
                                b.total_duration_ms,
                                b.started_at,
                                now,
                            )
                        })
                    })
                    .ok()
                    .flatten();
                let Some(wait) = wait_opt else {
                    let _ = this.update(cx, |ws, _| {
                        ws.bg_anim_active = false;
                    });
                    break;
                };
                smol::Timer::after(wait).await;
                let Ok(()) = this.update(cx, |_, cx| cx.notify()) else {
                    break;
                };
            }
        })
        .detach();
    }

    pub fn clear_background_image(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = remove_config_key(&default_config_path(), &["window", "background_image"]) {
            self.show_toast(format!("Failed to clear background image: {e}"), cx);
        } else {
            self.reload_config(cx);
        }
    }

    pub fn set_background_image_from_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            self.show_toast(
                "Clipboard is empty — copy an image/GIF file path first".into(),
                cx,
            );
            return;
        };
        let Some(text) = item.text() else {
            self.show_toast("Clipboard does not contain a text file path".into(), cx);
            return;
        };
        let cleaned = text
            .trim()
            .trim_matches(|c| c == '"' || c == '\'')
            .to_string();
        let expanded = expand_tilde(&cleaned);
        if !std::path::Path::new(&expanded).is_file() {
            self.show_toast(format!("File not found: {cleaned}"), cx);
            return;
        }
        self.update_config_setting(&["window", "background_image"], cleaned.into(), cx);
    }

    fn handle_terminal_event(
        &mut self,
        pane_id: &str,
        event: &TerminalNotification,
        cx: &mut Context<Self>,
    ) {
        let mut should_notify = false;
        match event {
            TerminalNotification::OutputActivity => {
                let prev_state = cx.global::<AppState>().agents.get(pane_id).map(|s| s.state);
                cx.global_mut::<AppState>().agents.on_output(pane_id);
                let next_state = cx.global::<AppState>().agents.get(pane_id).map(|s| s.state);
                if next_state != prev_state {
                    should_notify = true;
                }
                self.check_output_triggers(pane_id, cx);
            }
            TerminalNotification::ClipboardUsed(text) => {
                self.record_paste_history(text);
            }
            TerminalNotification::MarkAdded => {
                self.show_toast("Dropped scrollback mark (⌘⇧↑ / ⌘⇧↓ to jump)".into(), cx);
            }
            TerminalNotification::Bell => {
                let alert = cx
                    .global_mut::<AppState>()
                    .agents
                    .on_attention(pane_id, None);
                if let Some(alert) = alert {
                    notify_agent_alert(&alert, cx);
                    should_notify = true;
                }
            }
            TerminalNotification::OscNotification { title, body } => {
                let alert = cx
                    .global_mut::<AppState>()
                    .agents
                    .on_attention(pane_id, Some(body.clone()));
                if let Some(alert) = alert {
                    notify_agent_alert(&alert, cx);
                    should_notify = true;
                } else {
                    send_notification(pane_id, title.as_deref().unwrap_or("Delphin"), body);
                }
            }
            TerminalNotification::CommandFinished {
                duration_secs,
                exit_code,
            } => {
                if *duration_secs >= self.config.agents.long_command_seconds {
                    let status = match exit_code {
                        Some(0) | None => "finished",
                        Some(c) => {
                            send_notification(
                                pane_id,
                                "Command failed",
                                &format!("Exited with code {c} after {duration_secs}s"),
                            );
                            return;
                        }
                    };
                    send_notification(
                        pane_id,
                        "Command completed",
                        &format!("Command {status} after {duration_secs}s"),
                    );
                }
            }
            TerminalNotification::Exited(_) => {
                let app = cx.global_mut::<AppState>();
                app.agents.remove_pane(pane_id);
                set_dock_badge(app.agents.waiting_count());
                should_notify = true;
            }
            TerminalNotification::UserInput(bytes) => {
                let prev_state = cx.global::<AppState>().agents.get(pane_id).map(|s| s.state);
                cx.global_mut::<AppState>().agents.on_user_input(pane_id);
                let next_state = cx.global::<AppState>().agents.get(pane_id).map(|s| s.state);
                if next_state != prev_state {
                    should_notify = true;
                }
                if self.broadcast_input
                    && let Some(tab) = self.tabs.get(self.active_tab)
                {
                    for leaf in tab.root.leaves() {
                        let term = leaf.read(cx).terminal.read(cx);
                        if term.pane_id != pane_id {
                            term.write_bytes(bytes.clone());
                        }
                    }
                }
            }
            TerminalNotification::TitleChanged(_) => {
                should_notify = true;
            }
            TerminalNotification::CwdChanged(cwd) => {
                self.widgets
                    .tick_now(&self.config.widget, Some(cwd.as_str()), false);
                should_notify = true;
            }
        }
        if should_notify {
            cx.notify();
        }
    }

    pub fn sync_dark_mode(&mut self, now_dark: bool, cx: &mut Context<Self>) {
        if now_dark != self.dark_mode {
            self.dark_mode = now_dark;
            self.theme = resolve_theme(&self.config, self.dark_mode);
            self.cached_palette = theme_to_palette(&self.theme);
            self.apply_style_to_all_panes(cx);
        }
    }

    pub fn refresh_pane_cwds(&self, cx: &mut gpui::App) {
        for tab in &self.tabs {
            for leaf in tab.root.leaves() {
                let terminal = leaf.read(cx).terminal.clone();
                terminal.update(cx, |term, cx| term.refresh_cwd(cx));
            }
        }
    }

    pub fn pane_poll_infos(&self, cx: &gpui::App) -> Vec<(String, i32, Option<String>)> {
        self.tabs
            .iter()
            .flat_map(|t| t.root.leaves())
            .map(|leaf| {
                let term = leaf.read(cx).terminal.read(cx);
                (term.pane_id.clone(), term.raw_fd, term.cwd.clone())
            })
            .collect()
    }

    pub fn active_pane_id(&self, cx: &gpui::App) -> Option<String> {
        self.tabs
            .get(self.active_tab)
            .map(|t| t.active_pane.read(cx).terminal.read(cx).pane_id.clone())
    }

    pub fn active_agy_session_id(&self, cx: &gpui::App) -> Option<String> {
        let pane_id = self.active_pane_id(cx)?;
        cx.global::<AppState>()
            .agents
            .get(&pane_id)
            .and_then(|s| s.session_id.clone())
    }

    pub fn active_pane_agent_kind(&self, cx: &gpui::App) -> Option<AgentKind> {
        let pane_id = self.active_pane_id(cx)?;
        cx.global::<AppState>()
            .agents
            .get(&pane_id)
            .map(|s| s.agent)
    }

    pub fn write_bytes_to_pane(&self, pane_id: &str, bytes: &[u8], cx: &gpui::App) -> bool {
        for tab in &self.tabs {
            for leaf in tab.root.leaves() {
                let term = leaf.read(cx).terminal.read(cx);
                if term.pane_id == pane_id {
                    term.write_bytes(bytes.to_vec());
                    return true;
                }
            }
        }
        false
    }

    pub fn poll_window_background(&mut self, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        let pane_ids: Vec<(String, i32)> = self
            .tabs
            .iter()
            .flat_map(|t| t.root.leaves())
            .map(|leaf| {
                let term = leaf.read(cx).terminal.read(cx);
                (term.pane_id.clone(), term.raw_fd)
            })
            .collect();

        for (pane_id, raw_fd) in pane_ids {
            let next_proc = delphin_agents::foreground_process_name(raw_fd);
            let prev_proc = self.pane_processes.get(&pane_id).cloned();
            if next_proc != prev_proc {
                match next_proc {
                    Some(p) => {
                        self.pane_processes.insert(pane_id, p);
                    }
                    None => {
                        self.pane_processes.remove(&pane_id);
                    }
                }
                changed = true;
            }
        }

        let active_cwd = self
            .tabs
            .get(self.active_tab)
            .and_then(|t| t.active_pane.read(cx).terminal.read(cx).cwd.clone());
        let detailed_mem = self.sidebar_open && self.focused_widget.as_deref() == Some("memory");
        if self
            .widgets
            .tick(&self.config.widget, active_cwd.as_deref(), detailed_mem)
        {
            changed = true;
        }
        if changed {
            self.update_pane_badges(cx);
        }
        changed
    }

    fn update_pane_badges(&self, cx: &mut Context<Self>) {
        let mode = self.config.window.badge;
        let custom = self.config.window.badge_text.clone();
        for tab in &self.tabs {
            for leaf in tab.root.leaves() {
                let term = leaf.read(cx).terminal.read(cx);
                let badge = match mode {
                    BadgeMode::Off => None,
                    BadgeMode::Folder => term
                        .cwd
                        .as_deref()
                        .map(|p| format_cwd_label(p, cached_home())),
                    BadgeMode::App => self
                        .pane_processes
                        .get(&term.pane_id)
                        .filter(|p| !is_login_shell_name(p))
                        .cloned(),
                    BadgeMode::Custom => (!custom.is_empty()).then(|| custom.clone()),
                };
                if leaf.read(cx).badge != badge {
                    leaf.update(cx, |v, cx| {
                        v.badge = badge;
                        cx.notify();
                    });
                }
            }
        }
    }

    fn check_output_triggers(&self, pane_id: &str, cx: &gpui::App) {
        if self.config.trigger.is_empty() || is_app_active() {
            return;
        }
        let active_triggers: Vec<_> = self
            .config
            .trigger
            .iter()
            .filter(|t| t.enabled && !t.pattern.is_empty())
            .collect();
        if active_triggers.is_empty() {
            return;
        }
        for tab in &self.tabs {
            for leaf in tab.root.leaves() {
                let term = leaf.read(cx).terminal.read(cx);
                if term.pane_id == pane_id {
                    let line_text = term.current_line_text();
                    for trig in active_triggers {
                        if line_text.contains(&trig.pattern) {
                            send_notification(pane_id, &trig.title, &line_text);
                            break;
                        }
                    }
                    return;
                }
            }
        }
    }

    fn record_paste_history(&mut self, text: &str) {
        if text.trim().is_empty() {
            return;
        }
        self.paste_history.retain(|x| x != text);
        self.paste_history.insert(0, text.to_string());
        self.paste_history.truncate(50);
    }

    pub(crate) fn reload_config(&mut self, cx: &mut Context<Self>) {
        let prev_hotkey = self.config.quick_terminal.hotkey.clone();
        let (cfg, err) = load_config(&default_config_path());
        if cfg.quick_terminal.hotkey != prev_hotkey {
            let _ = rebind_global_hotkey(&cfg.quick_terminal.hotkey);
        }
        register_keybindings(&cfg.keybind, cx);
        if cx.has_global::<AppState>() {
            cx.global_mut::<AppState>().config = cfg.clone();
        }
        self.config = cfg;
        self.config_error = err;
        self.theme = resolve_theme(&self.config, self.dark_mode);
        self.cached_palette = theme_to_palette(&self.theme);
        self.cached_accent = self
            .config
            .window
            .accent_color
            .as_deref()
            .and_then(parse_hex_color)
            .unwrap_or(self.cached_palette.ansi[4]);
        self.sync_background_image(cx);
        self.apply_style_to_all_panes(cx);
        self.update_pane_badges(cx);

        let qt_style = self.build_terminal_style();
        cx.defer(move |cx| {
            let qt = cx.global::<AppState>().quick_terminal.clone();
            qt.apply_style(qt_style, cx);
            notify_all_workspaces(cx);
        });
        cx.notify();
    }

    fn apply_style_to_all_panes(&self, cx: &mut Context<Self>) {
        let style = self.build_terminal_style();
        let meta = self.option_as_meta();
        let inline_enabled = self.config.window.inline_images;
        for tab in &self.tabs {
            for leaf in tab.root.leaves() {
                let s = style.clone();
                leaf.update(cx, |view, cx| {
                    view.terminal.update(cx, |t, _| {
                        t.option_as_meta = meta;
                        t.inline_images_enabled = inline_enabled;
                    });
                    view.set_style(s, cx);
                });
            }
        }
    }

    pub fn effective_dark_mode(&self) -> bool {
        match self.config.window.appearance {
            AppearanceMode::Auto => self.dark_mode,
            AppearanceMode::Dark => true,
            AppearanceMode::Light => false,
        }
    }

    pub fn set_theme_family(&mut self, dark_id: &str, light_id: &str, cx: &mut Context<Self>) {
        let path = default_config_path();
        if let Err(e) = update_config_file(&path, &["theme"], dark_id.into())
            .and_then(|_| update_config_file(&path, &["theme_light"], light_id.into()))
        {
            self.toast = Some(format!("Failed to save theme: {e}"));
        } else {
            self.reload_config(cx);
        }
        cx.notify();
    }

    pub fn create_and_open_custom_theme(&mut self, cx: &mut Context<Self>) {
        let dir = default_config_dir();
        match create_starter_custom_theme(&dir, "custom") {
            Ok(path) => {
                self.set_theme_family("custom", "custom", cx);
                let _ = std::process::Command::new("open").arg(&path).spawn();
                self.show_toast(
                    "Opened ~/.config/delphin/themes/custom.toml (edits hot-reload)".into(),
                    cx,
                );
            }
            Err(e) => self.show_toast(format!("Failed to create custom theme: {e}"), cx),
        }
    }

    pub fn toggle_widget(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut list = self.config.widget.clone();
        if let Some(w) = list.iter_mut().find(|w| w.id == id) {
            w.enabled = !w.enabled;
            self.persist_widgets(list, cx);
        }
    }

    pub fn set_widget_location(&mut self, id: &str, loc: WidgetLocation, cx: &mut Context<Self>) {
        let mut list = self.config.widget.clone();
        if let Some(w) = list.iter_mut().find(|w| w.id == id) {
            w.location = loc;
            self.persist_widgets(list, cx);
        }
    }

    pub fn remove_widget(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut list = self.config.widget.clone();
        list.retain(|w| w.id != id);
        self.persist_widgets(list, cx);
    }

    fn set_sidebar_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let sidebar_w = self.sidebar_width_px();
        if open == self.sidebar_open {
            return;
        }
        if open {
            self.sidebar_anim_gen = self.sidebar_anim_gen.wrapping_add(1);
        }
        if !window.is_fullscreen() {
            let win_bounds = window.bounds();
            let cur_w = f32::from(win_bounds.size.width);
            let cur_h = win_bounds.size.height;
            if open {
                let max_right = window
                    .display(cx)
                    .map(|d| f32::from(d.bounds().origin.x + d.bounds().size.width))
                    .unwrap_or(cur_w + f32::from(win_bounds.origin.x) + sidebar_w);
                let avail = (max_right - f32::from(win_bounds.origin.x) - cur_w).max(0.0);
                let delta = sidebar_w.min(avail);
                if delta >= 1.0 {
                    for tab in &self.tabs {
                        for leaf in tab.root.leaves() {
                            leaf.read(cx).freeze_resize_for(Duration::from_millis(180));
                        }
                    }
                    let next_w = cur_w + delta;
                    window.resize(gpui::size(px(next_w), cur_h));
                    self.sidebar_added_width = delta;
                    self.sidebar_expected_width = Some(next_w);
                } else {
                    self.sidebar_added_width = 0.0;
                    self.sidebar_expected_width = None;
                }
            } else if self.sidebar_added_width > 0.0 {
                let should_shrink = self
                    .sidebar_expected_width
                    .is_some_and(|exp| (cur_w - exp).abs() < 8.0);
                if should_shrink {
                    for tab in &self.tabs {
                        for leaf in tab.root.leaves() {
                            leaf.read(cx).freeze_resize_for(Duration::from_millis(180));
                        }
                    }
                    let new_w = (cur_w - self.sidebar_added_width).max(520.0);
                    window.resize(gpui::size(px(new_w), cur_h));
                }
                self.sidebar_added_width = 0.0;
                self.sidebar_expected_width = None;
            }
        }
        self.sidebar_open = open;

        // Ensure PTY cols/rows re-sync cleanly once the 180ms freeze window expires.
        cx.spawn(async move |this, cx| {
            smol::Timer::after(Duration::from_millis(200)).await;
            let _ = this.update(cx, |ws, cx| {
                for tab in &ws.tabs {
                    for leaf in tab.root.leaves() {
                        leaf.update(cx, |_, cx| cx.notify());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn open_widget_from_statusbar(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let already = self.sidebar_open && self.focused_widget.as_deref() == Some(id.as_str());
        if already {
            self.focused_widget = None;
            self.set_sidebar_open(false, window, cx);
        } else {
            self.set_sidebar_open(true, window, cx);
            if id == "memory" {
                self.widgets.sample_hardware(true);
            } else if id == "cpu" {
                self.widgets.sample_hardware(false);
            } else if id == "agy_tokens" {
                refresh_agy_quota_async(cx);
            }
            self.focused_widget = Some(id);
        }
        cx.notify();
    }

    pub fn focus_widget_in_sidebar(
        &mut self,
        id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_sidebar_open(true, window, cx);
        if id == "memory" {
            self.widgets.sample_hardware(true);
        } else if id == "cpu" {
            self.widgets.sample_hardware(false);
        }
        self.focused_widget = Some(id);
        cx.notify();
    }

    fn adjust_zoom(&mut self, delta: f32, cx: &mut Context<Self>) {
        self.font_zoom_delta = (self.font_zoom_delta + delta).clamp(-6.0, 20.0);
        self.apply_style_to_all_panes(cx);
        cx.notify();
    }

    fn reset_zoom(&mut self, cx: &mut Context<Self>) {
        self.font_zoom_delta = 0.0;
        self.apply_style_to_all_panes(cx);
        cx.notify();
    }

    fn clear_active_scrollback(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(self.active_tab) {
            let term = tab.active_pane.read(cx).terminal.clone();
            term.update(cx, |t, cx| t.clear_scrollback(cx));
        }
    }

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.is_some() {
            self.close_search(window, cx);
            return;
        }
        self.search = Some(SearchState {
            query: String::new(),
            matches: Vec::new(),
            current: 0,
        });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search = None;
        if let Some(tab) = self.tabs.get(self.active_tab) {
            tab.active_pane
                .update(cx, |v, cx| v.set_search_matches(Vec::new(), None, cx));
            let focus = tab.active_pane.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn refresh_search(&mut self, cx: &mut Context<Self>) {
        let Some(ref mut st) = self.search else {
            return;
        };
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let term = tab.active_pane.read(cx).terminal.clone();
        let matches = term.read(cx).search(&st.query);
        let current = if matches.is_empty() {
            0
        } else {
            matches.len() - 1
        };
        st.matches = matches.clone();
        st.current = current;
        let active_idx = (!matches.is_empty()).then_some(current);
        if let Some(m) = active_idx.and_then(|i| matches.get(i)) {
            let line = m.line;
            term.update(cx, |t, cx| t.scroll_to_line(line, cx));
        }
        tab.active_pane
            .update(cx, |v, cx| v.set_search_matches(matches, active_idx, cx));
        cx.notify();
    }

    fn step_search(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(ref mut st) = self.search else {
            return;
        };
        if st.matches.is_empty() {
            return;
        }
        st.current = (st.current as isize + delta).rem_euclid(st.matches.len() as isize) as usize;
        let idx = st.current;
        let line = st.matches[idx].line;
        let matches = st.matches.clone();
        if let Some(tab) = self.tabs.get(self.active_tab) {
            let term = tab.active_pane.read(cx).terminal.clone();
            term.update(cx, |t, cx| t.scroll_to_line(line, cx));
            tab.active_pane
                .update(cx, |v, cx| v.set_search_matches(matches, Some(idx), cx));
        }
        cx.notify();
    }

    pub fn sidebar_width_px(&self) -> f32 {
        self.config.window.sidebar_width.clamp(220.0, 440.0)
    }

    pub fn add_sample_widget(&mut self, sample: WidgetConfig, cx: &mut Context<Self>) {
        let mut list = self.config.widget.clone();
        if !list.iter().any(|w| w.id == sample.id) {
            list.push(sample);
            self.persist_widgets(list, cx);
        }
    }

    pub fn move_widget(&mut self, id: &str, delta: isize, cx: &mut Context<Self>) {
        let mut list = self.config.widget.clone();
        let Some(idx) = list.iter().position(|w| w.id == id) else {
            return;
        };
        let target = idx as isize + delta;
        if target < 0 || (target as usize) >= list.len() {
            return;
        }
        list.swap(idx, target as usize);
        self.persist_widgets(list, cx);
    }

    pub fn start_new_widget(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.widget_draft = Some(WidgetDraft::new_empty());
        self.overlay = Some(OverlayMode::Settings(SettingsTab::Widgets));
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub fn start_edit_widget(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(w) = self.config.widget.iter().find(|w| w.id == id) {
            self.widget_draft = Some(WidgetDraft::from_config(w));
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    pub fn cancel_widget_draft(&mut self, cx: &mut Context<Self>) {
        self.widget_draft = None;
        cx.notify();
    }

    pub fn set_widget_draft_field(&mut self, field: WidgetDraftField, cx: &mut Context<Self>) {
        if let Some(ref mut d) = self.widget_draft {
            d.focused_field = field;
            cx.notify();
        }
    }

    pub fn set_widget_draft_icon(&mut self, icon: Option<String>, cx: &mut Context<Self>) {
        if let Some(ref mut d) = self.widget_draft {
            d.icon = icon;
            cx.notify();
        }
    }

    pub fn set_widget_draft_location(&mut self, loc: WidgetLocation, cx: &mut Context<Self>) {
        if let Some(ref mut d) = self.widget_draft {
            d.location = loc;
            cx.notify();
        }
    }

    pub fn set_widget_draft_display_mode(
        &mut self,
        mode: WidgetDisplayMode,
        cx: &mut Context<Self>,
    ) {
        if let Some(ref mut d) = self.widget_draft {
            d.display_mode = mode;
            cx.notify();
        }
    }

    pub fn set_widget_draft_interval(&mut self, secs: u64, cx: &mut Context<Self>) {
        if let Some(ref mut d) = self.widget_draft {
            d.interval_secs = secs.max(1);
            cx.notify();
        }
    }

    pub fn set_widget_draft_color(&mut self, color: Option<String>, cx: &mut Context<Self>) {
        if let Some(ref mut d) = self.widget_draft {
            d.color = color;
            cx.notify();
        }
    }

    pub fn test_widget_draft(&mut self, cx: &mut Context<Self>) {
        let Some(ref mut draft) = self.widget_draft else {
            return;
        };
        let cmd = draft.command.trim().to_string();
        if cmd.is_empty() {
            draft.test_output = Some(Err("Enter a shell command first".to_string()));
            cx.notify();
            return;
        }
        draft.test_running = true;
        draft.test_output = None;
        let cwd = self
            .tabs
            .get(self.active_tab)
            .and_then(|t| t.active_pane.read(cx).terminal.read(cx).cwd.clone());
        cx.notify();

        let bg = cx
            .background_executor()
            .spawn(async move { run_widget_command_once(&cmd, cwd.as_deref()) });
        cx.spawn(async move |this, cx| {
            let res = bg.await;
            let _ = this.update(cx, |ws, cx| {
                if let Some(ref mut d) = ws.widget_draft {
                    d.test_running = false;
                    d.test_output = Some(match res {
                        Ok(val) => {
                            if val.lines.len() > 1 {
                                Ok(val.lines.join("\n"))
                            } else if let Some(p) = val.percent {
                                Ok(format!("{} ({:.0}%)", val.text, p * 100.0))
                            } else {
                                Ok(val.text)
                            }
                        }
                        Err(e) => Err(e),
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn save_widget_draft(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.widget_draft.clone() else {
            return;
        };
        let label = draft.label.trim().to_string();
        let cmd = draft.command.trim().to_string();
        if label.is_empty() || cmd.is_empty() {
            if let Some(ref mut d) = self.widget_draft {
                d.test_output = Some(Err("Both Label and Shell Command are required".to_string()));
            }
            cx.notify();
            return;
        }

        let mut list = self.config.widget.clone();
        let slug: String = label
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect::<String>()
            .trim_matches('_')
            .to_string();
        let base_id = if slug.is_empty() {
            "custom_panel".to_string()
        } else {
            slug
        };

        let id = if let Some(existing_id) = draft.editing_id {
            existing_id
        } else {
            let mut candidate = base_id.clone();
            let mut n = 2usize;
            while list.iter().any(|w| w.id == candidate) {
                candidate = format!("{base_id}_{n}");
                n += 1;
            }
            candidate
        };

        let widget = WidgetConfig {
            id: id.clone(),
            kind: WidgetKind::Command,
            label: label.clone(),
            icon: draft.icon.filter(|s| !s.is_empty()),
            command: Some(cmd),
            interval_secs: draft.interval_secs.max(1),
            location: draft.location,
            display_mode: draft.display_mode,
            color: draft.color.filter(|s| !s.is_empty()),
            enabled: true,
        };

        if let Some(slot) = list.iter_mut().find(|w| w.id == id) {
            *slot = widget;
        } else {
            list.push(widget);
        }
        self.widget_draft = None;
        self.widgets.force_refresh_custom(&id);
        self.persist_widgets(list, cx);
        self.show_toast(format!("Saved widget '{label}'"), cx);
    }

    pub fn clear_accent_color(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = remove_config_key(&default_config_path(), &["window", "accent_color"]) {
            self.show_toast(format!("Failed to reset accent color: {e}"), cx);
            return;
        }
        self.reload_config(cx);
        self.show_toast("Reset accent color to theme default".to_string(), cx);
    }

    fn persist_widgets(&mut self, list: Vec<WidgetConfig>, cx: &mut Context<Self>) {
        if let Err(e) = save_widgets_to_config(&default_config_path(), &list) {
            self.toast = Some(format!("Failed to save widgets: {e}"));
        } else {
            self.config.widget = list;
            let active_cwd = self
                .tabs
                .get(self.active_tab)
                .and_then(|t| t.active_pane.read(cx).terminal.read(cx).cwd.clone());
            self.widgets
                .tick_now(&self.config.widget, active_cwd.as_deref(), false);
        }
        cx.notify();
    }

    pub fn update_config_setting(
        &mut self,
        path: &[&str],
        val: delphin_config::TomlValue,
        cx: &mut Context<Self>,
    ) {
        if let Err(e) = update_config_file(&default_config_path(), path, val) {
            self.toast = Some(format!("Failed to save config: {e}"));
        } else {
            self.reload_config(cx);
        }
        cx.notify();
    }

    pub(crate) fn show_toast(&mut self, msg: String, cx: &mut Context<Self>) {
        self.toast = Some(msg);
        self.toast_gen = self.toast_gen.wrapping_add(1);
        let toast_id = self.toast_gen;
        cx.spawn(async move |this, cx| {
            smol::Timer::after(Duration::from_secs(4)).await;
            let _ = this.update(cx, |ws, cx| {
                if ws.toast_gen == toast_id {
                    ws.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn close_overlay(&mut self, cx: &mut Context<Self>) {
        self.recording_keybind = None;
        self.widget_draft = None;
        self.overlay = None;
        cx.notify();
    }

    pub fn focus_active_pane(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get(self.active_tab) {
            let focus = tab.active_pane.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
    }

    pub fn set_settings_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.recording_keybind = None;
        if tab != SettingsTab::Widgets {
            self.widget_draft = None;
        }
        self.overlay = Some(OverlayMode::Settings(tab));
        cx.notify();
    }

    pub fn start_keybind_record(
        &mut self,
        action_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.recording_keybind = Some(action_id.to_string());
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub fn set_keybind(&mut self, action_id: &str, keys: String, cx: &mut Context<Self>) {
        let canon = canonical_action_id(action_id);
        let target_action = if canon.is_empty() { action_id } else { canon };
        let mut list = self.config.keybind.clone();
        list.retain(|k| {
            canonical_action_id(&k.action) != target_action && k.action != target_action
        });
        list.push(KeybindConfig {
            keys,
            action: target_action.to_string(),
        });
        self.persist_keybinds(list, cx);
    }

    pub fn reset_keybind(&mut self, action_id: &str, cx: &mut Context<Self>) {
        let canon = canonical_action_id(action_id);
        let target_action = if canon.is_empty() { action_id } else { canon };
        let mut list = self.config.keybind.clone();
        list.retain(|k| {
            canonical_action_id(&k.action) != target_action && k.action != target_action
        });
        self.persist_keybinds(list, cx);
    }

    fn persist_keybinds(&mut self, list: Vec<KeybindConfig>, cx: &mut Context<Self>) {
        if let Err(e) = save_keybinds_to_config(&default_config_path(), &list) {
            self.show_toast(format!("Failed to save keybinds: {e}"), cx);
        } else {
            self.config.keybind = list;
            register_keybindings(&self.config.keybind, cx);
        }
        self.recording_keybind = None;
        cx.notify();
    }

    pub fn trigger_quick_terminal(&mut self, cx: &mut Context<Self>) {
        self.toggle_quick_terminal(cx);
    }

    pub fn run_install_hooks(&mut self, cx: &mut Context<Self>) {
        let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
        match delphin_agents::install_all(&home) {
            Ok(paths) => {
                let _ = update_config_file(
                    &default_config_path(),
                    &["agents", "hooks_consent"],
                    "accepted".into(),
                );
                self.show_toast(
                    format!("Installed Delphin hooks in {} file(s)", paths.len()),
                    cx,
                );
            }
            Err(e) => {
                self.show_toast(format!("Hook install failed: {e}"), cx);
            }
        }
        self.overlay = None;
        cx.notify();
    }

    pub fn run_remove_hooks(&mut self, cx: &mut Context<Self>) {
        let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
        match delphin_agents::remove_all(&home) {
            Ok(paths) => {
                self.show_toast(
                    format!("Removed Delphin hooks from {} file(s)", paths.len()),
                    cx,
                );
            }
            Err(e) => {
                self.show_toast(format!("Hook removal failed: {e}"), cx);
            }
        }
        cx.notify();
    }

    fn current_cwd(&self, cx: &gpui::App) -> Option<PathBuf> {
        self.tabs
            .get(self.active_tab)
            .and_then(|t| t.active_pane.read(cx).terminal.read(cx).current_dir())
            .map(PathBuf::from)
    }

    fn open_tab_in(
        &mut self,
        cwd: Option<PathBuf>,
        command: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let run_startup = command.is_none();
        let cwd = cwd.or_else(|| self.current_cwd(cx));
        let view = self.spawn_pane(cwd, command, cx);
        if run_startup {
            let script = self.config.startup.on_new_tab.clone();
            self.schedule_startup_script(&view, script.as_deref(), cx);
        }
        self.tabs.push(Tab {
            id: uuid::Uuid::new_v4().to_string(),
            custom_title: None,
            root: PaneNode::Leaf(view.clone()),
            active_pane: view,
            zoomed: false,
        });
        self.active_tab = self.tabs.len() - 1;
        cx.notify();
    }

    pub fn open_tab_in_and_focus(
        &mut self,
        cwd: Option<PathBuf>,
        command: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_tab_in(cwd, command, cx);
        self.focus_active_pane(window, cx);
    }

    pub fn adopt_tabs(&mut self, incoming: Vec<Tab>, window: &mut Window, cx: &mut Context<Self>) {
        if incoming.is_empty() {
            return;
        }
        for tab in incoming {
            for leaf in tab.root.leaves() {
                self.ensure_pane_subscribed(&leaf, cx);
            }
            self.tabs.push(tab);
        }
        self.active_tab = self.tabs.len().saturating_sub(1);
        self.apply_style_to_all_panes(cx);
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    pub fn split_pane(
        &mut self,
        target: Entity<TerminalView>,
        axis: SplitAxis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cwd = target
            .read(cx)
            .terminal
            .read(cx)
            .current_dir()
            .map(PathBuf::from);
        let new_view = self.spawn_pane(cwd, None, cx);
        if self.config.startup.run_on_split {
            let script = self.config.startup.on_new_tab.clone();
            self.schedule_startup_script(&new_view, script.as_deref(), cx);
        }
        if let Some(tab) = self.tabs.get_mut(self.active_tab)
            && tab.root.split_target(&target, new_view.clone(), axis)
        {
            tab.active_pane = new_view.clone();
            tab.zoomed = false;
            let focus = new_view.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    pub fn close_pane_view(
        &mut self,
        target: Entity<TerminalView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.active_pane = target;
        }
        self.close_active_pane(window, cx);
    }

    pub(crate) fn split_active(
        &mut self,
        axis: SplitAxis,
        cwd: Option<PathBuf>,
        command: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let run_startup = command.is_none() && self.config.startup.run_on_split;
        let cwd = cwd.or_else(|| self.current_cwd(cx));
        let new_view = self.spawn_pane(cwd, command, cx);
        if run_startup {
            let script = self.config.startup.on_new_tab.clone();
            self.schedule_startup_script(&new_view, script.as_deref(), cx);
        }
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            let target = tab.active_pane.clone();
            if tab.root.split_target(&target, new_view.clone(), axis) {
                tab.active_pane = new_view.clone();
                tab.zoomed = false;
                let focus = new_view.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            }
        }
        cx.notify();
    }

    fn close_window_with_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let num_windows = cx.global::<AppState>().windows.len();
        if num_windows <= 1 {
            self.save_session_to_disk(Some(window), cx);
        }
        for tab in &self.tabs {
            for leaf in tab.root.leaves() {
                let pid = leaf.read(cx).terminal.read(cx).pane_id.clone();
                let app = cx.global_mut::<AppState>();
                app.agents.remove_pane(&pid);
                set_dock_badge(app.agents.waiting_count());
            }
        }
        window.remove_window();
    }

    fn running_procs_for_panes(
        &self,
        panes: &[Entity<TerminalView>],
        cx: &gpui::App,
    ) -> Vec<String> {
        let agents = &cx.global::<AppState>().agents;
        let mut procs = Vec::new();
        let mut push_unique = |label: String| {
            if !procs.iter().any(|p| p == &label) {
                procs.push(label);
            }
        };
        for leaf in panes {
            let term = leaf.read(cx).terminal.read(cx);
            if let Some(sess) = agents.get(&term.pane_id)
                && matches!(
                    sess.state,
                    AgentState::Working | AgentState::NeedsInput | AgentState::Detected
                )
            {
                push_unique(format!(
                    "{} ({})",
                    sess.agent.display_name(),
                    sess.state.label().to_ascii_lowercase()
                ));
                continue;
            }
            let proc_name = delphin_agents::foreground_process_name(term.raw_fd)
                .or_else(|| self.pane_processes.get(&term.pane_id).cloned());
            if let Some(name) = proc_name {
                let trimmed = name.trim();
                if !trimmed.is_empty() && !delphin_agents::is_shell_proc(trimmed) {
                    push_unique(trimmed.to_string());
                }
            }
        }
        procs
    }

    fn request_close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let leaves: Vec<Entity<TerminalView>> =
            self.tabs.iter().flat_map(|t| t.root.leaves()).collect();
        let running_procs = self.running_procs_for_panes(&leaves, cx);
        if !running_procs.is_empty() {
            self.overlay = Some(OverlayMode::ConfirmClose {
                target: CloseTarget::Window,
                running_procs,
            });
            cx.notify();
            return;
        }
        self.close_window_with_session(window, cx);
    }

    fn close_active_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.is_empty() {
            return;
        }
        let target = self.tabs[self.active_tab].active_pane.clone();
        let running_procs = self.running_procs_for_panes(&[target], cx);
        if !running_procs.is_empty() {
            self.overlay = Some(OverlayMode::ConfirmClose {
                target: CloseTarget::ActivePane,
                running_procs,
            });
            cx.notify();
            return;
        }
        self.perform_close_active_pane(window, cx);
    }

    fn perform_close_active_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.is_empty() {
            return;
        }
        let target = self.tabs[self.active_tab].active_pane.clone();
        let term = target.read(cx).terminal.clone();
        let pane_id = term.read(cx).pane_id.clone();
        let closed_cwd = term.read(cx).cwd.clone().map(PathBuf::from);
        let imgs = term.update(cx, |t, _| t.take_all_images());
        for img in imgs {
            let _ = window.drop_image(img);
        }
        {
            let app = cx.global_mut::<AppState>();
            app.agents.remove_pane(&pane_id);
            set_dock_badge(app.agents.waiting_count());
        }
        self.pane_processes.remove(&pane_id);
        self.subscribed_panes.remove(&pane_id);

        let old_tab = self.tabs.remove(self.active_tab);
        if let Some(new_root) = old_tab.root.remove_target(&target)
            && let Some(next_active) = new_root.leaves().into_iter().next()
        {
            let focus = next_active.read(cx).focus_handle(cx);
            self.tabs.insert(
                self.active_tab,
                Tab {
                    id: old_tab.id,
                    custom_title: old_tab.custom_title,
                    root: new_root,
                    active_pane: next_active,
                    zoomed: false,
                },
            );
            window.focus(&focus, cx);
        } else {
            self.closed_tabs.push((closed_cwd, old_tab.custom_title));
            if self.closed_tabs.len() > 20 {
                self.closed_tabs.remove(0);
            }
            if self.tabs.is_empty() {
                self.close_window_with_session(window, cx);
                return;
            }
            self.active_tab = self.active_tab.min(self.tabs.len() - 1);
            let focus = self.tabs[self.active_tab]
                .active_pane
                .read(cx)
                .focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    /// Close a pane once its process ends. A failed one-off command keeps its pane so
    /// the error stays readable.
    fn close_pane_on_exit(
        &mut self,
        pane_id: &str,
        term: &Entity<Terminal>,
        event: &TerminalNotification,
        cx: &mut Context<Self>,
    ) {
        let TerminalNotification::Exited(code) = event else {
            return;
        };
        if term.read(cx).runs_command && *code != Some(0) {
            return;
        }
        let pane_id = pane_id.to_string();
        let window_handle = self.window_handle;
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = window_handle.update(cx, |_, window, cx| {
                this.update(cx, |ws, cx| ws.remove_exited_pane(&pane_id, window, cx))
            });
        });
    }

    fn remove_exited_pane(&mut self, pane_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let found = self.tabs.iter().enumerate().find_map(|(idx, tab)| {
            let leaves = tab.root.leaves();
            let count = leaves.len();
            leaves
                .into_iter()
                .find(|leaf| leaf.read(cx).terminal.read(cx).pane_id == pane_id)
                .map(|leaf| (idx, leaf, count))
        });
        // The tab may have moved to another window, or the pane is already gone.
        let Some((idx, target, pane_count)) = found else {
            return;
        };

        // These overlays and drags refer to tabs by position or to the active pane.
        if matches!(self.overlay, Some(OverlayMode::ConfirmClose { .. }))
            || (idx == self.active_tab
                && matches!(
                    self.overlay,
                    Some(OverlayMode::RenameTab { .. } | OverlayMode::InstantReplay { .. })
                ))
        {
            self.overlay = None;
        }
        self.tab_drag = None;
        self.split_drag = None;

        if pane_count == 1 {
            self.perform_close_tab_at(idx, window, cx);
        } else {
            let term = target.read(cx).terminal.clone();
            for img in term.update(cx, |t, _| t.take_all_images()) {
                let _ = window.drop_image(img);
            }
            self.pane_processes.remove(pane_id);
            self.subscribed_panes.remove(pane_id);

            let mut tab = self.tabs.remove(idx);
            let Some(root) = tab.root.remove_target(&target) else {
                return;
            };
            if tab.active_pane == target
                && let Some(next) = root.leaves().into_iter().next()
            {
                tab.active_pane = next;
                tab.zoomed = false;
            }
            tab.root = root;
            self.tabs.insert(idx, tab);
            self.focus_active_pane(window, cx);
            cx.notify();
        }
        // An open overlay keeps the keyboard.
        if self.overlay.is_some() && !self.tabs.is_empty() {
            window.focus(&self.focus_handle, cx);
        }
    }

    fn reopen_closed_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((cwd, custom_title)) = self.closed_tabs.pop() else {
            return;
        };
        self.open_tab_in(cwd, None, cx);
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.custom_title = custom_title;
            let focus = tab.active_pane.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    pub fn focus_pane_by_id(
        &mut self,
        pane_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        for (idx, tab) in self.tabs.iter_mut().enumerate() {
            for leaf in tab.root.leaves() {
                if leaf.read(cx).terminal.read(cx).pane_id == pane_id {
                    self.active_tab = idx;
                    tab.active_pane = leaf.clone();
                    let focus = leaf.read(cx).focus_handle(cx);
                    window.focus(&focus, cx);
                    cx.notify();
                    return true;
                }
            }
        }
        false
    }

    pub fn set_active_pane(&mut self, view: Entity<TerminalView>, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab)
            && tab.active_pane != view
        {
            tab.active_pane = view;
            cx.notify();
        }
    }

    pub fn begin_split_drag(&mut self, path: Vec<bool>, axis: SplitAxis, pos: Point<Pixels>) {
        self.split_drag = Some(SplitDrag {
            path,
            axis,
            last_pos: pos,
        });
    }

    pub fn reset_split_ratio(&mut self, path: Vec<bool>, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.root.reset_ratio(&path);
            cx.notify();
        }
    }

    fn begin_tab_drag(&mut self, idx: usize, pos: Point<Pixels>, cx: &gpui::App) {
        let agents = &cx.global::<AppState>().agents;
        let title = self
            .tabs
            .get(idx)
            .map(|t| t.title(&self.pane_processes, Some(agents), cx))
            .unwrap_or_else(|| "Tab".into());
        self.tab_drag = Some(TabDrag {
            tab_index: idx,
            title,
            start_pos: pos,
            current_pos: pos,
            active: false,
            detached_preview: false,
            drop_target_window: None,
        });
    }

    fn detach_tab_at_with_pos(
        &mut self,
        idx: usize,
        drop_pos: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.len() <= 1 || idx >= self.tabs.len() {
            self.show_toast("Cannot detach the only tab in a window".into(), cx);
            return;
        }
        let tab = self.tabs.remove(idx);
        for leaf in tab.root.leaves() {
            let pid = leaf.read(cx).terminal.read(cx).pane_id.clone();
            self.subscribed_panes.remove(&pid);
            self.pane_processes.remove(&pid);
        }
        if idx < self.active_tab {
            self.active_tab -= 1;
        } else {
            self.active_tab = self.active_tab.min(self.tabs.len().saturating_sub(1));
        }
        self.focus_active_pane(window, cx);

        let wb = window.bounds();
        let target_bounds = drop_pos.map(|p| {
            Bounds::new(
                point(wb.origin.x + p.x - px(160.0), wb.origin.y + p.y - px(18.0)),
                wb.size,
            )
        });
        cx.defer(move |cx| {
            open_workspace_window(Some(tab), None, target_bounds, false, cx);
        });
        cx.notify();
    }

    fn on_workspace_mouse_move(
        &mut self,
        ev: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ev.pressed_button != Some(MouseButton::Left) {
            self.split_drag = None;
            if let Some(prev) = self.tab_drag.take()
                && prev.drop_target_window.is_some()
            {
                cx.defer(|cx| set_tab_drop_highlight(None, cx));
            }
            return;
        }

        let sidebar_w = if self.sidebar_open {
            self.sidebar_width_px()
        } else {
            0.0
        };
        if let Some(ref mut drag) = self.split_drag {
            let vp = window.viewport_size();
            let avail_w = (f32::from(vp.width) - sidebar_w).max(120.0);
            let avail_h = (f32::from(vp.height) - 60.0).max(120.0);
            if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                let span = tab.root.ratio_span_for_path(&drag.path, drag.axis);
                let delta = match drag.axis {
                    SplitAxis::Vertical => {
                        f32::from(ev.position.x - drag.last_pos.x) / (avail_w * span).max(80.0)
                    }
                    SplitAxis::Horizontal => {
                        f32::from(ev.position.y - drag.last_pos.y) / (avail_h * span).max(80.0)
                    }
                };
                drag.last_pos = ev.position;
                tab.root.adjust_ratio(&drag.path, delta);
                cx.notify();
            }
            return;
        }

        let mut swap_info: Option<(usize, usize)> = None;
        let mut need_notify = false;
        let mut highlight_update: Option<Option<gpui::WindowId>> = None;
        let wb = window.bounds();
        let source_wid = window.window_handle().window_id();
        let screen_pos = point(wb.origin.x + ev.position.x, wb.origin.y + ev.position.y);

        if let Some(ref mut tdrag) = self.tab_drag {
            tdrag.current_pos = ev.position;
            let dx = f32::from(ev.position.x - tdrag.start_pos.x);
            let dy = f32::from(ev.position.y - tdrag.start_pos.y);
            if !tdrag.active && (dx * dx + dy * dy) >= 64.0 {
                tdrag.active = true;
                need_notify = true;
            }
            if tdrag.active {
                let vp = window.viewport_size();
                let outside_bar = ev.position.y > px(76.0)
                    || ev.position.y < px(-18.0)
                    || ev.position.x < px(-20.0)
                    || ev.position.x > vp.width + px(20.0);
                let next_target = if outside_bar {
                    find_tab_drop_target(source_wid, screen_pos, cx).map(|h| h.window_id())
                } else {
                    None
                };
                if next_target != tdrag.drop_target_window {
                    tdrag.drop_target_window = next_target;
                    highlight_update = Some(next_target);
                    need_notify = true;
                }
                let next_detach = outside_bar && next_target.is_none() && self.tabs.len() > 1;
                if next_detach != tdrag.detached_preview {
                    tdrag.detached_preview = next_detach;
                    need_notify = true;
                }
                if !outside_bar {
                    if dx > 68.0 && tdrag.tab_index + 1 < self.tabs.len() {
                        swap_info = Some((tdrag.tab_index, tdrag.tab_index + 1));
                        tdrag.tab_index += 1;
                        tdrag.start_pos.x += px(68.0);
                        need_notify = true;
                    } else if dx < -68.0 && tdrag.tab_index > 0 {
                        swap_info = Some((tdrag.tab_index, tdrag.tab_index - 1));
                        tdrag.tab_index -= 1;
                        tdrag.start_pos.x -= px(68.0);
                        need_notify = true;
                    }
                } else {
                    need_notify = true;
                }
            }
        }
        if let Some(target_wid) = highlight_update {
            cx.defer(move |cx| set_tab_drop_highlight(target_wid, cx));
        }
        if let Some((a, b)) = swap_info {
            self.tabs.swap(a, b);
            if self.active_tab == a {
                self.active_tab = b;
            } else if self.active_tab == b {
                self.active_tab = a;
            }
        }
        if need_notify {
            cx.notify();
        }
    }

    fn on_workspace_mouse_up(
        &mut self,
        ev: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.split_drag = None;
        if let Some(drag) = self.tab_drag.take() {
            if drag.drop_target_window.is_some() {
                cx.defer(|cx| set_tab_drop_highlight(None, cx));
            }
            if drag.active {
                let wb = window.bounds();
                let source_wid = window.window_handle().window_id();
                let screen_pos = point(wb.origin.x + ev.position.x, wb.origin.y + ev.position.y);
                let outside_bar = ev.position.y > px(76.0)
                    || ev.position.y < px(-18.0)
                    || ev.position.x < px(-20.0)
                    || ev.position.x > window.viewport_size().width + px(20.0);
                if outside_bar
                    && let Some(target_handle) = find_tab_drop_target(source_wid, screen_pos, cx)
                    && drag.tab_index < self.tabs.len()
                {
                    let tab = self.tabs.remove(drag.tab_index);
                    for leaf in tab.root.leaves() {
                        let pid = leaf.read(cx).terminal.read(cx).pane_id.clone();
                        self.subscribed_panes.remove(&pid);
                        self.pane_processes.remove(&pid);
                    }
                    if self.tabs.is_empty() {
                        window.remove_window();
                    } else {
                        if drag.tab_index < self.active_tab {
                            self.active_tab -= 1;
                        } else {
                            self.active_tab =
                                self.active_tab.min(self.tabs.len().saturating_sub(1));
                        }
                        self.focus_active_pane(window, cx);
                        cx.notify();
                    }
                    cx.defer(move |cx| {
                        let _ = target_handle.update(cx, |ws, target_win, cx| {
                            ws.tab_drop_highlight = false;
                            ws.adopt_tabs(vec![tab], target_win, cx);
                            target_win.activate_window();
                        });
                        prune_windows(cx);
                    });
                    return;
                }
                if drag.detached_preview && self.tabs.len() > 1 {
                    self.detach_tab_at_with_pos(drag.tab_index, Some(ev.position), window, cx);
                } else {
                    cx.notify();
                }
            }
        }
    }

    fn focus_direction(&mut self, dir: FocusDir, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab)
            && let Some(next) = tab.root.neighbor_in_direction(&tab.active_pane, dir)
        {
            tab.active_pane = next.clone();
            tab.zoomed = false;
            let focus = next.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            cx.notify();
        }
    }

    fn resize_active_pane(&mut self, axis: SplitAxis, delta: f32, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            let target = tab.active_pane.clone();
            if tab.root.resize_pane_in_direction(&target, axis, delta) {
                cx.notify();
            }
        }
    }

    fn equalize_splits(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            tab.root.equalize();
            self.show_toast("Equalized split sizes".into(), cx);
            cx.notify();
        }
    }

    fn toggle_zoom_pane(&mut self, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
            if tab.root.leaf_count() <= 1 {
                tab.zoomed = false;
                return;
            }
            tab.zoomed = !tab.zoomed;
            let msg = if tab.zoomed {
                "Pane maximized (⌘⇧↩ to restore)"
            } else {
                "Split layout restored"
            };
            self.show_toast(msg.to_string(), cx);
            cx.notify();
        }
    }

    fn jump_next_waiting_agent(&mut self, cx: &mut Context<Self>) {
        let cur_pane = self.active_pane_id(cx);
        let target = cx
            .global::<AppState>()
            .agents
            .next_waiting_pane(cur_pane.as_deref());
        if let Some(pane_id) = target {
            cx.defer(move |cx| {
                focus_pane_across_windows(&pane_id, cx);
            });
        } else {
            self.show_toast("No agents currently waiting for input".into(), cx);
            cx.notify();
        }
    }

    fn copy_last_command_output(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let output = tab
            .active_pane
            .read(cx)
            .terminal
            .read(cx)
            .last_command_output();
        if let Some(text) = output {
            let line_count = text.lines().count();
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
            self.show_toast(
                format!("Copied last command output ({line_count} lines)"),
                cx,
            );
        } else {
            self.show_toast("No completed command output captured yet".to_string(), cx);
        }
        cx.notify();
    }

    fn send_last_output_to_agy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let term = tab.active_pane.read(cx).terminal.read(cx);
        let Some(output) = term.last_command_output() else {
            self.show_toast("No completed command output captured yet".to_string(), cx);
            return;
        };
        let exit_code = term.last_exit_code;
        let trimmed: String = output
            .chars()
            .rev()
            .take(4500)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        let prompt = match exit_code {
            Some(code) if code != 0 => format!(
                "My last shell command exited with code {code}. Explain and fix this error:\n\n{trimmed}"
            ),
            _ => format!("Help me understand or act on this command output:\n\n{trimmed}"),
        };
        let cmd = format!("agy {}", shell_quote(&prompt));
        self.split_active(SplitAxis::Vertical, None, Some(cmd), window, cx);
        self.show_toast("Sent command output to agy".to_string(), cx);
    }

    fn open_instant_replay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let frames = tab.active_pane.read(cx).terminal.read(cx).replay_frames();
        if frames.is_empty() {
            self.show_toast("No Instant Replay frames captured yet".to_string(), cx);
            return;
        }
        let index = frames.len().saturating_sub(1);
        self.overlay = Some(OverlayMode::InstantReplay { frames, index });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn open_rename_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let agents = &cx.global::<AppState>().agents;
        let current = self
            .tabs
            .get(self.active_tab)
            .map(|t| t.title(&self.pane_processes, Some(agents), cx))
            .unwrap_or_default();
        self.overlay = Some(OverlayMode::RenameTab { input: current });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub fn session_file_path() -> PathBuf {
        default_config_dir().join("session.json")
    }

    fn save_session_to_disk(&self, window: Option<&Window>, cx: &gpui::App) {
        if self.tabs.is_empty() {
            return;
        }
        let window_bounds = window.map(|w| {
            let b = w.bounds();
            SavedWindowBounds {
                x: f32::from(b.origin.x),
                y: f32::from(b.origin.y),
                width: f32::from(b.size.width),
                height: f32::from(b.size.height),
            }
        });
        let session = SavedSession {
            active_tab: self.active_tab.min(self.tabs.len().saturating_sub(1)),
            tabs: self
                .tabs
                .iter()
                .map(|t| SavedTab {
                    custom_title: t.custom_title.clone(),
                    root: snapshot_pane_node(&t.root, cx),
                })
                .collect(),
            window_bounds,
        };
        let path = Self::session_file_path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(&session) {
            let _ = std::fs::write(path, json);
        }
    }

    fn restore_pane_node(
        &mut self,
        saved: &SavedPaneNode,
        cx: &mut Context<Self>,
    ) -> (PaneNode, Entity<TerminalView>) {
        match saved {
            SavedPaneNode::Leaf { cwd } => {
                let cwd_path = cwd
                    .as_deref()
                    .map(PathBuf::from)
                    .filter(|p| p.as_os_str() != "/" && p.exists());
                let view = self.spawn_pane(cwd_path, None, cx);
                (PaneNode::Leaf(view.clone()), view)
            }
            SavedPaneNode::Split {
                vertical,
                ratio,
                first,
                second,
            } => {
                let (first_node, first_active) = self.restore_pane_node(first, cx);
                let (second_node, _) = self.restore_pane_node(second, cx);
                (
                    PaneNode::Split {
                        axis: if *vertical {
                            SplitAxis::Vertical
                        } else {
                            SplitAxis::Horizontal
                        },
                        ratio: *ratio,
                        first: Box::new(first_node),
                        second: Box::new(second_node),
                    },
                    first_active,
                )
            }
        }
    }

    fn restore_session_from_disk(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Ok(raw) = std::fs::read_to_string(Self::session_file_path()) else {
            return false;
        };
        let Ok(saved) = serde_json::from_str::<SavedSession>(&raw) else {
            return false;
        };
        if saved.tabs.is_empty() {
            return false;
        }
        for existing_tab in self.tabs.drain(..) {
            for leaf in existing_tab.root.leaves() {
                let term = leaf.read(cx).terminal.clone();
                let pid = term.read(cx).pane_id.clone();
                let imgs = term.update(cx, |t, _| t.take_all_images());
                for img in imgs {
                    let _ = window.drop_image(img);
                }
                cx.global_mut::<AppState>().agents.remove_pane(&pid);
                self.pane_processes.remove(&pid);
                self.subscribed_panes.remove(&pid);
            }
        }
        set_dock_badge(cx.global::<AppState>().agents.waiting_count());
        for st in &saved.tabs {
            let (root, active_pane) = self.restore_pane_node(&st.root, cx);
            self.tabs.push(Tab {
                id: uuid::Uuid::new_v4().to_string(),
                custom_title: st.custom_title.clone(),
                root,
                active_pane,
                zoomed: false,
            });
        }
        self.active_tab = saved.active_tab.min(self.tabs.len().saturating_sub(1));
        if let Some(tab) = self.tabs.get(self.active_tab) {
            let focus = tab.active_pane.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        }
        true
    }

    fn close_tab_at(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        let leaves = self.tabs[idx].root.leaves();
        let running_procs = self.running_procs_for_panes(&leaves, cx);
        if !running_procs.is_empty() {
            self.overlay = Some(OverlayMode::ConfirmClose {
                target: CloseTarget::Tab(idx),
                running_procs,
            });
            cx.notify();
            return;
        }
        self.perform_close_tab_at(idx, window, cx);
    }

    fn perform_close_tab_at(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() {
            return;
        }
        let removed = self.tabs.remove(idx);
        for leaf in removed.root.leaves() {
            let term = leaf.read(cx).terminal.clone();
            let pid = term.read(cx).pane_id.clone();
            let imgs = term.update(cx, |t, _| t.take_all_images());
            for img in imgs {
                let _ = window.drop_image(img);
            }
            cx.global_mut::<AppState>().agents.remove_pane(&pid);
            self.pane_processes.remove(&pid);
            self.subscribed_panes.remove(&pid);
        }
        let closed_cwd = removed
            .active_pane
            .read(cx)
            .terminal
            .read(cx)
            .cwd
            .clone()
            .map(PathBuf::from);
        self.closed_tabs.push((closed_cwd, removed.custom_title));
        if self.closed_tabs.len() > 20 {
            self.closed_tabs.remove(0);
        }
        set_dock_badge(cx.global::<AppState>().agents.waiting_count());
        if self.tabs.is_empty() {
            self.close_window_with_session(window, cx);
            return;
        }
        if idx < self.active_tab {
            self.active_tab -= 1;
        } else {
            self.active_tab = self.active_tab.min(self.tabs.len() - 1);
        }
        let focus = self.tabs[self.active_tab]
            .active_pane
            .read(cx)
            .focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
        cx.defer(|_| delphin_macos::trim_memory());
    }

    pub(crate) fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index < self.tabs.len() {
            self.active_tab = index;
            let focus = self.tabs[index].active_pane.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            cx.notify();
        }
    }

    pub fn toggle_quick_terminal(&mut self, cx: &mut Context<Self>) {
        let opts = self.spawn_options(self.current_cwd(cx), None);
        let style = self.build_terminal_style();
        let height = self.config.quick_terminal.height;
        let blur = self.config.window.blur;
        let mut qt = cx.global::<AppState>().quick_terminal.clone();
        qt.toggle(opts, style, height, blur, cx);
    }

    fn launch_agent_resume(
        &mut self,
        agent: AgentKind,
        conversation_id: Option<&str>,
        cwd: Option<&str>,
        split: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlay = None;
        let clean_quote = |raw: &str| -> String {
            let clean: String = raw
                .chars()
                .filter(|c| !matches!(c, '\0' | '\r' | '\n'))
                .collect();
            shell_quote(&clean)
        };
        let cmd = match (agent, conversation_id) {
            (AgentKind::Agy, Some(id)) => format!("agy --resume {}", clean_quote(id)),
            (AgentKind::Agy, None) => "agy --continue".to_string(),
            (AgentKind::Claude, Some(id)) => format!("claude --resume {}", clean_quote(id)),
            (AgentKind::Claude, None) => "claude --continue".to_string(),
            (AgentKind::Opencode, Some(id)) => format!("opencode -s {}", clean_quote(id)),
            (AgentKind::Opencode, None) => "opencode -c".to_string(),
            (AgentKind::Gemini, _) => "gemini --resume".to_string(),
            (AgentKind::Codex, _) => "codex".to_string(),
        };
        let cwd_path = cwd.filter(|s| !s.is_empty()).map(PathBuf::from);
        if split {
            self.split_active(SplitAxis::Vertical, cwd_path, Some(cmd), window, cx);
        } else {
            self.open_tab_in_and_focus(cwd_path, Some(cmd), window, cx);
        }
        self.register_active_pane_agent(agent, cx);
        cx.notify();
    }

    fn register_active_pane_agent(&self, agent: AgentKind, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return;
        };
        let term = tab.active_pane.read(cx).terminal.read(cx);
        let pane_id = term.pane_id.clone();
        let cwd = term.cwd.clone();
        cx.global_mut::<AppState>()
            .agents
            .register_launched(pane_id, agent, cwd);
    }

    fn launch_command_with_target(
        &mut self,
        cmd: String,
        target: LaunchTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            LaunchTarget::NewTab => self.open_tab_in_and_focus(None, Some(cmd), window, cx),
            LaunchTarget::SplitRight => {
                self.split_active(SplitAxis::Vertical, None, Some(cmd), window, cx)
            }
            LaunchTarget::SplitDown => {
                self.split_active(SplitAxis::Horizontal, None, Some(cmd), window, cx)
            }
        }
    }

    fn execute_palette_command(
        &mut self,
        cmd: PaletteCommand,
        target: LaunchTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlay = None;
        match cmd {
            PaletteCommand::NewTab => self.open_tab_in_and_focus(None, None, window, cx),
            PaletteCommand::NewWindow => {
                let cwd = self.current_cwd(cx);
                cx.defer(move |cx| open_workspace_window(None, cwd, None, false, cx));
            }
            PaletteCommand::DetachTabToNewWindow => {
                self.detach_tab_at_with_pos(self.active_tab, None, window, cx);
            }
            PaletteCommand::MergeAllWindows => {
                let wh = window.window_handle();
                cx.defer(move |cx| {
                    if let Some(typed) = wh.downcast::<Workspace>() {
                        merge_all_windows_into(typed, cx);
                    }
                });
            }
            PaletteCommand::ReopenClosedTab => self.reopen_closed_tab(window, cx),
            PaletteCommand::PasteHistory => {
                self.overlay = Some(OverlayMode::PasteHistory {
                    query: String::new(),
                    selected: 0,
                });
                window.focus(&self.focus_handle, cx);
            }
            PaletteCommand::SetMark => {
                if let Some(tab) = self.tabs.get(self.active_tab) {
                    let term = tab.active_pane.read(cx).terminal.clone();
                    term.update(cx, |t, cx| t.add_mark(cx));
                }
            }
            PaletteCommand::PrevMark => {
                if let Some(tab) = self.tabs.get(self.active_tab) {
                    let term = tab.active_pane.read(cx).terminal.clone();
                    term.update(cx, |t, cx| t.jump_mark(-1, cx));
                }
            }
            PaletteCommand::NextMark => {
                if let Some(tab) = self.tabs.get(self.active_tab) {
                    let term = tab.active_pane.read(cx).terminal.clone();
                    term.update(cx, |t, cx| t.jump_mark(1, cx));
                }
            }
            PaletteCommand::EmbedImage => {
                self.overlay = Some(OverlayMode::EmbedImage {
                    input: String::new(),
                });
                window.focus(&self.focus_handle, cx);
            }
            PaletteCommand::SplitVertical => {
                self.split_active(SplitAxis::Vertical, None, None, window, cx)
            }
            PaletteCommand::SplitHorizontal => {
                self.split_active(SplitAxis::Horizontal, None, None, window, cx)
            }
            PaletteCommand::EqualizeSplits => self.equalize_splits(cx),
            PaletteCommand::ClosePane => self.close_active_pane(window, cx),
            PaletteCommand::ToggleSidebar => {
                let next = !self.sidebar_open;
                self.set_sidebar_open(next, window, cx);
            }
            PaletteCommand::OpenSettings => {
                self.overlay = Some(OverlayMode::Settings(SettingsTab::default()));
                window.focus(&self.focus_handle, cx);
            }
            PaletteCommand::CreateWidget => {
                self.start_new_widget(window, cx);
            }
            PaletteCommand::ToggleQuickTerminal => self.toggle_quick_terminal(cx),
            PaletteCommand::Find => self.open_search(window, cx),
            PaletteCommand::ClearScrollback => self.clear_active_scrollback(cx),
            PaletteCommand::ZoomIn => self.adjust_zoom(1.0, cx),
            PaletteCommand::ZoomOut => self.adjust_zoom(-1.0, cx),
            PaletteCommand::ZoomReset => self.reset_zoom(cx),
            PaletteCommand::ToggleBroadcast => {
                self.broadcast_input = !self.broadcast_input;
            }
            PaletteCommand::ToggleZoomPane => self.toggle_zoom_pane(cx),
            PaletteCommand::CopyLastOutput => self.copy_last_command_output(cx),
            PaletteCommand::SendOutputToAgy => self.send_last_output_to_agy(window, cx),
            PaletteCommand::OpenSnippets => {
                self.overlay = Some(OverlayMode::Snippets {
                    query: String::new(),
                    selected: 0,
                });
                window.focus(&self.focus_handle, cx);
            }
            PaletteCommand::OpenProjectSwitcher => {
                self.open_project_switcher(window, cx);
                return;
            }
            PaletteCommand::OpenShellHistory => {
                self.open_shell_history(window, cx);
                return;
            }
            PaletteCommand::OpenLayouts => {
                self.open_layouts_overlay(window, cx);
                return;
            }
            PaletteCommand::SaveCurrentLayout => {
                self.open_save_layout_prompt(window, cx);
                return;
            }
            PaletteCommand::ToggleZenMode => {
                self.toggle_zen_mode(window, cx);
                return;
            }
            PaletteCommand::ApplyLayoutPreset(preset) => {
                self.apply_layout_preset(preset, window, cx);
                return;
            }
            PaletteCommand::SaveSession => {
                self.save_session_to_disk(Some(window), cx);
                self.show_toast("Workspace session saved".to_string(), cx);
            }
            PaletteCommand::RestoreSession => {
                if self.restore_session_from_disk(window, cx) {
                    self.show_toast("Restored workspace session".to_string(), cx);
                } else {
                    self.show_toast("No saved workspace session found".to_string(), cx);
                }
            }
            PaletteCommand::ToggleReplay => self.open_instant_replay(window, cx),
            PaletteCommand::RenameTab => self.open_rename_tab(window, cx),
            PaletteCommand::ResumeAgyPicker => {
                cx.global_mut::<AppState>().agy_usage.refresh(None);
                self.overlay = Some(OverlayMode::AgyResume {
                    query: String::new(),
                    split: target != LaunchTarget::NewTab,
                    selected: 0,
                });
                window.focus(&self.focus_handle, cx);
            }
            PaletteCommand::ContinueAgyLatest => {
                let agent = self.active_pane_agent_kind(cx).unwrap_or(AgentKind::Agy);
                self.launch_agent_resume(
                    agent,
                    None,
                    None,
                    target != LaunchTarget::NewTab,
                    window,
                    cx,
                );
            }
            PaletteCommand::JumpNextWaitingAgent => self.jump_next_waiting_agent(cx),
            PaletteCommand::InstallHooks => self.run_install_hooks(cx),
            PaletteCommand::RemoveHooks => self.run_remove_hooks(cx),
            PaletteCommand::RunSetupWizard => self.open_setup_wizard(window, cx),
            PaletteCommand::LaunchAgent(kind) => {
                let bin = match kind {
                    AgentKind::Agy => "agy",
                    AgentKind::Claude => "claude",
                    AgentKind::Codex => "codex",
                    AgentKind::Opencode => "opencode",
                    AgentKind::Gemini => "gemini",
                };
                self.launch_command_with_target(bin.to_string(), target, window, cx);
                self.register_active_pane_agent(kind, cx);
            }
            PaletteCommand::LaunchAgentContinue(kind) => {
                let cmd = match kind {
                    AgentKind::Agy => "agy --continue",
                    AgentKind::Claude => "claude --continue",
                    AgentKind::Codex => "codex resume --last",
                    AgentKind::Opencode => "opencode --continue",
                    AgentKind::Gemini => "gemini --resume",
                };
                self.launch_command_with_target(cmd.to_string(), target, window, cx);
                self.register_active_pane_agent(kind, cx);
            }
        }
        cx.notify();
    }

    fn paste_into_active_overlay(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let clean = text.replace(['\r', '\n'], "");
        if let Some(ref mut st) = self.search
            && self.overlay.is_none()
        {
            st.query.push_str(&clean);
            self.refresh_search(cx);
            return true;
        }
        if let Some(ref mut draft) = self.widget_draft {
            let target = match draft.focused_field {
                WidgetDraftField::Label => &mut draft.label,
                WidgetDraftField::Command => &mut draft.command,
            };
            target.push_str(&clean);
            cx.notify();
            return true;
        }
        if let Some(ref mut draft) = self.startup_draft {
            draft.value.push_str(&clean);
            cx.notify();
            return true;
        }
        let Some(ref mut mode) = self.overlay else {
            return false;
        };
        match mode {
            OverlayMode::CommandPalette { query, selected }
            | OverlayMode::AgyResume {
                query, selected, ..
            }
            | OverlayMode::PasteHistory { query, selected }
            | OverlayMode::Snippets { query, selected }
            | OverlayMode::ProjectSwitcher {
                query, selected, ..
            }
            | OverlayMode::ShellHistory {
                query, selected, ..
            } => {
                query.push_str(&clean);
                *selected = 0;
                cx.notify();
                true
            }
            OverlayMode::Layouts {
                query,
                selected,
                saving_name,
                ..
            } => {
                if let Some(name) = saving_name {
                    name.push_str(&clean);
                } else {
                    query.push_str(&clean);
                    *selected = 0;
                }
                cx.notify();
                true
            }
            OverlayMode::RenameTab { input } | OverlayMode::EmbedImage { input } => {
                input.push_str(&clean);
                cx.notify();
                true
            }
            _ => false,
        }
    }

    fn on_overlay_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Handle floating Cmd+F search bar keys when no modal overlay is open.
        if self.overlay.is_none() && self.search.is_some() {
            let key = event.keystroke.key.as_str();
            if event.keystroke.modifiers.platform && key == "backspace" {
                if let Some(ref mut st) = self.search {
                    st.query.clear();
                }
                self.refresh_search(cx);
                cx.stop_propagation();
                return;
            }
            match key {
                "escape" => {
                    self.close_search(window, cx);
                    cx.stop_propagation();
                    return;
                }
                "enter" => {
                    let delta = if event.keystroke.modifiers.shift {
                        -1
                    } else {
                        1
                    };
                    self.step_search(delta, cx);
                    cx.stop_propagation();
                    return;
                }
                "backspace" => {
                    if let Some(ref mut st) = self.search {
                        st.query.pop();
                    }
                    self.refresh_search(cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {
                    if !event.keystroke.modifiers.platform
                        && !event.keystroke.modifiers.control
                        && let Some(ref ch) = event.keystroke.key_char
                    {
                        if let Some(ref mut st) = self.search {
                            st.query.push_str(ch);
                        }
                        self.refresh_search(cx);
                        cx.stop_propagation();
                        return;
                    }
                }
            }
            return;
        }

        if self.overlay.is_none() {
            return;
        }
        let key = event.keystroke.key.as_str();
        if let Some(action_id) = self.recording_keybind.clone() {
            if key == "escape" {
                self.recording_keybind = None;
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if let Some(spec) = format_keystroke_spec(&event.keystroke) {
                self.set_keybind(&action_id, spec, cx);
                cx.stop_propagation();
                return;
            }
            return;
        }
        if let Some(ref mut draft) = self.widget_draft {
            if key == "escape" {
                self.widget_draft = None;
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if key == "tab" {
                draft.focused_field = match draft.focused_field {
                    WidgetDraftField::Label => WidgetDraftField::Command,
                    WidgetDraftField::Command => WidgetDraftField::Label,
                };
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if key == "enter" && event.keystroke.modifiers.platform {
                self.save_widget_draft(cx);
                cx.stop_propagation();
                return;
            }
            let target = match draft.focused_field {
                WidgetDraftField::Label => &mut draft.label,
                WidgetDraftField::Command => &mut draft.command,
            };
            if event.keystroke.modifiers.platform && key == "v" {
                if let Some(clip) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    let clean = clip.replace(['\r', '\n'], " ");
                    target.push_str(&clean);
                }
            } else if event.keystroke.modifiers.platform && key == "backspace" {
                target.clear();
            } else if key == "backspace" {
                target.pop();
            } else if !event.keystroke.modifiers.platform
                && !event.keystroke.modifiers.control
                && let Some(ref ch) = event.keystroke.key_char
            {
                target.push_str(ch);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if let Some(ref mut draft) = self.startup_draft {
            if key == "escape" {
                self.startup_draft = None;
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if key == "enter" {
                self.commit_startup_draft(cx);
                cx.stop_propagation();
                return;
            }
            if event.keystroke.modifiers.platform && key == "v" {
                if let Some(clip) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    draft.value.push_str(&clip.replace(['\r', '\n'], " "));
                }
            } else if event.keystroke.modifiers.platform && key == "backspace" {
                draft.value.clear();
            } else if key == "backspace" {
                draft.value.pop();
            } else if !event.keystroke.modifiers.platform
                && !event.keystroke.modifiers.control
                && let Some(ref ch) = event.keystroke.key_char
            {
                draft.value.push_str(ch);
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if key == "escape" {
            if matches!(self.overlay, Some(OverlayMode::Onboarding(_))) {
                self.skip_onboarding(window, cx);
                cx.stop_propagation();
                return;
            }
            self.overlay = None;
            self.focus_active_pane(window, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }

        // Snapshot agy/Claude/OpenCode recent lists outside mutable borrow on self.overlay.
        let all_agent_recent: Vec<(AgentKind, String, String, Option<String>)> = {
            let snap = cx.global::<AppState>().agy_usage.snapshot();
            let mut items: Vec<(u64, AgentKind, String, String, Option<String>)> = Vec::new();
            for u in snap
                .recent
                .iter()
                .chain(snap.claude_recent.iter())
                .chain(snap.opencode_recent.iter())
            {
                items.push((
                    u.updated_unix_secs,
                    u.agent,
                    u.conversation_id.clone(),
                    format!("{} {} {}", u.agent.display_name(), u.title, u.model),
                    u.cwd.clone(),
                ));
            }
            items.sort_by_key(|it| std::cmp::Reverse(it.0));
            items
                .into_iter()
                .map(|(_, a, id, hay, cwd)| (a, id, hay, cwd))
                .collect()
        };
        let agy_recent = cx.global::<AppState>().agy_usage.snapshot().recent.clone();
        let _ = &agy_recent;
        let paste_hist = self.paste_history.clone();
        let snippets = self.config.snippet.clone();
        let cmd_clear = event.keystroke.modifiers.platform && key == "backspace";

        let Some(ref mut mode) = self.overlay else {
            return;
        };

        match mode {
            OverlayMode::CommandPalette { query, selected } => {
                let filtered = filter_commands(query);
                match key {
                    "down" => {
                        if !filtered.is_empty() {
                            *selected = (*selected + 1) % filtered.len();
                        }
                    }
                    "up" => {
                        if !filtered.is_empty() {
                            *selected = (*selected + filtered.len() - 1) % filtered.len();
                        }
                    }
                    "enter" => {
                        if let Some(item) = filtered.get(*selected) {
                            let cmd = item.command;
                            self.execute_palette_command(cmd, LaunchTarget::NewTab, window, cx);
                        }
                        cx.stop_propagation();
                        return;
                    }
                    "backspace" => {
                        if cmd_clear {
                            query.clear();
                        } else {
                            query.pop();
                        }
                        *selected = 0;
                    }
                    _ => {
                        if !event.keystroke.modifiers.platform
                            && !event.keystroke.modifiers.control
                            && let Some(ref ch) = event.keystroke.key_char
                        {
                            query.push_str(ch);
                            *selected = 0;
                        }
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }
            OverlayMode::AgentLauncher { target, selected } => {
                match key {
                    "down" => *selected = (*selected + 1) % AGENT_ITEMS.len(),
                    "up" => *selected = (*selected + AGENT_ITEMS.len() - 1) % AGENT_ITEMS.len(),
                    "tab" => *target = target.next(),
                    "enter" => {
                        let cmd = AGENT_ITEMS[*selected].command;
                        let tgt = *target;
                        self.execute_palette_command(cmd, tgt, window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    _ => {}
                }
                cx.stop_propagation();
                cx.notify();
            }
            OverlayMode::AgyResume {
                query,
                split,
                selected,
            } => {
                let q = query.clone();
                let filtered: Vec<(AgentKind, String, Option<String>)> = all_agent_recent
                    .iter()
                    .filter(|(_, id, hay, _)| {
                        crate::palette::fuzzy_matches(&q, hay)
                            || crate::palette::fuzzy_matches(&q, id)
                    })
                    .map(|(a, id, _, cwd)| (*a, id.clone(), cwd.clone()))
                    .collect();
                let total = 1 + filtered.len();
                match key {
                    "down" => *selected = (*selected + 1) % total,
                    "up" => *selected = (*selected + total - 1) % total,
                    "tab" => *split = !*split,
                    "backspace" => {
                        if cmd_clear {
                            query.clear();
                        } else {
                            query.pop();
                        }
                        *selected = 0;
                    }
                    "enter" => {
                        let use_split = *split;
                        let sel = *selected;
                        if sel == 0 {
                            let preferred =
                                self.active_pane_agent_kind(cx).unwrap_or(AgentKind::Agy);
                            self.launch_agent_resume(preferred, None, None, use_split, window, cx);
                        } else if let Some((agent, conv_id, cwd)) = filtered.get(sel - 1).cloned() {
                            self.launch_agent_resume(
                                agent,
                                Some(&conv_id),
                                cwd.as_deref(),
                                use_split,
                                window,
                                cx,
                            );
                        }
                        cx.stop_propagation();
                        return;
                    }
                    _ => {
                        if !event.keystroke.modifiers.platform
                            && !event.keystroke.modifiers.control
                            && let Some(ref ch) = event.keystroke.key_char
                        {
                            query.push_str(ch);
                            *selected = 0;
                        }
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }
            OverlayMode::PasteHistory { query, selected } => {
                let q = query.clone();
                let filtered: Vec<String> = paste_hist
                    .iter()
                    .filter(|s| crate::palette::fuzzy_matches(&q, s))
                    .cloned()
                    .collect();
                match key {
                    "down" if !filtered.is_empty() => *selected = (*selected + 1) % filtered.len(),
                    "up" if !filtered.is_empty() => {
                        *selected = (*selected + filtered.len() - 1) % filtered.len()
                    }
                    "backspace" => {
                        if cmd_clear {
                            query.clear();
                        } else {
                            query.pop();
                        }
                        *selected = 0;
                    }
                    "enter" => {
                        if let Some(text) = filtered.get(*selected).cloned() {
                            self.overlay = None;
                            if let Some(tab) = self.tabs.get(self.active_tab) {
                                let pane = tab.active_pane.clone();
                                pane.update(cx, |v, cx| {
                                    v.terminal.update(cx, |t, cx| t.paste(&text, cx));
                                });
                                let focus = pane.read(cx).focus_handle(cx);
                                window.focus(&focus, cx);
                            }
                        }
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    _ => {
                        if !event.keystroke.modifiers.platform
                            && !event.keystroke.modifiers.control
                            && let Some(ref ch) = event.keystroke.key_char
                        {
                            query.push_str(ch);
                            *selected = 0;
                        }
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }
            OverlayMode::RenameTab { input } => {
                match key {
                    "enter" => {
                        let new_name = input.trim().to_string();
                        if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                            tab.custom_title = (!new_name.is_empty()).then_some(new_name);
                            let focus = tab.active_pane.read(cx).focus_handle(cx);
                            window.focus(&focus, cx);
                        }
                        self.overlay = None;
                    }
                    "backspace" => {
                        if cmd_clear {
                            input.clear();
                        } else {
                            input.pop();
                        }
                    }
                    _ => {
                        if !event.keystroke.modifiers.platform
                            && !event.keystroke.modifiers.control
                            && let Some(ref ch) = event.keystroke.key_char
                        {
                            input.push_str(ch);
                        }
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }
            OverlayMode::EmbedImage { input } => {
                match key {
                    "enter" => {
                        let raw = input
                            .trim()
                            .trim_matches(|c| c == '"' || c == '\'')
                            .to_string();
                        let expanded = expand_tilde(&raw);
                        self.overlay = None;
                        if !expanded.is_empty()
                            && let Some(tab) = self.tabs.get(self.active_tab)
                        {
                            let pane = tab.active_pane.clone();
                            let res = pane.update(cx, |v, cx| {
                                v.terminal.update(cx, |t, cx| {
                                    t.embed_image_file(std::path::Path::new(&expanded), cx)
                                })
                            });
                            if let Err(e) = res {
                                self.show_toast(format!("Embed failed: {e}"), cx);
                            }
                            let focus = pane.read(cx).focus_handle(cx);
                            window.focus(&focus, cx);
                        }
                    }
                    "backspace" => {
                        if cmd_clear {
                            input.clear();
                        } else {
                            input.pop();
                        }
                    }
                    _ => {
                        if !event.keystroke.modifiers.platform
                            && !event.keystroke.modifiers.control
                            && let Some(ref ch) = event.keystroke.key_char
                        {
                            input.push_str(ch);
                        }
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }
            OverlayMode::Snippets { query, selected } => {
                let q = query.clone();
                let filtered: Vec<delphin_config::SnippetConfig> = snippets
                    .iter()
                    .filter(|s| {
                        crate::palette::fuzzy_matches(&q, &s.name)
                            || crate::palette::fuzzy_matches(&q, &s.command)
                    })
                    .cloned()
                    .collect();
                match key {
                    "down" if !filtered.is_empty() => *selected = (*selected + 1) % filtered.len(),
                    "up" if !filtered.is_empty() => {
                        *selected = (*selected + filtered.len() - 1) % filtered.len()
                    }
                    "backspace" => {
                        if cmd_clear {
                            query.clear();
                        } else {
                            query.pop();
                        }
                        *selected = 0;
                    }
                    "enter" => {
                        if let Some(snip) = filtered.get(*selected).cloned() {
                            self.overlay = None;
                            if let Some(tab) = self.tabs.get(self.active_tab) {
                                let pane = tab.active_pane.clone();
                                let mut bytes = snip.command.into_bytes();
                                if !bytes.windows(2).any(|w| w == b"{{") {
                                    bytes.push(b'\n');
                                }
                                pane.update(cx, |v, cx| {
                                    v.terminal.update(cx, |t, _| t.write_bytes(bytes));
                                });
                                let focus = pane.read(cx).focus_handle(cx);
                                window.focus(&focus, cx);
                            }
                        }
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    _ => {
                        if !event.keystroke.modifiers.platform
                            && !event.keystroke.modifiers.control
                            && let Some(ref ch) = event.keystroke.key_char
                        {
                            query.push_str(ch);
                            *selected = 0;
                        }
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }
            OverlayMode::ProjectSwitcher {
                query,
                projects,
                selected,
                ..
            } => {
                let q = query.clone();
                let filtered: Vec<PathBuf> = crate::overlays_extra::filter_projects(&q, projects)
                    .into_iter()
                    .map(|p| p.path.clone())
                    .collect();
                match key {
                    "down" if !filtered.is_empty() => *selected = (*selected + 1) % filtered.len(),
                    "up" if !filtered.is_empty() => {
                        *selected = (*selected + filtered.len() - 1) % filtered.len()
                    }
                    "backspace" => {
                        if cmd_clear {
                            query.clear();
                        } else {
                            query.pop();
                        }
                        *selected = 0;
                    }
                    "enter" => {
                        if let Some(path) = filtered.get(*selected).cloned() {
                            let split = event.keystroke.modifiers.shift;
                            let cd_in_place = event.keystroke.modifiers.alt;
                            self.open_project_path(path, split, cd_in_place, window, cx);
                        }
                        cx.stop_propagation();
                        return;
                    }
                    _ => {
                        if !event.keystroke.modifiers.platform
                            && !event.keystroke.modifiers.control
                            && let Some(ref ch) = event.keystroke.key_char
                        {
                            query.push_str(ch);
                            *selected = 0;
                        }
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }
            OverlayMode::ShellHistory {
                query,
                entries,
                selected,
                ..
            } => {
                let q = query.clone();
                let filtered: Vec<String> = crate::overlays_extra::filter_history(&q, entries)
                    .into_iter()
                    .map(|e| e.command.clone())
                    .collect();
                match key {
                    "down" if !filtered.is_empty() => *selected = (*selected + 1) % filtered.len(),
                    "up" if !filtered.is_empty() => {
                        *selected = (*selected + filtered.len() - 1) % filtered.len()
                    }
                    "backspace" => {
                        if cmd_clear {
                            query.clear();
                        } else {
                            query.pop();
                        }
                        *selected = 0;
                    }
                    "enter" => {
                        if let Some(cmd) = filtered.get(*selected).cloned() {
                            let execute = event.keystroke.modifiers.shift;
                            self.insert_shell_history_command(&cmd, execute, window, cx);
                        }
                        cx.stop_propagation();
                        return;
                    }
                    _ => {
                        if !event.keystroke.modifiers.platform
                            && !event.keystroke.modifiers.control
                            && let Some(ref ch) = event.keystroke.key_char
                        {
                            query.push_str(ch);
                            *selected = 0;
                        }
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }
            OverlayMode::Layouts {
                query,
                layouts,
                selected,
                saving_name,
            } => {
                if let Some(name) = saving_name {
                    match key {
                        "backspace" => {
                            if cmd_clear {
                                name.clear();
                            } else {
                                name.pop();
                            }
                        }
                        "enter" => {
                            self.confirm_save_layout(cx);
                            cx.stop_propagation();
                            return;
                        }
                        _ => {
                            if !event.keystroke.modifiers.platform
                                && !event.keystroke.modifiers.control
                                && let Some(ref ch) = event.keystroke.key_char
                            {
                                name.push_str(ch);
                            }
                        }
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                let q = query.clone();
                let base_cwd = self
                    .tabs
                    .get(self.active_tab)
                    .and_then(|t| t.active_pane.read(cx).terminal.read(cx).cwd.clone());
                let items = crate::overlays_extra::combined_layouts(layouts, &q, base_cwd);
                match key {
                    "down" if !items.is_empty() => *selected = (*selected + 1) % items.len(),
                    "up" if !items.is_empty() => {
                        *selected = (*selected + items.len() - 1) % items.len()
                    }
                    "backspace" => {
                        if cmd_clear {
                            query.clear();
                        } else {
                            query.pop();
                        }
                        *selected = 0;
                    }
                    "enter" => {
                        if let Some((layout, _)) = items.get(*selected).cloned() {
                            self.launch_saved_layout(&layout, window, cx);
                        }
                        cx.stop_propagation();
                        return;
                    }
                    _ => {
                        if !event.keystroke.modifiers.platform
                            && !event.keystroke.modifiers.control
                            && let Some(ref ch) = event.keystroke.key_char
                        {
                            query.push_str(ch);
                            *selected = 0;
                        }
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }
            OverlayMode::InstantReplay { frames, index } => {
                match key {
                    "left" | "up" | "[" => {
                        *index = index.saturating_sub(1);
                    }
                    "right" | "down" | "]" if !frames.is_empty() => {
                        *index = (*index + 1).min(frames.len() - 1);
                    }
                    "enter" => {
                        self.overlay = None;
                        self.focus_active_pane(window, cx);
                    }
                    "c" => {
                        if let Some(frame) = frames.get(*index) {
                            let text = frame.join("\n").trim_end().to_string();
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                            self.show_toast("Copied replay frame".to_string(), cx);
                        }
                    }
                    _ => {}
                }
                cx.stop_propagation();
                cx.notify();
            }
            OverlayMode::ConfirmClose { target, .. } => {
                let target = *target;
                match key {
                    "enter" | "y" => {
                        self.overlay = None;
                        match target {
                            CloseTarget::Tab(idx) => self.perform_close_tab_at(idx, window, cx),
                            CloseTarget::ActivePane => self.perform_close_active_pane(window, cx),
                            CloseTarget::Window => self.close_window_with_session(window, cx),
                        }
                    }
                    "n" => {
                        self.overlay = None;
                        self.focus_active_pane(window, cx);
                    }
                    _ => {}
                }
                cx.stop_propagation();
                cx.notify();
            }
            OverlayMode::Settings(_) | OverlayMode::Onboarding(_) => {}
        }
    }

    fn render_tabbar(
        &self,
        bg: Hsla,
        fg: Hsla,
        accent: Hsla,
        waiting_count: usize,
        spinner_tick: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let bar_bg = bg.opacity(0.96);
        let agents = &cx.global::<AppState>().agents;

        let mut tabs_row = div()
            .id("tabs-scroll-row")
            .flex()
            .items_center()
            .gap_1()
            .min_w_0()
            .overflow_x_scroll();
        for (idx, tab) in self.tabs.iter().enumerate() {
            let active = idx == self.active_tab;
            let title = tab.title(&self.pane_processes, Some(agents), cx);
            let pane_count = tab.root.leaf_count();
            let agent_indicator = self
                .config
                .window
                .tab_show_agent_badge
                .then(|| tab.agent_state(agents, cx))
                .flatten()
                .map(|(_, state)| {
                    let dot_color = state_color(state);
                    if state == AgentState::Working {
                        div()
                            .text_xs()
                            .text_color(dot_color)
                            .child(SPINNER_FRAMES[spinner_tick % SPINNER_FRAMES.len()])
                            .into_any_element()
                    } else {
                        div()
                            .w(px(7.0))
                            .h(px(7.0))
                            .rounded_full()
                            .bg(dot_color)
                            .into_any_element()
                    }
                });

            let split_badge = (pane_count > 1).then(|| {
                div()
                    .px_1()
                    .rounded_sm()
                    .bg(accent.opacity(0.2))
                    .text_color(accent)
                    .text_xs()
                    .child(format!("◫{pane_count}"))
            });

            let dangerous =
                tab_is_dangerous(tab, &self.pane_processes, &self.config.danger_patterns, cx);
            let danger_color = delphin_term::hex(0xf38ba8);
            let danger_badge = dangerous.then(|| {
                div()
                    .px_1()
                    .rounded_sm()
                    .bg(danger_color.opacity(0.25))
                    .text_color(danger_color)
                    .text_xs()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("!")
            });

            let tab_index_badge = (self.config.window.tab_show_index && idx < 9).then(|| {
                div()
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(fg.opacity(if active { 0.52 } else { 0.34 }))
                    .child(format!("{}", idx + 1))
            });
            let show_close_btn = match self.config.window.tab_show_close_button {
                TabCloseMode::Always => true,
                TabCloseMode::Active => active,
                TabCloseMode::Hover => true,
            };
            let tab_style = self.config.window.tab_bar_style;
            let tab_el = div()
                .id(gpui::SharedString::from(format!("tab-{}", tab.id)))
                .flex_shrink_0()
                .max_w(px(210.0))
                .flex()
                .items_center()
                .gap_1p5()
                .px_2p5()
                .py_1()
                .cursor_pointer()
                .text_xs()
                .when(tab_style == TabBarStyle::Pills, |el| {
                    el.rounded_md()
                        .border_1()
                        .border_color(if dangerous {
                            danger_color.opacity(if active { 0.8 } else { 0.45 })
                        } else if active {
                            accent.opacity(0.45)
                        } else {
                            gpui::transparent_black()
                        })
                        .bg(if dangerous {
                            danger_color.opacity(if active { 0.2 } else { 0.1 })
                        } else if active {
                            fg.opacity(0.12)
                        } else {
                            fg.opacity(0.03)
                        })
                })
                .when(tab_style == TabBarStyle::Underline, |el| {
                    el.rounded_t_sm()
                        .border_b_2()
                        .border_color(if dangerous {
                            danger_color
                        } else if active {
                            accent
                        } else {
                            gpui::transparent_black()
                        })
                        .bg(if active {
                            fg.opacity(0.07)
                        } else {
                            gpui::transparent_black()
                        })
                })
                .when(tab_style == TabBarStyle::Minimal, |el| {
                    el.rounded_sm().bg(if dangerous {
                        danger_color.opacity(0.16)
                    } else if active {
                        accent.opacity(0.14)
                    } else {
                        gpui::transparent_black()
                    })
                })
                .hover(|s| s.bg(fg.opacity(0.15)).text_color(fg))
                .text_color(if dangerous {
                    danger_color
                } else if active {
                    fg
                } else {
                    fg.opacity(0.62)
                })
                .font_weight(if active {
                    gpui::FontWeight::MEDIUM
                } else {
                    gpui::FontWeight::NORMAL
                })
                .children(tab_index_badge)
                .children(agent_indicator)
                .children(danger_badge)
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(title),
                )
                .children(split_badge)
                .children(show_close_btn.then(|| {
                    let close_opacity = match self.config.window.tab_show_close_button {
                        TabCloseMode::Always => {
                            if active {
                                0.65
                            } else {
                                0.42
                            }
                        }
                        TabCloseMode::Active => 0.65,
                        TabCloseMode::Hover => {
                            if active {
                                0.5
                            } else {
                                0.2
                            }
                        }
                    };
                    div()
                        .id(gpui::SharedString::from(format!("tab-close-{}", tab.id)))
                        .flex_shrink_0()
                        .px_1()
                        .rounded_sm()
                        .text_color(fg.opacity(close_opacity))
                        .hover(|s| s.bg(fg.opacity(0.16)).text_color(fg))
                        .child("×")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            cx.stop_propagation();
                            ws.close_tab_at(idx, window, cx);
                        }))
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |ws, ev: &gpui::MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        ws.select_tab(idx, window, cx);
                        if ev.click_count == 2 {
                            ws.open_rename_tab(window, cx);
                        } else {
                            ws.begin_tab_drag(idx, ev.position, cx);
                        }
                    }),
                )
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |ws, _, window, cx| {
                        cx.stop_propagation();
                        ws.close_tab_at(idx, window, cx);
                    }),
                );

            tabs_row = tabs_row.child(tab_el.with_animation(
                gpui::SharedString::from(format!("tab-enter-{}", tab.id)),
                Animation::new(Duration::from_millis(120)).with_easing(ease_out_quint()),
                |el, delta| el.opacity(0.35 + 0.65 * delta),
            ));
        }

        let new_tab_btn = div()
            .id("new-tab-btn")
            .flex_shrink_0()
            .w(px(24.0))
            .h(px(22.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .text_xs()
            .text_color(fg.opacity(0.75))
            .bg(fg.opacity(0.06))
            .hover(|s| s.bg(fg.opacity(0.16)).text_color(fg))
            .child("+")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|ws, _, window, cx| {
                ws.open_tab_in_and_focus(None, None, window, cx);
            }));

        let drag_spacer = div()
            .id("titlebar-drag-spacer")
            .flex_1()
            .min_w(px(28.0))
            .h_full();

        let sidebar_label = if waiting_count > 0 {
            format!("◎ {waiting_count}")
        } else {
            "◎".to_string()
        };

        let icon_btn = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .flex_shrink_0()
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .text_xs()
                .text_color(fg.opacity(0.55))
                .hover(|s| s.bg(fg.opacity(0.12)).text_color(fg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(label)
        };

        let broadcast_badge = self.broadcast_input.then(|| {
            div()
                .id("broadcast-badge")
                .flex_shrink_0()
                .px_2()
                .py_0p5()
                .rounded_sm()
                .cursor_pointer()
                .bg(delphin_term::hex_alpha(0xf38ba8, 0.25))
                .border_1()
                .border_color(delphin_term::hex(0xf38ba8))
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(delphin_term::hex(0xf38ba8))
                .child("BROADCAST")
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|ws, _, _, cx| {
                    ws.broadcast_input = false;
                    cx.notify();
                }))
        });

        let zoomed_badge = self
            .tabs
            .get(self.active_tab)
            .is_some_and(|t| t.zoomed && t.root.leaf_count() > 1)
            .then(|| {
                div()
                    .id("zoomed-badge")
                    .flex_shrink_0()
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .cursor_pointer()
                    .bg(accent.opacity(0.22))
                    .border_1()
                    .border_color(accent)
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(accent)
                    .child("ZOOMED")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.toggle_zoom_pane(cx);
                    }))
            });

        let tabbar_h = self.config.window.tab_bar_height.clamp(28.0, 48.0);
        div()
            .id("workspace-titlebar")
            .flex()
            .flex_shrink_0()
            .items_center()
            .h(px(tabbar_h))
            .w_full()
            .pl(px(78.0))
            .pr_2()
            .gap_1()
            .bg(if self.tab_drop_highlight {
                accent.opacity(0.16)
            } else {
                bar_bg
            })
            .border_b_1()
            .border_color(if self.tab_drop_highlight {
                accent
            } else {
                fg.opacity(0.08)
            })
            .on_mouse_down(MouseButton::Left, |ev, window, _| {
                if ev.click_count == 2 {
                    window.zoom_window();
                } else {
                    window.start_window_move();
                }
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .overflow_hidden()
                    .child(tabs_row)
                    .child(new_tab_btn)
                    .child(drag_spacer),
            )
            .children(broadcast_badge)
            .children(zoomed_badge)
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_0p5()
                    .child(icon_btn("split-v-btn", "◫").on_click(cx.listener(
                        |ws, _, window, cx| {
                            ws.split_active(SplitAxis::Vertical, None, None, window, cx);
                        },
                    )))
                    .child(icon_btn("split-h-btn", "⬓").on_click(cx.listener(
                        |ws, _, window, cx| {
                            ws.split_active(SplitAxis::Horizontal, None, None, window, cx);
                        },
                    )))
                    .child(div().w(px(1.0)).h(px(14.0)).mx_1().bg(fg.opacity(0.10)))
                    .child(icon_btn("palette-btn", "⌘⇧P").on_click(cx.listener(
                        |ws, _, window, cx| {
                            ws.overlay = Some(OverlayMode::CommandPalette {
                                query: String::new(),
                                selected: 0,
                            });
                            window.focus(&ws.focus_handle, cx);
                            cx.notify();
                        },
                    )))
                    .child(
                        div()
                            .id("sidebar-toggle-btn")
                            .flex_shrink_0()
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .text_xs()
                            .text_color(if waiting_count > 0 {
                                state_color(AgentState::NeedsInput)
                            } else if self.sidebar_open {
                                accent
                            } else {
                                fg.opacity(0.58)
                            })
                            .bg(if self.sidebar_open {
                                accent.opacity(0.15)
                            } else {
                                gpui::transparent_black()
                            })
                            .hover(|s| s.bg(fg.opacity(0.12)).text_color(fg))
                            .child(sidebar_label)
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.focused_widget = None;
                                ws.set_sidebar_open(!ws.sidebar_open, window, cx);
                                cx.notify();
                            })),
                    )
                    .child(icon_btn("projects-btn", "⎇").on_click(cx.listener(
                        |ws, _, window, cx| {
                            ws.open_project_switcher(window, cx);
                        },
                    )))
                    .child(icon_btn("layouts-btn", "◫").on_click(cx.listener(
                        |ws, _, window, cx| {
                            ws.open_layouts_overlay(window, cx);
                        },
                    )))
                    .child(icon_btn("settings-btn", "⚙").on_click(cx.listener(
                        |ws, _, window, cx| {
                            ws.overlay = Some(OverlayMode::Settings(SettingsTab::default()));
                            window.focus(&ws.focus_handle, cx);
                            cx.notify();
                        },
                    ))),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_statusbar(
        &self,
        bg: Hsla,
        fg: Hsla,
        accent: Hsla,
        agy_snap: &delphin_agents::AgyUsageSnapshot,
        agy_quota: Option<&AgyQuotaSnapshot>,
        spinner_tick: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let border = fg.opacity(0.08);
        let (cwd_display, pane_count) = self
            .tabs
            .get(self.active_tab)
            .map(|tab| {
                let term = tab.active_pane.read(cx).terminal.read(cx);
                let raw_cwd = term.cwd.clone().unwrap_or_else(|| term.title.clone());
                (shorten_home(&raw_cwd), tab.root.leaf_count())
            })
            .unwrap_or_else(|| ("~".to_string(), 1));

        let left_label = match (
            self.config.window.statusbar_show_cwd,
            self.config.window.statusbar_show_pane_count && pane_count > 1,
        ) {
            (true, true) => format!("{cwd_display}  ·  {pane_count} panes"),
            (true, false) => cwd_display,
            (false, true) => format!("{pane_count} panes"),
            (false, false) => String::new(),
        };

        let is_light = fg.l < 0.5;
        let mut right_widgets = div()
            .flex()
            .flex_shrink_0()
            .max_w(gpui::relative(0.68))
            .overflow_hidden()
            .items_center()
            .gap_1p5();

        for w in self
            .config
            .widget
            .iter()
            .filter(|w| w.enabled && w.location.in_statusbar())
        {
            if w.kind == WidgetKind::AgyTokens {
                let now_secs = now_unix_secs();
                let active_agent = self.active_pane_agent_kind(cx);
                let display_usage = agy_snap.best_active(active_agent);
                let five_hour = agy_quota.and_then(|q| {
                    q.five_hour_for_model(agy_snap.active.as_ref().map(|u| u.model.as_str()))
                });

                let quota_el = if let Some(b) = five_hour {
                    let rem_pct = b.remaining_percent();
                    let rem_col = quota_remaining_color(b.remaining_fraction, is_light);
                    let reset_suffix = b
                        .time_until_reset(now_secs)
                        .map(|r| format!(" · {r}"))
                        .unwrap_or_default();
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(div().text_color(fg.opacity(0.6)).child("5h"))
                        .child(
                            div()
                                .w(px(34.0))
                                .h(px(5.0))
                                .rounded_full()
                                .bg(fg.opacity(0.15))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(b.remaining_fraction.max(0.02)))
                                        .bg(rem_col),
                                ),
                        )
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rem_col)
                                .child(format!("{rem_pct}% left{reset_suffix}")),
                        )
                        .into_any_element()
                } else {
                    let burn = display_usage
                        .map(|u| agy_snap.rolling_5h_for(u.agent))
                        .unwrap_or(agy_snap.rolling_5h_tokens);
                    div()
                        .text_color(fg.opacity(0.55))
                        .child(format!("5h {}", format_tokens(burn)))
                        .into_any_element()
                };

                if let Some(u) = display_usage {
                    let ratio = u.context_ratio();
                    let pct = (ratio * 100.0).round() as u32;
                    let bar_color = context_bar_color(ratio, is_light);
                    let run_icon = if u.is_running {
                        SPINNER_FRAMES[spinner_tick % SPINNER_FRAMES.len()]
                    } else {
                        "●"
                    };
                    let run_color = match (u.is_running, is_light) {
                        (true, true) => delphin_term::hex(0x1e66f5),
                        (true, false) => delphin_term::hex(0x89b4fa),
                        (false, true) => delphin_term::hex(0x40a02b),
                        (false, false) => delphin_term::hex(0xa6e3a1),
                    };
                    let cost_badge = u
                        .cost_usd
                        .filter(|&c| c > 0.0)
                        .map(|c| div().text_color(fg.opacity(0.65)).child(format!("${c:.2}")));
                    right_widgets = right_widgets.child(
                        div()
                            .id("statusbar-agy-pill")
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap_1p5()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .cursor_pointer()
                            .hover(|s| s.bg(fg.opacity(0.12)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.open_widget_from_statusbar("agy_tokens".into(), window, cx);
                            }))
                            .child(div().text_color(run_color).child(run_icon))
                            .child(
                                div()
                                    .text_color(accent)
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .child(u.agent.display_name()),
                            )
                            .child(
                                div()
                                    .max_w(px(130.0))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_color(fg.opacity(0.85))
                                    .child(u.model.clone()),
                            )
                            .child(
                                div()
                                    .w(px(44.0))
                                    .h(px(5.0))
                                    .rounded_full()
                                    .bg(fg.opacity(0.15))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(gpui::relative(ratio.max(0.02)))
                                            .bg(bar_color),
                                    ),
                            )
                            .child(div().text_color(bar_color).child(format!("{pct}%")))
                            .children(cost_badge)
                            .child(div().text_color(fg.opacity(0.28)).child("│"))
                            .child(quota_el),
                    );
                } else if five_hour.is_some() {
                    right_widgets = right_widgets.child(
                        div()
                            .id("statusbar-agy-pill")
                            .flex()
                            .flex_shrink_0()
                            .items_center()
                            .gap_1p5()
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .cursor_pointer()
                            .hover(|s| s.bg(fg.opacity(0.12)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.open_widget_from_statusbar("agy_tokens".into(), window, cx);
                            }))
                            .child(quota_el),
                    );
                }
                continue;
            }

            if let Some(val) = self.widgets.value_for(w) {
                let text_col = val.color.unwrap_or(fg.opacity(0.8));
                let bar = val.percent.map(|p| {
                    div()
                        .w(px(28.0))
                        .h(px(4.0))
                        .rounded_full()
                        .bg(fg.opacity(0.15))
                        .overflow_hidden()
                        .child(div().h_full().w(gpui::relative(p.max(0.03))).bg(text_col))
                });
                let w_id_click = w.id.clone();
                right_widgets = right_widgets.child(
                    div()
                        .id(gpui::SharedString::from(format!("sb-w-{}", w.id)))
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_1()
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .cursor_pointer()
                        .bg(
                            if self.sidebar_open
                                && self.focused_widget.as_deref() == Some(w.id.as_str())
                            {
                                accent.opacity(0.16)
                            } else {
                                gpui::transparent_black()
                            },
                        )
                        .hover(|s| s.bg(fg.opacity(0.10)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.open_widget_from_statusbar(w_id_click.clone(), window, cx);
                        }))
                        .children(
                            w.icon
                                .as_ref()
                                .filter(|s| !s.is_empty())
                                .map(|ic| div().text_color(text_col).child(ic.clone())),
                        )
                        .child(div().text_color(fg.opacity(0.68)).child(w.label.clone()))
                        .children(bar)
                        .child(div().text_color(text_col).child(val.text)),
                );
            }
        }

        let is_top = self.config.window.statusbar_position == BarPosition::Top;
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .h(px(if self.config.window.compact_chrome {
                21.0
            } else {
                26.0
            }))
            .w_full()
            .px_3()
            .gap_3()
            .bg(bg.opacity(0.96))
            .when(is_top, |el| el.border_b_1())
            .when(!is_top, |el| el.border_t_1())
            .border_color(border)
            .text_xs()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(fg.opacity(0.72))
                    .child(left_label),
            )
            .child(right_widgets)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_sidebar(
        &self,
        bg: Hsla,
        fg: Hsla,
        accent: Hsla,
        sessions: &[AgentSession],
        counts: (usize, usize, usize),
        agy_snap: &delphin_agents::AgyUsageSnapshot,
        agy_quota: Option<&AgyQuotaSnapshot>,
        agy_quota_loading: bool,
        spinner_tick: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_light = fg.l < 0.5;
        let border = fg.opacity(0.08);
        let card_bg = fg.opacity(0.04);
        let card_hover = fg.opacity(0.08);
        let muted = fg.opacity(0.66);
        let section_hdr = fg.opacity(0.68);
        let (working_cnt, waiting_cnt, done_cnt) = counts;

        let focused_agy = self.focused_widget.as_deref() == Some("agy_tokens");
        let show_agy_in_sidebar =
            focused_agy
                || self.config.widget.iter().any(|w| {
                    w.enabled && w.kind == WidgetKind::AgyTokens && w.location.in_sidebar()
                });

        let quota_card = (show_agy_in_sidebar
            && (agy_quota.is_some() || agy_quota_loading || focused_agy))
            .then(|| {
                let now_secs = now_unix_secs();
                let mut rows = div().flex().flex_col().gap_2();
                if let Some(q) = agy_quota {
                    for group in &q.groups {
                        let Some(ref b5) = group.five_hour else {
                            continue;
                        };
                        let rem_pct = b5.remaining_percent();
                        let rem_col = quota_remaining_color(b5.remaining_fraction, is_light);
                        let reset_label = match b5.time_until_reset(now_secs) {
                            Some(r) => format!("Resets in {r}"),
                            None => "Full capacity".to_string(),
                        };
                        let weekly_label = group.weekly.as_ref().map(|bw| {
                            let wp = bw.remaining_percent();
                            match bw.time_until_reset(now_secs) {
                                Some(r) => format!("Weekly {wp}% ({r})"),
                                None => format!("Weekly {wp}%"),
                            }
                        });

                        rows = rows.child(
                            div()
                                .p_2()
                                .rounded_lg()
                                .bg(card_bg)
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .flex()
                                        .justify_between()
                                        .items_center()
                                        .text_xs()
                                        .child(
                                            div()
                                                .text_color(fg.opacity(0.9))
                                                .font_weight(gpui::FontWeight::MEDIUM)
                                                .child(group.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(rem_col)
                                                .child(format!("{rem_pct}% left")),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(4.0))
                                        .rounded_full()
                                        .bg(fg.opacity(0.10))
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .h_full()
                                                .w(gpui::relative(b5.remaining_fraction.max(0.015)))
                                                .bg(rem_col),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .justify_between()
                                        .items_center()
                                        .text_xs()
                                        .text_color(muted)
                                        .child(reset_label)
                                        .children(weekly_label),
                                ),
                        );
                    }
                } else {
                    rows = rows.child(div().text_xs().text_color(muted).child(
                        if agy_quota_loading {
                            "Checking 5h subscription limit…"
                        } else {
                            "Usage unavailable — click ↻ to refresh"
                        },
                    ));
                }

                div()
                    .px_3()
                    .py_2p5()
                    .border_b_1()
                    .border_color(border)
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(section_hdr)
                                    .child("5H LIMIT"),
                            )
                            .child(
                                div()
                                    .id("refresh-agy-quota-btn")
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .text_xs()
                                    .text_color(muted)
                                    .hover(|s| s.bg(fg.opacity(0.12)).text_color(fg))
                                    .child(if agy_quota_loading { "…" } else { "↻" })
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        refresh_agy_quota_async(cx);
                                    })),
                            ),
                    )
                    .child(rows)
            });
        let selected_agent = self
            .sidebar_agent_tab
            .or_else(|| self.active_pane_agent_kind(cx))
            .filter(|a| matches!(a, AgentKind::Agy | AgentKind::Claude | AgentKind::Opencode));
        let selected_usage = if show_agy_in_sidebar {
            agy_snap.best_active(selected_agent)
        } else {
            None
        };
        let agy_card = selected_usage.map(|u| {
            let cur_agent = u.agent;
            let recent_list = agy_snap.recent_for(cur_agent);
            let roll_5h = agy_snap.rolling_5h_for(cur_agent);
            let roll_24h = agy_snap.rolling_24h_for(cur_agent);
            let ratio = u.context_ratio();
            let pct = ratio * 100.0;
            let bar_color = context_bar_color(ratio, is_light);
            let status_badge = if u.is_running {
                format!(
                    "{} RUNNING",
                    SPINNER_FRAMES[spinner_tick % SPINNER_FRAMES.len()]
                )
            } else {
                "IDLE".to_string()
            };

            let metric_box = |label: &'static str, value: String| {
                div()
                    .flex_1()
                    .p_1p5()
                    .rounded_sm()
                    .bg(fg.opacity(0.05))
                    .flex()
                    .flex_col()
                    .child(div().text_xs().text_color(muted).child(label))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .child(value),
                    )
            };

            let mut agent_switcher = div().flex().items_center().gap_1();
            for (kind, short_lbl) in [
                (AgentKind::Agy, "agy"),
                (AgentKind::Claude, "Claude"),
                (AgentKind::Opencode, "OpenCode"),
            ] {
                if agy_snap.active_for(kind).is_none()
                    && agy_snap.recent_for(kind).is_empty()
                    && cur_agent != kind
                {
                    continue;
                }
                let is_sel = cur_agent == kind;
                agent_switcher = agent_switcher.child(
                    div()
                        .id(gpui::SharedString::from(format!("side-ag-tab-{short_lbl}")))
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .cursor_pointer()
                        .text_xs()
                        .bg(if is_sel {
                            accent.opacity(0.24)
                        } else {
                            fg.opacity(0.05)
                        })
                        .hover(|s| s.bg(fg.opacity(0.12)))
                        .text_color(if is_sel { accent } else { muted })
                        .font_weight(if is_sel {
                            gpui::FontWeight::BOLD
                        } else {
                            gpui::FontWeight::NORMAL
                        })
                        .child(short_lbl)
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.sidebar_agent_tab = Some(kind);
                            cx.notify();
                        })),
                );
            }

            let mut recent_rows = div().flex().flex_col().gap_1().mt_2();
            if !recent_list.is_empty() {
                recent_rows = recent_rows.child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child(format!("Resume {} session", cur_agent.display_name())),
                        )
                        .child(
                            div()
                                .id("agy-continue-latest-btn")
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .cursor_pointer()
                                .bg(accent.opacity(0.2))
                                .hover(|s| s.bg(accent.opacity(0.32)))
                                .text_xs()
                                .text_color(accent)
                                .child("↻ Continue")
                                .on_click(cx.listener(move |ws, _, window, cx| {
                                    ws.launch_agent_resume(
                                        cur_agent, None, None, false, window, cx,
                                    );
                                })),
                        ),
                );
                for r in recent_list.iter().take(5) {
                    let conv_id = r.conversation_id.clone();
                    let r_cwd = r.cwd.clone();
                    let r_agent = r.agent;
                    let r_pct = (r.context_ratio() * 100.0).round() as u32;
                    let sub_info = if let Some(c) = r.cost_usd.filter(|&x| x > 0.0) {
                        format!("{r_pct}% ctx · ${c:.2}")
                    } else {
                        format!("{r_pct}% ctx · {} out", format_tokens(r.total_output))
                    };
                    recent_rows = recent_rows.child(
                        div()
                            .id(gpui::SharedString::from(format!(
                                "agy-res-{}",
                                r.conversation_id
                            )))
                            .px_1p5()
                            .py_1()
                            .rounded_sm()
                            .cursor_pointer()
                            .bg(fg.opacity(0.04))
                            .hover(|s| s.bg(fg.opacity(0.12)))
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.launch_agent_resume(
                                    r_agent,
                                    Some(&conv_id),
                                    r_cwd.as_deref(),
                                    false,
                                    window,
                                    cx,
                                );
                            }))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(fg.opacity(0.88))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(r.title.clone()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .text_xs()
                                    .text_color(muted)
                                    .child(sub_info)
                                    .child(format_ago(r.updated_unix_secs)),
                            ),
                    );
                }
            }

            let second_right = if let Some(cost) = u.cost_usd.filter(|&c| c > 0.0) {
                metric_box("Session Cost", format!("${cost:.2}"))
            } else {
                metric_box(
                    "Turns · 1m",
                    format!("{} · {}/m", u.turns, format_tokens(u.recent_tokens_1m)),
                )
            };

            let agy_compact_card = div()
                .id("side-agy-overview-card")
                .px_3()
                .py_2p5()
                .border_b_1()
                .border_color(border)
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(section_hdr)
                                .child("USAGE & CONTEXT"),
                        )
                        .child(
                            div()
                                .id("side-agy-details-btn")
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .cursor_pointer()
                                .text_xs()
                                .text_color(muted)
                                .hover(|s| s.bg(card_hover).text_color(fg))
                                .child("Details →")
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.focus_widget_in_sidebar("agy_tokens".into(), window, cx);
                                })),
                        ),
                )
                .child(
                    div()
                        .p_2p5()
                        .rounded_lg()
                        .bg(card_bg)
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .items_center()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(fg.opacity(0.92))
                                                .child(cur_agent.display_name()),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(muted)
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .child(u.model.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(if u.is_running { accent } else { muted })
                                        .child(if u.is_running {
                                            SPINNER_FRAMES[spinner_tick % SPINNER_FRAMES.len()]
                                        } else {
                                            "idle"
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(4.0))
                                .rounded_full()
                                .bg(fg.opacity(0.10))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(ratio.max(0.02)))
                                        .bg(bar_color),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .items_center()
                                .text_xs()
                                .text_color(muted)
                                .child(format!("{pct:.0}% ctx"))
                                .child(format!(
                                    "{:.0}% cache · 5h {}",
                                    u.cache_hit_percent(),
                                    format_tokens(roll_5h)
                                )),
                        ),
                );

            let agy_full_card = div()
                .p_3()
                .border_b_1()
                .border_color(border)
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .child(agent_switcher)
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(if u.is_running {
                                    accent.opacity(0.22)
                                } else {
                                    fg.opacity(0.08)
                                })
                                .text_xs()
                                .text_color(if u.is_running { accent } else { muted })
                                .child(status_badge),
                        ),
                )
                .child(div().text_xs().text_color(fg).child(u.model.clone()))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .text_xs()
                                .child(div().text_color(muted).child("Context Window"))
                                .child(div().text_color(bar_color).child(format!(
                                    "{} / {} ({pct:.1}%)",
                                    format_tokens(u.context_tokens),
                                    format_tokens(u.context_limit),
                                ))),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(6.0))
                                .rounded_full()
                                .bg(fg.opacity(0.12))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(ratio.max(0.02)))
                                        .bg(bar_color),
                                ),
                        )
                        .when(ratio >= 0.75, |el| {
                            el.child(
                                div()
                                    .text_xs()
                                    .text_color(bar_color)
                                    .child("Context high — consider /compact"),
                            )
                        }),
                )
                .child(
                    div()
                        .flex()
                        .gap_1p5()
                        .child(metric_box("Input (new)", format_tokens(u.total_input)))
                        .child(metric_box("Output", format_tokens(u.total_output))),
                )
                .child(
                    div()
                        .flex()
                        .gap_1p5()
                        .child(metric_box(
                            "Cache Hit",
                            format!(
                                "{:.0}% ({})",
                                u.cache_hit_percent(),
                                format_tokens(u.total_cache_read)
                            ),
                        ))
                        .child(second_right),
                )
                .child(
                    div()
                        .flex()
                        .gap_1p5()
                        .child(metric_box("5h Burn", format_tokens(roll_5h)))
                        .child(metric_box("24h Burn", format_tokens(roll_24h))),
                )
                .child(recent_rows);

            (agy_compact_card, agy_full_card)
        });
        let (agy_overview_card, agy_card) = match agy_card {
            Some((compact, full)) => (Some(compact), Some(full)),
            None => (None, None),
        };

        let mut list = div().flex().flex_col().gap_1p5().px_3().pb_3().flex_1();
        if sessions.is_empty() {
            list = list.child(
                div()
                    .px_2p5()
                    .py_2()
                    .rounded_lg()
                    .bg(card_bg)
                    .text_xs()
                    .text_color(muted)
                    .child("No active agents · ⌘⇧A to launch"),
            );
        } else {
            for sess in sessions {
                let pane_id = sess.pane_id.clone();
                let pane_id_compact = sess.pane_id.clone();
                let pane_id_stop = sess.pane_id.clone();
                let dot_color = state_color(sess.state);
                let cwd_short = sess
                    .cwd
                    .as_deref()
                    .and_then(|p| p.rsplit('/').next())
                    .unwrap_or("~");
                let elapsed = format_elapsed(sess.elapsed_secs());
                let show_compact = agy_snap
                    .active_for(sess.agent)
                    .is_some_and(|u| u.context_ratio() >= 0.70);
                let show_stop = matches!(sess.state, AgentState::Working | AgentState::NeedsInput);

                let tool_pill = sess.current_tool.as_ref().map(|tool| {
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(accent.opacity(0.16))
                        .text_xs()
                        .text_color(accent)
                        .child(format!("⚙ {tool}"))
                });

                list = list.child(
                    div()
                        .id(gpui::SharedString::from(format!("agent-row-{pane_id}")))
                        .px_2p5()
                        .py_2()
                        .rounded_lg()
                        .cursor_pointer()
                        .bg(card_bg)
                        .hover(|s| s.bg(card_hover))
                        .when(sess.state == AgentState::NeedsInput, |el| {
                            el.border_1().border_color(dot_color.opacity(0.55))
                        })
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .w(px(8.0))
                                                .h(px(8.0))
                                                .rounded_full()
                                                .bg(dot_color),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(fg)
                                                .child(sess.agent.display_name()),
                                        )
                                        .children(tool_pill),
                                )
                                .child(div().text_xs().text_color(fg.opacity(0.55)).child(elapsed)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(div().text_xs().text_color(fg.opacity(0.7)).child(format!(
                                    "{} • {}",
                                    sess.state.label(),
                                    cwd_short
                                )))
                                .child(
                                    div()
                                        .flex()
                                        .gap_1()
                                        .when(show_compact, |el| {
                                            el.child(
                                                div()
                                                    .id(gpui::SharedString::from(format!(
                                                        "ag-cmp-{pane_id_compact}"
                                                    )))
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(accent.opacity(0.18))
                                                    .hover(|s| s.bg(accent.opacity(0.3)))
                                                    .text_xs()
                                                    .text_color(accent)
                                                    .child("Compact")
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation()
                                                    })
                                                    .on_click(cx.listener(move |_, _, _, cx| {
                                                        cx.stop_propagation();
                                                        let pid = pane_id_compact.clone();
                                                        cx.defer(move |cx| {
                                                            send_to_pane_across_windows(
                                                                &pid,
                                                                b"/compact\r".to_vec(),
                                                                cx,
                                                            );
                                                        });
                                                    })),
                                            )
                                        })
                                        .when(show_stop, |el| {
                                            let danger = delphin_term::hex(0xf38ba8);
                                            el.child(
                                                div()
                                                    .id(gpui::SharedString::from(format!(
                                                        "ag-stop-{pane_id_stop}"
                                                    )))
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(danger.opacity(0.18))
                                                    .hover(|s| s.bg(danger.opacity(0.3)))
                                                    .text_xs()
                                                    .text_color(danger)
                                                    .child("Stop")
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation()
                                                    })
                                                    .on_click(cx.listener(move |_, _, _, cx| {
                                                        cx.stop_propagation();
                                                        let pid = pane_id_stop.clone();
                                                        cx.defer(move |cx| {
                                                            send_to_pane_across_windows(
                                                                &pid,
                                                                vec![0x03],
                                                                cx,
                                                            );
                                                        });
                                                    })),
                                            )
                                        }),
                                ),
                        )
                        .children(sess.last_message.as_ref().map(|m| {
                            div()
                                .text_xs()
                                .text_color(fg.opacity(0.55))
                                .child(m.clone())
                        }))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            let pid = pane_id.clone();
                            cx.defer(move |cx| {
                                focus_pane_across_windows(&pid, cx);
                            });
                        })),
                );
            }
        }

        if let Some(ref focused_id) = self.focused_widget {
            let detail_body: AnyElement = if focused_id == "agy_tokens" {
                if quota_card.is_some() || agy_card.is_some() {
                    div()
                        .flex()
                        .flex_col()
                        .children(quota_card)
                        .children(agy_card)
                        .into_any_element()
                } else {
                    div()
                        .p_3()
                        .text_xs()
                        .text_color(muted)
                        .child("No local Antigravity (agy) transcript found yet.")
                        .into_any_element()
                }
            } else if let Some(w) = self.config.widget.iter().find(|w| &w.id == focused_id) {
                self.render_widget_detail(w, fg, accent, cx)
            } else {
                div().into_any_element()
            };

            let sidebar_w = self.sidebar_width_px();
            let on_left = self.config.window.sidebar_position == SidebarPosition::Left;
            return div()
                .id("agent-sidebar-detail")
                .flex_shrink_0()
                .w(px(sidebar_w))
                .h_full()
                .min_h_0()
                .bg(bg.opacity(0.97))
                .when(on_left, |el| el.border_r_1())
                .when(!on_left, |el| el.border_l_1())
                .border_color(border)
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px_3()
                        .py_2()
                        .border_b_1()
                        .border_color(border)
                        .child(
                            div()
                                .id("sidebar-back-overview")
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .cursor_pointer()
                                .text_xs()
                                .text_color(accent)
                                .hover(|s| s.bg(fg.opacity(0.10)))
                                .child("← Overview")
                                .on_click(cx.listener(|ws, _, _, cx| {
                                    ws.focused_widget = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("sidebar-close-detail")
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .cursor_pointer()
                                .text_xs()
                                .text_color(muted)
                                .hover(|s| s.bg(fg.opacity(0.12)).text_color(fg))
                                .child("×")
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.focused_widget = None;
                                    ws.set_sidebar_open(false, window, cx);
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .id("sidebar-detail-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(detail_body),
                )
                .into_any_element();
        }

        let sidebar_widgets: Vec<AnyElement> = self
            .config
            .widget
            .iter()
            .filter(|w| w.enabled && w.kind != WidgetKind::AgyTokens && w.location.in_sidebar())
            .filter_map(|w| {
                let val = self.widgets.value_for(w)?;
                let col = val.color.unwrap_or(accent);
                let click_id = w.id.clone();
                let title_text = match w.icon.as_deref().filter(|s| !s.is_empty()) {
                    Some(ic) => format!("{ic} {}", w.label),
                    None => w.label.clone(),
                };

                let bar = val.percent.map(|p| {
                    let h = if w.display_mode == WidgetDisplayMode::Progress {
                        5.0
                    } else {
                        4.0
                    };
                    div()
                        .w_full()
                        .h(px(h))
                        .rounded_full()
                        .bg(fg.opacity(0.10))
                        .overflow_hidden()
                        .child(div().h_full().w(gpui::relative(p.max(0.02))).bg(col))
                });

                let is_custom = w.kind == WidgetKind::Command;
                let sparkline = match w.kind {
                    WidgetKind::Cpu if self.widgets.cpu_history.len() >= 2 => Some(
                        render_sparkline(&self.widgets.cpu_history, col, fg.opacity(0.1), 18.0),
                    ),
                    WidgetKind::Memory if self.widgets.mem_history.len() >= 2 => Some(
                        render_sparkline(&self.widgets.mem_history, col, fg.opacity(0.1), 18.0),
                    ),
                    _ => None,
                };
                let quick_actions = is_custom.then(|| {
                    let id_ref = w.id.clone();
                    let id_ed = w.id.clone();
                    div()
                        .flex()
                        .items_center()
                        .gap_0p5()
                        .child(
                            div()
                                .id(gpui::SharedString::from(format!("side-ref-{}", w.id)))
                                .px_1()
                                .rounded_sm()
                                .cursor_pointer()
                                .text_xs()
                                .text_color(muted)
                                .hover(|s| s.bg(fg.opacity(0.14)).text_color(fg))
                                .child("↻")
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |ws, _, _, cx| {
                                    cx.stop_propagation();
                                    ws.widgets.force_refresh_custom(&id_ref);
                                    let cwd = ws.tabs.get(ws.active_tab).and_then(|t| {
                                        t.active_pane.read(cx).terminal.read(cx).cwd.clone()
                                    });
                                    ws.widgets.tick(&ws.config.widget, cwd.as_deref(), false);
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id(gpui::SharedString::from(format!("side-edit-{}", w.id)))
                                .px_1()
                                .rounded_sm()
                                .cursor_pointer()
                                .text_xs()
                                .text_color(muted)
                                .hover(|s| s.bg(accent.opacity(0.2)).text_color(accent))
                                .child("✎")
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |ws, _, window, cx| {
                                    cx.stop_propagation();
                                    ws.overlay = Some(OverlayMode::Settings(SettingsTab::Widgets));
                                    ws.start_edit_widget(&id_ed, window, cx);
                                })),
                        )
                });

                let body = match w.display_mode {
                    WidgetDisplayMode::Chip => div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .text_xs()
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_color(muted)
                                .child(title_text),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(col)
                                        .child(val.text),
                                )
                                .children(quick_actions),
                        )
                        .into_any_element(),
                    WidgetDisplayMode::Log => {
                        let mut log_box = div()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .p_2()
                            .rounded_lg()
                            .bg(bg.opacity(0.45))
                            .border_1()
                            .border_color(fg.opacity(0.07))
                            .font_family(self.config.font.family.clone())
                            .text_xs()
                            .text_color(fg.opacity(0.88));
                        if val.lines.is_empty() {
                            log_box = log_box.child(val.text.clone());
                        } else {
                            for ln in val.lines.iter().take(10) {
                                log_box = log_box.child(
                                    div()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .child(ln.clone()),
                                );
                            }
                        }
                        div()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .items_center()
                                    .gap_2()
                                    .text_xs()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(col)
                                            .child(title_text),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_color(muted)
                                                    .child(format!("{}s", w.interval_secs)),
                                            )
                                            .children(quick_actions),
                                    ),
                            )
                            .child(log_box)
                            .into_any_element()
                    }
                    WidgetDisplayMode::Progress | WidgetDisplayMode::Card => div()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .flex()
                                .justify_between()
                                .items_center()
                                .gap_2()
                                .text_xs()
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_color(muted)
                                        .child(title_text),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            div()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .text_color(col)
                                                .child(val.text),
                                        )
                                        .children(quick_actions),
                                ),
                        )
                        .children(bar)
                        .children(sparkline)
                        .children(
                            val.detail
                                .map(|d| div().text_xs().text_color(muted).child(d)),
                        )
                        .into_any_element(),
                };

                Some(
                    div()
                        .id(gpui::SharedString::from(format!("side-w-{}", w.id)))
                        .px_3()
                        .py(if w.display_mode == WidgetDisplayMode::Chip {
                            px(7.0)
                        } else {
                            px(10.0)
                        })
                        .rounded_xl()
                        .border_1()
                        .border_color(fg.opacity(0.08))
                        .cursor_pointer()
                        .bg(card_bg)
                        .hover(|s| s.bg(card_hover).border_color(fg.opacity(0.14)))
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.focus_widget_in_sidebar(click_id.clone(), window, cx);
                        }))
                        .child(body)
                        .into_any_element(),
                )
            })
            .collect();

        let widgets_section = Some(
            div()
                .px_3()
                .py_2p5()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(section_hdr)
                                .child("WIDGETS"),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .id("new-panel-sidebar-btn")
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .bg(accent.opacity(0.15))
                                        .hover(|s| s.bg(accent.opacity(0.28)))
                                        .text_xs()
                                        .text_color(accent)
                                        .child("+ New")
                                        .on_click(cx.listener(|ws, _, window, cx| {
                                            ws.start_new_widget(window, cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .id("customize-widgets-btn")
                                        .px_1()
                                        .py_0p5()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(muted)
                                        .hover(|s| s.bg(card_hover).text_color(fg))
                                        .child("Edit")
                                        .on_click(cx.listener(|ws, _, window, cx| {
                                            ws.overlay =
                                                Some(OverlayMode::Settings(SettingsTab::Widgets));
                                            window.focus(&ws.focus_handle, cx);
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
                .when(sidebar_widgets.is_empty(), |el| {
                    el.child(
                        div()
                            .px_2p5()
                            .py_2()
                            .rounded_lg()
                            .bg(card_bg)
                            .text_xs()
                            .text_color(muted)
                            .child("Click + New to add a widget or log panel."),
                    )
                })
                .children(sidebar_widgets),
        );

        let summary_text = if sessions.is_empty() {
            String::new()
        } else {
            format!("{working_cnt} working · {waiting_cnt} waiting · {done_cnt} done")
        };
        let jump_btn = (waiting_cnt > 0).then(|| {
            let warn = state_color(AgentState::NeedsInput);
            div()
                .id("jump-waiting-agent-btn")
                .mx_3()
                .mb_2()
                .px_2p5()
                .py_1()
                .rounded_lg()
                .cursor_pointer()
                .bg(warn.opacity(0.16))
                .border_1()
                .border_color(warn.opacity(0.6))
                .hover(|s| s.bg(warn.opacity(0.26)))
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(warn)
                .child(format!("Jump to Waiting ({waiting_cnt}) · ⌘⇧J"))
                .on_click(cx.listener(|ws, _, _, cx| {
                    ws.jump_next_waiting_agent(cx);
                }))
        });

        let agents_header = div()
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .pt_3()
            .pb_2()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(section_hdr)
                            .child("AGENTS"),
                    )
                    .child(
                        div()
                            .id("launch-agent-sidebar")
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .cursor_pointer()
                            .bg(accent.opacity(0.15))
                            .hover(|s| s.bg(accent.opacity(0.28)))
                            .text_xs()
                            .text_color(accent)
                            .child("+ Launch")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.overlay = Some(OverlayMode::AgentLauncher {
                                    target: LaunchTarget::NewTab,
                                    selected: 0,
                                });
                                window.focus(&ws.focus_handle, cx);
                                cx.notify();
                            })),
                    ),
            )
            .when(!summary_text.is_empty(), |el| {
                el.child(div().text_xs().text_color(muted).child(summary_text))
            });

        let sidebar_w = self.sidebar_width_px();
        let on_left = self.config.window.sidebar_position == SidebarPosition::Left;
        div()
            .id("agent-sidebar-scroll")
            .flex_shrink_0()
            .w(px(sidebar_w))
            .h_full()
            .min_h_0()
            .overflow_y_scroll()
            .bg(bg.opacity(0.98))
            .when(on_left, |el| el.border_r_1())
            .when(!on_left, |el| el.border_l_1())
            .border_color(border)
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(agents_header)
            .children(jump_btn)
            .child(div().border_b_1().border_color(border).child(list))
            .children(quota_card)
            .children(agy_overview_card)
            .children(widgets_section)
            .with_animation(
                gpui::SharedString::from(format!("sidebar-anim-{}", self.sidebar_anim_gen)),
                Animation::new(Duration::from_millis(160)).with_easing(ease_out_quint()),
                move |el, delta| el.opacity(0.35 + 0.65 * delta),
            )
            .into_any_element()
    }

    fn render_widget_detail(
        &self,
        w: &WidgetConfig,
        fg: Hsla,
        accent: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = fg.opacity(0.58);

        let stat_box = |label: &'static str, value: String, color: Hsla| {
            div()
                .flex_1()
                .p_1p5()
                .rounded_sm()
                .bg(fg.opacity(0.05))
                .flex()
                .flex_col()
                .child(div().text_xs().text_color(muted).child(label))
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(color)
                        .child(value),
                )
        };

        let body: AnyElement = match w.kind {
            WidgetKind::Memory => {
                let m = &self.widgets.mem;
                let ratio = if m.total_gb > 0.0 {
                    (m.used_gb / m.total_gb).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let bar_col = crate::widgets::usage_color(ratio);
                let agy_label = if m.agy_procs > 0 {
                    format!("{:.0} MB ({}p)", m.agy_mb, m.agy_procs)
                } else {
                    "0 MB".to_string()
                };

                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .text_xs()
                            .child(div().text_color(muted).child("System RAM"))
                            .child(div().text_color(bar_col).child(format!(
                                "{:.1} / {:.0} GB ({:.0}%)",
                                m.used_gb,
                                m.total_gb,
                                ratio * 100.0
                            ))),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(7.0))
                            .rounded_full()
                            .bg(fg.opacity(0.14))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::relative(ratio.max(0.02)))
                                    .bg(bar_col),
                            ),
                    )
                    .children((self.widgets.mem_history.len() >= 2).then(|| {
                        render_sparkline(&self.widgets.mem_history, bar_col, fg.opacity(0.08), 28.0)
                    }))
                    .child(
                        div()
                            .flex()
                            .gap_1p5()
                            .child(stat_box(
                                "Delphin",
                                format!("{:.0} MB", m.delphin_mb),
                                accent,
                            ))
                            .child(stat_box(
                                "Antigravity (agy)",
                                agy_label,
                                delphin_term::hex(0xcba6f7),
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1p5()
                            .child(stat_box("Active", format!("{:.1} GB", m.active_gb), fg))
                            .child(stat_box("Wired", format!("{:.1} GB", m.wired_gb), fg)),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1p5()
                            .child(stat_box(
                                "Compressed",
                                format!("{:.1} GB", m.compressed_gb),
                                fg,
                            ))
                            .child(stat_box(
                                "Available",
                                format!("{:.1} GB", m.free_gb),
                                delphin_term::hex(0xa6e3a1),
                            )),
                    )
                    .into_any_element()
            }
            WidgetKind::Cpu => {
                let c = &self.widgets.cpu;
                let ratio = (c.total_percent / 100.0).clamp(0.0, 1.0);
                let bar_col = crate::widgets::usage_color(ratio);
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .text_xs()
                            .child(
                                div()
                                    .text_color(muted)
                                    .child(format!("CPU ({} cores)", c.cores)),
                            )
                            .child(
                                div()
                                    .text_color(bar_col)
                                    .child(format!("{:.1}%", c.total_percent)),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(7.0))
                            .rounded_full()
                            .bg(fg.opacity(0.14))
                            .overflow_hidden()
                            .child(
                                div()
                                    .h_full()
                                    .w(gpui::relative(ratio.max(0.02)))
                                    .bg(bar_col),
                            ),
                    )
                    .children((self.widgets.cpu_history.len() >= 2).then(|| {
                        render_sparkline(&self.widgets.cpu_history, bar_col, fg.opacity(0.08), 28.0)
                    }))
                    .child(
                        div()
                            .flex()
                            .gap_1p5()
                            .child(stat_box("User", format!("{:.1}%", c.user_percent), accent))
                            .child(stat_box(
                                "System",
                                format!("{:.1}%", c.system_percent),
                                delphin_term::hex(0xfab387),
                            ))
                            .child(stat_box(
                                "Idle",
                                format!("{:.1}%", c.idle_percent),
                                delphin_term::hex(0xa6e3a1),
                            )),
                    )
                    .child(div().text_xs().text_color(muted).child(format!(
                        "Load avg: {:.2} (1m) · {:.2} (5m) · {:.2} (15m)",
                        c.load_avg[0], c.load_avg[1], c.load_avg[2]
                    )))
                    .into_any_element()
            }
            WidgetKind::Git => {
                let branch = self
                    .widgets
                    .git_branch
                    .as_deref()
                    .unwrap_or("Not a git repo");
                let root = self.widgets.git_repo_root.as_deref().unwrap_or("—");
                div()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(stat_box(
                        "Branch",
                        branch.to_string(),
                        delphin_term::hex(0xcba6f7),
                    ))
                    .child(stat_box("Repository", root.to_string(), fg.opacity(0.85)))
                    .into_any_element()
            }
            WidgetKind::Clock => div()
                .flex()
                .flex_col()
                .gap_1()
                .child(stat_box("Local Time", self.widgets.clock_full.clone(), fg))
                .into_any_element(),
            WidgetKind::Command => {
                let val = self.widgets.value_for(w);
                let id_refresh = w.id.clone();
                let id_edit = w.id.clone();
                let id_del = w.id.clone();
                let cmd_str = w.command.as_deref().unwrap_or("—");
                let col = val.as_ref().and_then(|v| v.color).unwrap_or(accent);
                let multiline = val.as_ref().filter(|v| v.lines.len() > 1).map(|v| {
                    let mut box_el = div()
                        .p_2()
                        .rounded_sm()
                        .bg(fg.opacity(0.05))
                        .font_family(self.config.font.family.clone())
                        .text_xs()
                        .text_color(fg.opacity(0.9))
                        .flex()
                        .flex_col()
                        .gap_0p5();
                    for ln in v.lines.iter().take(12) {
                        box_el = box_el.child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .child(ln.clone()),
                        );
                    }
                    box_el
                });
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .when(multiline.is_none(), |el| {
                        el.child(stat_box(
                            "Output",
                            val.as_ref()
                                .map(|v| v.text.clone())
                                .unwrap_or_else(|| "Running…".into()),
                            col,
                        ))
                    })
                    .children(multiline)
                    .children(val.as_ref().and_then(|v| v.percent).map(|p| {
                        div()
                            .w_full()
                            .h(px(6.0))
                            .rounded_full()
                            .bg(fg.opacity(0.14))
                            .overflow_hidden()
                            .child(div().h_full().w(gpui::relative(p.max(0.02))).bg(col))
                    }))
                    .child(div().text_xs().text_color(muted).child(format!(
                        "{} · every {}s · {cmd_str}",
                        w.display_mode.as_str(),
                        w.interval_secs
                    )))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .id(gpui::SharedString::from(format!("w-refresh-{}", w.id)))
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .bg(fg.opacity(0.08))
                                    .hover(|s| s.bg(fg.opacity(0.16)))
                                    .text_xs()
                                    .text_color(fg)
                                    .child("↻ Refresh")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        ws.widgets.force_refresh_custom(&id_refresh);
                                        let cwd = ws.tabs.get(ws.active_tab).and_then(|t| {
                                            t.active_pane.read(cx).terminal.read(cx).cwd.clone()
                                        });
                                        ws.widgets.tick(&ws.config.widget, cwd.as_deref(), false);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id(gpui::SharedString::from(format!("w-edit-detail-{}", w.id)))
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .bg(accent.opacity(0.2))
                                    .hover(|s| s.bg(accent.opacity(0.32)))
                                    .text_xs()
                                    .text_color(accent)
                                    .child("✎ Edit")
                                    .on_click(cx.listener(move |ws, _, window, cx| {
                                        ws.overlay =
                                            Some(OverlayMode::Settings(SettingsTab::Widgets));
                                        ws.start_edit_widget(&id_edit, window, cx);
                                    })),
                            )
                            .child(
                                div()
                                    .id(gpui::SharedString::from(format!("w-del-detail-{}", w.id)))
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .bg(fg.opacity(0.06))
                                    .hover(|s| {
                                        s.bg(delphin_term::hex_alpha(0xf38ba8, 0.22))
                                            .text_color(delphin_term::hex(0xf38ba8))
                                    })
                                    .text_xs()
                                    .text_color(muted)
                                    .child("Remove")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        ws.focused_widget = None;
                                        ws.remove_widget(&id_del, cx);
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            WidgetKind::AgyTokens => div().into_any_element(),
        };

        div()
            .p_3()
            .border_b_1()
            .border_color(fg.opacity(0.08))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(fg.opacity(0.75))
                    .child(w.label.clone()),
            )
            .child(body)
            .into_any_element()
    }

    fn render_search_bar(
        &self,
        bg: Hsla,
        fg: Hsla,
        accent: Hsla,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let st = self.search.as_ref()?;
        let count_text = if st.query.is_empty() {
            String::new()
        } else if st.matches.is_empty() {
            "0/0".to_string()
        } else {
            format!("{}/{}", st.current + 1, st.matches.len())
        };

        Some(
            div()
                .id("floating-search-bar")
                .occlude()
                .absolute()
                .top(px(34.0))
                .right(px(12.0))
                .w(px(280.0))
                .max_w_full()
                .px_2p5()
                .py_1p5()
                .rounded_lg()
                .bg(bg.opacity(0.98))
                .border_1()
                .border_color(fg.opacity(0.14))
                .shadow_md()
                .flex()
                .items_center()
                .gap_1p5()
                .text_xs()
                .text_color(fg)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(div().text_color(accent).child("⌕"))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(if st.query.is_empty() {
                            fg.opacity(0.55)
                        } else {
                            fg
                        })
                        .child(if st.query.is_empty() {
                            "Find in scrollback…".to_string()
                        } else {
                            format!("{}▌", st.query)
                        }),
                )
                .child(div().text_color(fg.opacity(0.55)).child(count_text))
                .child(
                    div()
                        .id("search-prev")
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .cursor_pointer()
                        .bg(fg.opacity(0.05))
                        .hover(|s| s.bg(fg.opacity(0.14)))
                        .child("▲")
                        .on_click(cx.listener(|ws, _, _, cx| ws.step_search(-1, cx))),
                )
                .child(
                    div()
                        .id("search-next")
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .cursor_pointer()
                        .bg(fg.opacity(0.05))
                        .hover(|s| s.bg(fg.opacity(0.14)))
                        .child("▼")
                        .on_click(cx.listener(|ws, _, _, cx| ws.step_search(1, cx))),
                )
                .child(
                    div()
                        .id("search-close")
                        .px_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(|s| s.bg(fg.opacity(0.14)))
                        .child("×")
                        .on_click(cx.listener(|ws, _, window, cx| ws.close_search(window, cx))),
                )
                .with_animation(
                    "search-bar-enter",
                    Animation::new(Duration::from_millis(130)).with_easing(ease_out_quint()),
                    |el, delta| el.opacity(0.2 + 0.8 * delta).mt(px(-6.0 * (1.0 - delta))),
                )
                .into_any_element(),
        )
    }

    fn render_overlay(
        &self,
        bg: Hsla,
        fg: Hsla,
        accent: Hsla,
        agy_snap: &delphin_agents::AgyUsageSnapshot,
        viewport: gpui::Size<Pixels>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mode = self.overlay.as_ref()?;
        let border = fg.opacity(0.18);
        let vw = f32::from(viewport.width);
        let vh = f32::from(viewport.height);
        let max_w = |desired: f32| px(desired.min((vw - 32.0).max(280.0)));
        let max_h = |desired: f32| px(desired.min((vh - 90.0).max(200.0)));

        let modal: AnyElement = match mode {
            OverlayMode::CommandPalette { query, selected } => {
                let items = filter_commands(query);
                let mut rows = div()
                    .id("pal-rows-scroll")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .mt_2()
                    .max_h(max_h(340.0))
                    .overflow_y_scroll();
                if items.is_empty() {
                    rows = rows.child(
                        div()
                            .p_2()
                            .text_xs()
                            .text_color(fg.opacity(0.6))
                            .child("No matching commands"),
                    );
                } else {
                    for (i, item) in items.iter().enumerate() {
                        let is_sel = i == *selected;
                        let cmd = item.command;
                        let shortcut_text = item
                            .action_id
                            .map(|aid| {
                                let (raw, _) = active_keys_for(aid, &self.config.keybind);
                                format_display_shortcut(&raw)
                            })
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| item.fallback_shortcut.to_string());
                        rows = rows.child(
                            div()
                                .id(gpui::SharedString::from(format!("pal-{i}")))
                                .flex()
                                .justify_between()
                                .items_center()
                                .px_3()
                                .py_1()
                                .rounded_sm()
                                .cursor_pointer()
                                .bg(if is_sel {
                                    accent.opacity(0.25)
                                } else {
                                    gpui::transparent_black()
                                })
                                .text_xs()
                                .text_color(fg)
                                .child(item.title)
                                .child(div().text_color(fg.opacity(0.6)).child(shortcut_text))
                                .on_click(cx.listener(move |ws, _, window, cx| {
                                    ws.execute_palette_command(cmd, LaunchTarget::NewTab, window, cx);
                                })),
                        );
                    }
                }

                div()
                    .w(max_w(460.0))
                    .bg(bg.opacity(0.98))
                    .border_1()
                    .border_color(border)
                    .rounded_xl()
                    .shadow_lg()
                    .p_3()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .bg(fg.opacity(0.08))
                            .border_1()
                            .border_color(accent.opacity(0.45))
                            .text_sm()
                            .text_color(fg)
                            .child(div().text_color(accent).child("⌘"))
                            .child(if query.is_empty() {
                                "Type a command…".to_string()
                            } else {
                                format!("{query}▌")
                            }),
                    )
                    .child(rows)
                    .child(
                        div()
                            .mt_2()
                            .pt_2()
                            .border_t_1()
                            .border_color(fg.opacity(0.10))
                            .text_xs()
                            .text_color(fg.opacity(0.48))
                            .child("↑↓ Navigate · Enter Run · Esc Close"),
                    )
                    .into_any_element()
            }
            OverlayMode::AgentLauncher { target, selected } => {
                let tgt = *target;
                let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
                let ok_col = delphin_term::hex(0xa6e3a1);
                let mut rows = div().flex().flex_col().gap_1().mt_2();
                for (i, item) in AGENT_ITEMS.iter().enumerate() {
                    let is_sel = i == *selected;
                    let cmd = item.command;
                    let installed = is_agent_installed(&home, item.agent);
                    rows = rows.child(
                        div()
                            .id(gpui::SharedString::from(format!("agent-launch-{i}")))
                            .flex()
                            .justify_between()
                            .items_center()
                            .px_3()
                            .py_2()
                            .rounded_sm()
                            .cursor_pointer()
                            .bg(if is_sel {
                                accent.opacity(0.25)
                            } else {
                                fg.opacity(0.04)
                            })
                            .text_sm()
                            .text_color(fg)
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().w(px(7.0)).h(px(7.0)).rounded_full().bg(if installed {
                                        ok_col
                                    } else {
                                        fg.opacity(0.25)
                                    }))
                                    .child(item.title),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(fg.opacity(0.5))
                                            .child(item.badge),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(accent)
                                            .child(tgt.label()),
                                    ),
                            )
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.execute_palette_command(cmd, tgt, window, cx);
                            })),
                    );
                }

                let mut target_pills = div().flex().items_center().gap_1();
                for opt in [LaunchTarget::NewTab, LaunchTarget::SplitRight, LaunchTarget::SplitDown] {
                    let active = opt == tgt;
                    target_pills = target_pills.child(
                        div()
                            .id(gpui::SharedString::from(format!("al-tgt-{}", opt.label())))
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .cursor_pointer()
                            .text_xs()
                            .bg(if active { accent.opacity(0.28) } else { fg.opacity(0.06) })
                            .text_color(if active { fg } else { fg.opacity(0.6) })
                            .child(opt.label())
                            .on_click(cx.listener(move |ws, _, _, cx| {
                                if let Some(OverlayMode::AgentLauncher { target, .. }) = ws.overlay {
                                    ws.overlay = Some(OverlayMode::AgentLauncher {
                                        target: opt,
                                        selected: if let Some(OverlayMode::AgentLauncher { selected, .. }) =
                                            ws.overlay
                                        {
                                            selected
                                        } else {
                                            0
                                        },
                                    });
                                    let _ = target;
                                    cx.notify();
                                }
                            })),
                    );
                }

                div()
                    .w(max_w(460.0))
                    .bg(bg.opacity(0.97))
                    .border_1()
                    .border_color(border)
                    .rounded_lg()
                    .shadow_lg()
                    .p_4()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(fg)
                                    .child("Launch Coding Agent"),
                            )
                            .child(target_pills),
                    )
                    .child(rows)
                    .child(
                        div()
                            .mt_2()
                            .pt_2()
                            .border_t_1()
                            .border_color(fg.opacity(0.1))
                            .text_xs()
                            .text_color(fg.opacity(0.5))
                            .child("Tab: cycle target · Enter: launch · Esc: close"),
                    )
                    .into_any_element()
            }
            OverlayMode::AgyResume {
                query,
                split,
                selected,
            } => {
                let use_split = *split;
                let preferred_agent = self.active_pane_agent_kind(cx).unwrap_or(AgentKind::Agy);
                let mut combined: Vec<_> = agy_snap
                    .recent
                    .iter()
                    .chain(agy_snap.claude_recent.iter())
                    .chain(agy_snap.opencode_recent.iter())
                    .filter(|u| {
                        crate::palette::fuzzy_matches(query, &u.title)
                            || crate::palette::fuzzy_matches(query, &u.model)
                            || crate::palette::fuzzy_matches(query, u.agent.display_name())
                            || crate::palette::fuzzy_matches(query, &u.conversation_id)
                    })
                    .collect();
                combined.sort_by_key(|u| std::cmp::Reverse(u.updated_unix_secs));

                let mut rows = div().flex().flex_col().gap_1().mt_2();
                rows = rows.child(
                    div()
                        .id("agy-resume-continue")
                        .flex()
                        .justify_between()
                        .items_center()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(if *selected == 0 {
                            accent.opacity(0.26)
                        } else {
                            fg.opacity(0.05)
                        })
                        .hover(|s| s.bg(accent.opacity(0.22)))
                        .text_xs()
                        .text_color(fg)
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(format!(
                                    "↻ Continue Most Recent {} Session",
                                    preferred_agent.display_name()
                                )),
                        )
                        .child(
                            div()
                                .text_color(accent)
                                .child(if use_split { "split" } else { "new tab" }),
                        )
                        .on_click(cx.listener(move |ws, _, window, cx| {
                            ws.launch_agent_resume(preferred_agent, None, None, use_split, window, cx);
                        })),
                );

                for (idx, sess) in combined.iter().enumerate() {
                    let is_sel = *selected == idx + 1;
                    let conv_id = sess.conversation_id.clone();
                    let s_cwd = sess.cwd.clone();
                    let s_agent = sess.agent;
                    let pct = (sess.context_ratio() * 100.0).round() as u32;
                    let cost_txt = sess
                        .cost_usd
                        .filter(|&c| c > 0.0)
                        .map(|c| format!(" · ${c:.2}"))
                        .unwrap_or_default();
                    rows = rows.child(
                        div()
                            .id(gpui::SharedString::from(format!("agy-resume-row-{idx}")))
                            .flex()
                            .justify_between()
                            .items_center()
                            .gap_3()
                            .px_3()
                            .py_1p5()
                            .rounded_md()
                            .cursor_pointer()
                            .bg(if is_sel {
                                accent.opacity(0.24)
                            } else {
                                gpui::transparent_black()
                            })
                            .hover(|s| s.bg(fg.opacity(0.10)))
                            .text_xs()
                            .text_color(fg)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .px_1()
                                                    .rounded_sm()
                                                    .bg(accent.opacity(0.18))
                                                    .text_color(accent)
                                                    .text_xs()
                                                    .child(s_agent.display_name()),
                                            )
                                            .child(
                                                div()
                                                    .font_weight(gpui::FontWeight::MEDIUM)
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .child(sess.title.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_color(fg.opacity(0.55))
                                            .child(format!(
                                                "{} · {pct}% ctx{cost_txt}",
                                                sess.model
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(fg.opacity(0.55))
                                    .child(format_ago(sess.updated_unix_secs)),
                            )
                            .on_click(cx.listener(move |ws, _, window, cx| {
                                ws.launch_agent_resume(
                                    s_agent,
                                    Some(&conv_id),
                                    s_cwd.as_deref(),
                                    use_split,
                                    window,
                                    cx,
                                );
                            })),
                    );
                }

                div()
                    .id("agy-resume-modal")
                    .w(max_w(540.0))
                    .max_h(max_h(520.0))
                    .overflow_y_scroll()
                    .bg(bg.opacity(0.98))
                    .border_1()
                    .border_color(border)
                    .rounded_xl()
                    .shadow_lg()
                    .p_4()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .mb_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(fg)
                                    .child("Resume Agent Session (agy · Claude · OpenCode)"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(fg.opacity(0.55))
                                    .child("Tab: split/new tab · Enter: resume"),
                            ),
                    )
                    .child(
                        div()
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .bg(fg.opacity(0.08))
                            .text_xs()
                            .text_color(if query.is_empty() {
                                fg.opacity(0.45)
                            } else {
                                fg
                            })
                            .child(if query.is_empty() {
                                "Filter sessions by prompt or model…".to_string()
                            } else {
                                query.clone()
                            }),
                    )
                    .child(rows)
                    .into_any_element()
            }
            OverlayMode::PasteHistory { query, selected } => {
                let filtered: Vec<&String> = self
                    .paste_history
                    .iter()
                    .filter(|s| crate::palette::fuzzy_matches(query, s))
                    .collect();
                let mut rows = div()
                    .id("ph-rows-scroll")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .mt_2()
                    .max_h(max_h(340.0))
                    .overflow_y_scroll();
                if filtered.is_empty() {
                    rows = rows.child(
                        div()
                            .p_2()
                            .text_xs()
                            .text_color(fg.opacity(0.6))
                            .child("No paste history yet — paste something in a terminal first."),
                    );
                } else {
                    for (idx, item) in filtered.iter().enumerate() {
                        let is_sel = idx == *selected;
                        let text_clone = (*item).clone();
                        let preview: String = item.replace('\n', " ↵ ").chars().take(70).collect();
                        rows = rows.child(
                            div()
                                .id(gpui::SharedString::from(format!("ph-row-{idx}")))
                                .px_2p5()
                                .py_1p5()
                                .rounded_md()
                                .cursor_pointer()
                                .bg(if is_sel {
                                    accent.opacity(0.24)
                                } else {
                                    gpui::transparent_black()
                                })
                                .hover(|s| s.bg(fg.opacity(0.10)))
                                .text_xs()
                                .text_color(fg)
                                .child(preview)
                                .on_click(cx.listener(move |ws, _, window, cx| {
                                    ws.overlay = None;
                                    if let Some(tab) = ws.tabs.get(ws.active_tab) {
                                        let pane = tab.active_pane.clone();
                                        pane.update(cx, |v, cx| {
                                            v.terminal.update(cx, |t, cx| t.paste(&text_clone, cx));
                                        });
                                        let focus = pane.read(cx).focus_handle(cx);
                                        window.focus(&focus, cx);
                                    }
                                    cx.notify();
                                })),
                        );
                    }
                }
                div()
                    .id("paste-history-modal")
                    .w(max_w(500.0))
                    .bg(bg.opacity(0.98))
                    .border_1()
                    .border_color(border)
                    .rounded_xl()
                    .shadow_lg()
                    .p_4()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(fg)
                            .mb_2()
                            .child("Paste History (⌘⇧H)"),
                    )
                    .child(
                        div()
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .bg(fg.opacity(0.08))
                            .border_1()
                            .border_color(accent.opacity(0.45))
                            .text_xs()
                            .text_color(if query.is_empty() {
                                fg.opacity(0.45)
                            } else {
                                fg
                            })
                            .child(if query.is_empty() {
                                "Filter clipboard snippets…".to_string()
                            } else {
                                format!("{query}▌")
                            }),
                    )
                    .child(rows)
                    .into_any_element()
            }
            OverlayMode::Snippets { query, selected } => {
                let filtered: Vec<&delphin_config::SnippetConfig> = self
                    .config
                    .snippet
                    .iter()
                    .filter(|s| {
                        crate::palette::fuzzy_matches(query, &s.name)
                            || crate::palette::fuzzy_matches(query, &s.command)
                    })
                    .collect();
                let mut rows = div()
                    .id("snip-rows-scroll")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .mt_2()
                    .max_h(max_h(340.0))
                    .overflow_y_scroll();
                if filtered.is_empty() {
                    rows = rows.child(
                        div()
                            .p_2()
                            .text_xs()
                            .text_color(fg.opacity(0.6))
                            .child("No matching snippets. Add [[snippet]] entries in config.toml."),
                    );
                } else {
                    for (idx, snip) in filtered.iter().enumerate() {
                        let is_sel = idx == *selected;
                        let cmd_clone = snip.command.clone();
                        rows = rows.child(
                            div()
                                .id(gpui::SharedString::from(format!("snip-row-{idx}")))
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .px_2p5()
                                .py_1p5()
                                .rounded_md()
                                .cursor_pointer()
                                .bg(if is_sel {
                                    accent.opacity(0.24)
                                } else {
                                    gpui::transparent_black()
                                })
                                .hover(|s| s.bg(fg.opacity(0.10)))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(fg)
                                        .child(snip.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(fg.opacity(0.6))
                                        .child(snip.command.clone()),
                                )
                                .on_click(cx.listener(move |ws, _, window, cx| {
                                    ws.overlay = None;
                                    if let Some(tab) = ws.tabs.get(ws.active_tab) {
                                        let pane = tab.active_pane.clone();
                                        let mut bytes = cmd_clone.as_bytes().to_vec();
                                        if !bytes.windows(2).any(|w| w == b"{{") {
                                            bytes.push(b'\n');
                                        }
                                        pane.update(cx, |v, cx| {
                                            v.terminal.update(cx, |t, _| t.write_bytes(bytes));
                                        });
                                        let focus = pane.read(cx).focus_handle(cx);
                                        window.focus(&focus, cx);
                                    }
                                    cx.notify();
                                })),
                        );
                    }
                }
                div()
                    .id("snippets-modal")
                    .w(max_w(560.0))
                    .max_h(max_h(480.0))
                    .overflow_y_scroll()
                    .p_3()
                    .rounded_xl()
                    .bg(bg.opacity(0.98))
                    .border_1()
                    .border_color(fg.opacity(0.16))
                    .shadow_lg()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .pb_2()
                            .border_b_1()
                            .border_color(fg.opacity(0.12))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(fg)
                                    .child(if query.is_empty() {
                                        "Filter command snippets…".to_string()
                                    } else {
                                        query.clone()
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(fg.opacity(0.45))
                                    .child("↵ run • Esc close"),
                            ),
                    )
                    .child(rows)
                    .into_any_element()
            }
            OverlayMode::InstantReplay { frames, index } => {
                let total = frames.len();
                let cur = (*index).min(total.saturating_sub(1));
                let body = frames.get(cur).map(|f| f.join("\n")).unwrap_or_default();
                div()
                    .w(max_w(760.0))
                    .max_h(max_h(540.0))
                    .p_3()
                    .rounded_xl()
                    .bg(bg.opacity(0.98))
                    .border_1()
                    .border_color(accent.opacity(0.45))
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .pb_2()
                            .border_b_1()
                            .border_color(fg.opacity(0.12))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child(format!("Instant Replay · Frame {} / {}", cur + 1, total)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(fg.opacity(0.55))
                                    .child("←/→ scrub • c copy frame • Esc/↵ close"),
                            ),
                    )
                    .child(
                        div()
                            .id("replay-body")
                            .flex_1()
                            .overflow_y_scroll()
                            .p_2()
                            .rounded_md()
                            .bg(fg.opacity(0.04))
                            .text_xs()
                            .font_family(self.config.font.family.clone())
                            .text_color(fg)
                            .child(body),
                    )
                    .into_any_element()
            }
            OverlayMode::RenameTab { input } => div()
                .w(max_w(400.0))
                .bg(bg.opacity(0.98))
                .border_1()
                .border_color(border)
                .rounded_xl()
                .shadow_lg()
                .p_5()
                .flex()
                .flex_col()
                .gap_3()
                .text_color(fg)
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::BOLD)
                        .child("Rename Tab"),
                )
                .child(
                    div()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .bg(fg.opacity(0.08))
                        .border_1()
                        .border_color(accent.opacity(0.5))
                        .text_sm()
                        .child(if input.is_empty() {
                            "Leave empty for auto folder name…".to_string()
                        } else {
                            input.clone()
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(fg.opacity(0.55))
                        .child("Enter to save · Esc to cancel"),
                )
                .into_any_element(),
            OverlayMode::EmbedImage { input } => div()
                .w(max_w(460.0))
                .bg(bg.opacity(0.98))
                .border_1()
                .border_color(border)
                .rounded_xl()
                .shadow_lg()
                .p_5()
                .flex()
                .flex_col()
                .gap_3()
                .text_color(fg)
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::BOLD)
                        .child("Embed GIF / Image Inline"),
                )
                .child(
                    div()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .bg(fg.opacity(0.08))
                        .border_1()
                        .border_color(accent.opacity(0.5))
                        .text_sm()
                        .child(if input.is_empty() {
                            "Type or ⌘V a .gif / .png / .jpg / .webp path…".to_string()
                        } else {
                            input.clone()
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(fg.opacity(0.55))
                        .child("Tip: You can also Option+Drop any GIF/image onto a pane, or run `delphin-notify --img file.gif`"),
                )
                .into_any_element(),
            OverlayMode::ConfirmClose {
                target,
                running_procs,
            } => {
                let target = *target;
                let noun = match target {
                    CloseTarget::Tab(_) => "Tab",
                    CloseTarget::ActivePane => "Pane",
                    CloseTarget::Window => "Window",
                };
                let proc_list = running_procs.join(", ");
                let danger = delphin_term::hex(0xf38ba8);
                div()
                    .w(max_w(420.0))
                    .bg(bg.opacity(0.98))
                    .border_1()
                    .border_color(border)
                    .rounded_xl()
                    .shadow_lg()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .text_color(fg)
                    .child(
                        div()
                            .text_sm()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(format!("Close {noun}?")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(fg.opacity(0.75))
                            .child(format!(
                                "A process is still running in this {}: {}",
                                noun.to_ascii_lowercase(),
                                proc_list
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap_2()
                            .pt_1()
                            .child(
                                div()
                                    .id("confirm-close-cancel")
                                    .px_3()
                                    .py_1p5()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .bg(fg.opacity(0.08))
                                    .hover(|s| s.bg(fg.opacity(0.16)))
                                    .text_xs()
                                    .text_color(fg.opacity(0.85))
                                    .child("Cancel (Esc)")
                                    .on_click(cx.listener(|ws, _, window, cx| {
                                        ws.overlay = None;
                                        ws.focus_active_pane(window, cx);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id("confirm-close-confirm")
                                    .px_3()
                                    .py_1p5()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .bg(danger.opacity(0.22))
                                    .border_1()
                                    .border_color(danger.opacity(0.55))
                                    .hover(|s| s.bg(danger.opacity(0.35)))
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(danger)
                                    .child(format!("Close {noun} (Enter)"))
                                    .on_click(cx.listener(move |ws, _, window, cx| {
                                        ws.overlay = None;
                                        match target {
                                            CloseTarget::Tab(idx) => {
                                                ws.perform_close_tab_at(idx, window, cx)
                                            }
                                            CloseTarget::ActivePane => {
                                                ws.perform_close_active_pane(window, cx)
                                            }
                                            CloseTarget::Window => {
                                                ws.close_window_with_session(window, cx)
                                            }
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                    .into_any_element()
            }
            OverlayMode::ProjectSwitcher {
                query,
                projects,
                loading,
                selected,
            } => {
                let open_cwds: HashSet<PathBuf> = self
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
                crate::overlays_extra::render_project_switcher_modal(
                    query,
                    projects,
                    *loading,
                    *selected,
                    &open_cwds,
                    crate::overlays_extra::OverlayPaletteColors {
                        bg,
                        fg,
                        accent,
                        max_w: max_w(600.0),
                        max_h: max_h(500.0),
                    },
                    cx,
                )
            }
            OverlayMode::ShellHistory {
                query,
                entries,
                loading,
                selected,
            } => crate::overlays_extra::render_shell_history_modal(
                query,
                entries,
                *loading,
                *selected,
                crate::overlays_extra::OverlayPaletteColors {
                    bg,
                    fg,
                    accent,
                    max_w: max_w(640.0),
                    max_h: max_h(500.0),
                },
                cx,
            ),
            OverlayMode::Layouts {
                query,
                layouts,
                selected,
                saving_name,
            } => {
                let base_cwd = self
                    .tabs
                    .get(self.active_tab)
                    .and_then(|t| t.active_pane.read(cx).terminal.read(cx).cwd.clone());
                crate::overlays_extra::render_layouts_modal(
                    query,
                    layouts,
                    *selected,
                    saving_name.as_deref(),
                    base_cwd,
                    crate::overlays_extra::OverlayPaletteColors {
                        bg,
                        fg,
                        accent,
                        max_w: max_w(580.0),
                        max_h: max_h(500.0),
                    },
                    cx,
                )
            }
            OverlayMode::Settings(tab) => div()
                .w(max_w(820.0))
                .h(max_h(580.0))
                .overflow_hidden()
                .child(render_settings_panel(
                    SettingsPanelState {
                        active_tab: *tab,
                        effective_dark: self.effective_dark_mode(),
                        recording_keybind: self.recording_keybind.as_deref(),
                        widget_draft: self.widget_draft.as_ref(),
                        startup_draft: self.startup_draft.as_ref(),
                    },
                    &self.config,
                    SettingsColors { bg, fg, accent },
                    cx,
                ))
                .into_any_element(),
            OverlayMode::Onboarding(_) => div().into_any_element(),
        };

        Some(
            div()
                .id("overlay-backdrop")
                .occlude()
                .absolute()
                .inset_0()
                .bg(gpui::black().opacity(0.48))
                .flex()
                .items_start()
                .justify_center()
                .pt(px(52.0))
                .px_4()
                .pb_4()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|ws, _, window, cx| {
                        cx.stop_propagation();
                        ws.overlay = None;
                        ws.widget_draft = None;
                        ws.startup_draft = None;
                        ws.recording_keybind = None;
                        ws.focus_active_pane(window, cx);
                        cx.notify();
                    }),
                )
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("overlay-modal-wrap")
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(modal)
                        .with_animation(
                            "overlay-modal-enter",
                            Animation::new(Duration::from_millis(140))
                                .with_easing(ease_out_quint()),
                            |el, delta| el.opacity(0.2 + 0.8 * delta).mt(px(10.0 * (1.0 - delta))),
                        ),
                )
                .into_any_element(),
        )
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.window_bounds = window.bounds();
        for img in self.retired_bg_images.drain(..) {
            let _ = window.drop_image(img);
        }

        let desired_bg = if self.config.window.blur {
            WindowBackgroundAppearance::Blurred
        } else if self.config.window.opacity < 0.999 {
            WindowBackgroundAppearance::Transparent
        } else {
            WindowBackgroundAppearance::Opaque
        };
        if self.last_bg_appearance != Some(desired_bg) {
            window.set_background_appearance(desired_bg);
            self.last_bg_appearance = Some(desired_bg);
        }

        let palette = &self.cached_palette;
        let bg = palette.background;
        let fg = palette.foreground;
        let accent = self.cached_accent;

        let overlay_open = self.overlay.is_some();
        if overlay_open != self.last_overlay_open {
            self.last_overlay_open = overlay_open;
            for tab in &self.tabs {
                for leaf in tab.root.leaves() {
                    if leaf.read(cx).mouse_disabled != overlay_open {
                        leaf.update(cx, |view, cx| view.set_mouse_disabled(overlay_open, cx));
                    }
                }
            }
        }

        // Snapshot AppState once before any `cx.listener(...)` mutable borrows of `cx`.
        let need_sessions = self.sidebar_open;
        let (
            sessions,
            agent_map,
            counts,
            agy_snap,
            agy_quota,
            agy_quota_loading,
            spinner_tick,
            waiting_count,
        ) = {
            let app = cx.global::<AppState>();
            let raw_sessions = app.agents.sessions();
            let agent_map: HashMap<String, AgentSession> = raw_sessions
                .iter()
                .map(|s| (s.pane_id.clone(), (*s).clone()))
                .collect();
            let sessions: Vec<AgentSession> = if need_sessions {
                raw_sessions.into_iter().cloned().collect()
            } else {
                Vec::new()
            };
            let counts = app.agents.counts();
            let waiting_count = app.agents.waiting_count();
            let agy_snap = app.agy_usage.snapshot().clone();
            let agy_quota = app.agy_quota.clone();
            let agy_quota_loading = app.agy_quota_loading;
            let spinner_tick = app.spinner_tick;
            (
                sessions,
                agent_map,
                counts,
                agy_snap,
                agy_quota,
                agy_quota_loading,
                spinner_tick,
                waiting_count,
            )
        };

        let active_pane_tree = self.tabs.get(self.active_tab).map(|tab| {
            let is_split = tab.root.leaf_count() > 1;
            let show_headers = is_split && self.config.window.show_pane_headers;
            let chrome = PaneChrome {
                fg,
                accent,
                show_headers,
                is_split,
                inactive_dim: self.config.window.inactive_pane_dim,
                pane_gap: self.config.window.pane_gap,
                pane_corner_radius: self.config.window.pane_corner_radius,
                compact_chrome: self.config.window.compact_chrome,
                spinner_char: SPINNER_FRAMES[spinner_tick % SPINNER_FRAMES.len()],
            };
            if tab.zoomed && is_split {
                PaneNode::Leaf(tab.active_pane.clone()).render_tree(
                    &tab.active_pane,
                    chrome,
                    &agent_map,
                    Vec::new(),
                    cx,
                )
            } else {
                tab.root
                    .render_tree(&tab.active_pane, chrome, &agent_map, Vec::new(), cx)
            }
        });

        let bg_wallpaper = self.bg_image.as_ref().map(|b| {
            let idx = frame_index_at(
                &b.frame_delays_ms,
                b.total_duration_ms,
                b.started_at,
                Instant::now(),
            );
            div().absolute().inset_0().child(BackgroundImageElement {
                render_image: b.render_image.clone(),
                frame_index: idx,
                opacity: self
                    .config
                    .window
                    .background_image_opacity
                    .clamp(0.05, 0.95),
                bg_tint: bg,
            })
        });

        let resize_hud = self.resize_hud.as_ref().map(|label| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .px_3()
                        .py_1p5()
                        .rounded_lg()
                        .bg(bg.opacity(0.92))
                        .border_1()
                        .border_color(accent.opacity(0.6))
                        .shadow_lg()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .child(label.clone()),
                )
        });

        let tab_drag_pill = self
            .tab_drag
            .as_ref()
            .filter(|d| d.active && (d.detached_preview || d.drop_target_window.is_some()))
            .map(|d| {
                let label = if d.drop_target_window.is_some() {
                    format!("↙ Release to move '{}' into window", d.title)
                } else {
                    format!("↗ Release to open '{}' in new window", d.title)
                };
                div()
                    .absolute()
                    .top(d.current_pos.y + px(14.0))
                    .left(d.current_pos.x + px(10.0))
                    .px_2p5()
                    .py_1()
                    .rounded_md()
                    .bg(bg.opacity(0.96))
                    .border_1()
                    .border_color(accent)
                    .shadow_lg()
                    .text_xs()
                    .text_color(fg)
                    .child(label)
            });

        let toast_right =
            if self.sidebar_open && self.config.window.sidebar_position == SidebarPosition::Right {
                self.sidebar_width_px() + 16.0
            } else {
                16.0
            };
        let toast_bottom = if self.config.window.show_statusbar
            && self.config.window.statusbar_position == BarPosition::Bottom
        {
            34.0
        } else {
            16.0
        };
        let is_err_toast = self.config_error.is_some();
        let toast_accent = if is_err_toast {
            context_bar_color(1.0, fg.l < 0.5)
        } else {
            accent
        };
        let banner_text = self.config_error.clone().or_else(|| self.toast.clone());
        let floating_toast = banner_text.map(|msg| {
            div()
                .id("floating-toast-pill")
                .occlude()
                .absolute()
                .bottom(px(toast_bottom))
                .right(px(toast_right))
                .max_w(px(420.0))
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_1p5()
                .rounded_lg()
                .bg(bg.opacity(0.97))
                .border_1()
                .border_color(toast_accent.opacity(0.6))
                .shadow_lg()
                .text_xs()
                .text_color(fg)
                .child(div().flex_1().min_w_0().child(msg))
                .child(
                    div()
                        .id("dismiss-toast")
                        .flex_shrink_0()
                        .cursor_pointer()
                        .px_1()
                        .rounded_sm()
                        .hover(|s| s.bg(fg.opacity(0.14)))
                        .child("×")
                        .on_click(cx.listener(|ws, _, _, cx| {
                            ws.toast = None;
                            ws.config_error = None;
                            cx.notify();
                        })),
                )
                .with_animation(
                    gpui::SharedString::from(format!("toast-enter-{}", self.toast_gen)),
                    Animation::new(Duration::from_millis(150)).with_easing(ease_out_quint()),
                    |el, delta| el.opacity(0.1 + 0.9 * delta).mt(px(8.0 * (1.0 - delta))),
                )
        });

        let viewport = window.viewport_size();
        let show_tabbar = !(self.config.window.hide_tab_bar_when_single && self.tabs.len() <= 1);
        let tabbar = show_tabbar
            .then(|| self.render_tabbar(bg, fg, accent, waiting_count, spinner_tick, cx));
        let top_statusbar = (self.config.window.show_statusbar
            && self.config.window.statusbar_position == BarPosition::Top)
            .then(|| {
                self.render_statusbar(
                    bg,
                    fg,
                    accent,
                    &agy_snap,
                    agy_quota.as_deref(),
                    spinner_tick,
                    cx,
                )
            });
        let bottom_statusbar = (self.config.window.show_statusbar
            && self.config.window.statusbar_position == BarPosition::Bottom)
            .then(|| {
                self.render_statusbar(
                    bg,
                    fg,
                    accent,
                    &agy_snap,
                    agy_quota.as_deref(),
                    spinner_tick,
                    cx,
                )
            });
        let search_bar = self.render_search_bar(bg, fg, accent, cx);
        let overlay = self.render_overlay(bg, fg, accent, &agy_snap, viewport, cx);
        let sidebar = self.sidebar_open.then(|| {
            self.render_sidebar(
                bg,
                fg,
                accent,
                &sessions,
                counts,
                &agy_snap,
                agy_quota.as_deref(),
                agy_quota_loading,
                spinner_tick,
                cx,
            )
        });
        let (left_sidebar, right_sidebar) =
            if self.config.window.sidebar_position == SidebarPosition::Left {
                (sidebar, None)
            } else {
                (None, sidebar)
            };

        let recording = self.recording_keybind.is_some();

        let onboarding_screen = match &self.overlay {
            Some(OverlayMode::Onboarding(st)) => Some(crate::onboarding::render_onboarding_screen(
                st,
                &self.config,
                self.effective_dark_mode(),
                bg,
                fg,
                accent,
                cx,
            )),
            _ => None,
        };

        let root = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(bg.opacity(self.config.window.opacity))
            .key_context(if recording {
                "RecordingKeybind"
            } else {
                "Workspace"
            })
            .track_focus(&self.focus_handle)
            .on_mouse_move(cx.listener(Self::on_workspace_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_workspace_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_workspace_mouse_up))
            .on_key_down(cx.listener(Self::on_overlay_key_down));

        if let Some(screen) = onboarding_screen {
            return root.child(screen).into_any_element();
        }

        root.on_action(cx.listener(|ws, _: &NewTab, window, cx| {
            ws.open_tab_in_and_focus(None, None, window, cx);
        }))
        .on_action(cx.listener(|ws, _: &NewWindow, _, cx| {
            let cwd = ws.current_cwd(cx);
            cx.defer(move |cx| open_workspace_window(None, cwd, None, false, cx));
        }))
        .on_action(cx.listener(|ws, _: &DetachTabToNewWindow, window, cx| {
            ws.detach_tab_at_with_pos(ws.active_tab, None, window, cx);
        }))
        .on_action(cx.listener(|_, _: &MergeAllWindows, window, cx| {
            let wh = window.window_handle();
            cx.defer(move |cx| {
                if let Some(typed) = wh.downcast::<Workspace>() {
                    merge_all_windows_into(typed, cx);
                }
            });
        }))
        .on_action(cx.listener(|_, _: &MinimizeWindow, window, _| {
            window.minimize_window();
        }))
        .on_action(cx.listener(|_, _: &ToggleFullscreen, window, _| {
            window.toggle_fullscreen();
        }))
        .on_action(cx.listener(|ws, _: &CloseWindow, window, cx| {
            ws.request_close_window(window, cx);
        }))
        .on_action(cx.listener(|ws, _: &ClosePane, window, cx| ws.close_active_pane(window, cx)))
        .on_action(cx.listener(|ws, _: &NextTab, window, cx| {
            if !ws.tabs.is_empty() {
                let next = (ws.active_tab + 1) % ws.tabs.len();
                ws.select_tab(next, window, cx);
            }
        }))
        .on_action(cx.listener(|ws, _: &PrevTab, window, cx| {
            if !ws.tabs.is_empty() {
                let prev = (ws.active_tab + ws.tabs.len() - 1) % ws.tabs.len();
                ws.select_tab(prev, window, cx);
            }
        }))
        .on_action(cx.listener(|ws, _: &Tab1, w, cx| ws.select_tab(0, w, cx)))
        .on_action(cx.listener(|ws, _: &Tab2, w, cx| ws.select_tab(1, w, cx)))
        .on_action(cx.listener(|ws, _: &Tab3, w, cx| ws.select_tab(2, w, cx)))
        .on_action(cx.listener(|ws, _: &Tab4, w, cx| ws.select_tab(3, w, cx)))
        .on_action(cx.listener(|ws, _: &Tab5, w, cx| ws.select_tab(4, w, cx)))
        .on_action(cx.listener(|ws, _: &Tab6, w, cx| ws.select_tab(5, w, cx)))
        .on_action(cx.listener(|ws, _: &Tab7, w, cx| ws.select_tab(6, w, cx)))
        .on_action(cx.listener(|ws, _: &Tab8, w, cx| ws.select_tab(7, w, cx)))
        .on_action(cx.listener(|ws, _: &Tab9, w, cx| {
            if !ws.tabs.is_empty() {
                let target = 8.min(ws.tabs.len() - 1);
                ws.select_tab(target, w, cx);
            }
        }))
        .on_action(cx.listener(|ws, _: &SplitVertical, w, cx| {
            ws.split_active(SplitAxis::Vertical, None, None, w, cx);
        }))
        .on_action(cx.listener(|ws, _: &SplitHorizontal, w, cx| {
            ws.split_active(SplitAxis::Horizontal, None, None, w, cx);
        }))
        .on_action(cx.listener(|ws, _: &EqualizeSplits, _, cx| {
            ws.equalize_splits(cx);
        }))
        .on_action(
            cx.listener(|ws, _: &FocusLeft, w, cx| ws.focus_direction(FocusDir::Left, w, cx)),
        )
        .on_action(
            cx.listener(|ws, _: &FocusRight, w, cx| ws.focus_direction(FocusDir::Right, w, cx)),
        )
        .on_action(cx.listener(|ws, _: &FocusUp, w, cx| ws.focus_direction(FocusDir::Up, w, cx)))
        .on_action(
            cx.listener(|ws, _: &FocusDown, w, cx| ws.focus_direction(FocusDir::Down, w, cx)),
        )
        .on_action(cx.listener(|ws, _: &ResizePaneLeft, _, cx| {
            ws.resize_active_pane(SplitAxis::Vertical, -0.05, cx);
        }))
        .on_action(cx.listener(|ws, _: &ResizePaneRight, _, cx| {
            ws.resize_active_pane(SplitAxis::Vertical, 0.05, cx);
        }))
        .on_action(cx.listener(|ws, _: &ResizePaneUp, _, cx| {
            ws.resize_active_pane(SplitAxis::Horizontal, -0.05, cx);
        }))
        .on_action(cx.listener(|ws, _: &ResizePaneDown, _, cx| {
            ws.resize_active_pane(SplitAxis::Horizontal, 0.05, cx);
        }))
        .on_action(cx.listener(|ws, _: &Copy, _, cx| {
            if ws.overlay.is_none()
                && ws.search.is_none()
                && let Some(tab) = ws.tabs.get(ws.active_tab)
            {
                tab.active_pane.update(cx, |v, cx| v.copy(cx));
            }
        }))
        .on_action(cx.listener(|ws, _: &Paste, _, cx| {
            if let Some(item) = cx.read_from_clipboard()
                && let Some(text) = item.text()
                && ws.paste_into_active_overlay(&text, cx)
            {
                return;
            }
            if ws.overlay.is_none()
                && ws.search.is_none()
                && let Some(tab) = ws.tabs.get(ws.active_tab)
            {
                tab.active_pane.update(cx, |v, cx| v.paste(cx));
            }
        }))
        .on_action(cx.listener(|ws, _: &SelectAll, _, cx| {
            if ws.overlay.is_none()
                && ws.search.is_none()
                && let Some(tab) = ws.tabs.get(ws.active_tab)
            {
                tab.active_pane.update(cx, |v, cx| v.select_all(cx));
            }
        }))
        .on_action(cx.listener(|ws, _: &ToggleSidebar, w, cx| {
            let next = !ws.sidebar_open;
            ws.set_sidebar_open(next, w, cx);
            cx.notify();
        }))
        .on_action(cx.listener(|ws, _: &TogglePalette, w, cx| {
            if matches!(ws.overlay, Some(OverlayMode::CommandPalette { .. })) {
                ws.overlay = None;
                ws.focus_active_pane(w, cx);
            } else {
                ws.overlay = Some(OverlayMode::CommandPalette {
                    query: String::new(),
                    selected: 0,
                });
                w.focus(&ws.focus_handle, cx);
            }
            cx.notify();
        }))
        .on_action(cx.listener(|ws, _: &ToggleAgentLauncher, w, cx| {
            if matches!(ws.overlay, Some(OverlayMode::AgentLauncher { .. })) {
                ws.overlay = None;
                ws.focus_active_pane(w, cx);
            } else {
                ws.overlay = Some(OverlayMode::AgentLauncher {
                    target: LaunchTarget::NewTab,
                    selected: 0,
                });
                w.focus(&ws.focus_handle, cx);
            }
            cx.notify();
        }))
        .on_action(cx.listener(|ws, _: &ResumeAgySession, w, cx| {
            if matches!(ws.overlay, Some(OverlayMode::AgyResume { .. })) {
                ws.overlay = None;
                ws.focus_active_pane(w, cx);
            } else {
                {
                    let tracker = &mut cx.global_mut::<AppState>().agy_usage;
                    tracker.invalidate_throttle();
                    tracker.refresh(None);
                }
                ws.overlay = Some(OverlayMode::AgyResume {
                    query: String::new(),
                    split: false,
                    selected: 0,
                });
                w.focus(&ws.focus_handle, cx);
            }
            cx.notify();
        }))
        .on_action(cx.listener(|ws, _: &JumpNextWaitingAgent, _, cx| {
            ws.jump_next_waiting_agent(cx);
        }))
        .on_action(cx.listener(|ws, _: &OpenSettings, w, cx| {
            if matches!(ws.overlay, Some(OverlayMode::Settings(_))) {
                ws.overlay = None;
                ws.recording_keybind = None;
                ws.focus_active_pane(w, cx);
            } else {
                ws.overlay = Some(OverlayMode::Settings(SettingsTab::default()));
                w.focus(&ws.focus_handle, cx);
            }
            cx.notify();
        }))
        .on_action(cx.listener(|ws, _: &InstallHooks, _, cx| ws.run_install_hooks(cx)))
        .on_action(cx.listener(|ws, _: &RemoveHooks, _, cx| ws.run_remove_hooks(cx)))
        .on_action(cx.listener(|ws, _: &ToggleQuickTerminal, _, cx| ws.toggle_quick_terminal(cx)))
        .on_action(cx.listener(|ws, _: &Find, w, cx| ws.open_search(w, cx)))
        .on_action(cx.listener(|ws, _: &ClearScrollback, _, cx| ws.clear_active_scrollback(cx)))
        .on_action(cx.listener(|ws, _: &ZoomIn, _, cx| ws.adjust_zoom(1.0, cx)))
        .on_action(cx.listener(|ws, _: &ZoomOut, _, cx| ws.adjust_zoom(-1.0, cx)))
        .on_action(cx.listener(|ws, _: &ZoomReset, _, cx| ws.reset_zoom(cx)))
        .on_action(cx.listener(|ws, _: &ToggleBroadcast, _, cx| {
            ws.broadcast_input = !ws.broadcast_input;
            cx.notify();
        }))
        .on_action(cx.listener(|ws, _: &ToggleZoomPane, _, cx| ws.toggle_zoom_pane(cx)))
        .on_action(cx.listener(|ws, _: &CopyLastOutput, _, cx| ws.copy_last_command_output(cx)))
        .on_action(cx.listener(|ws, _: &SendOutputToAgy, w, cx| ws.send_last_output_to_agy(w, cx)))
        .on_action(cx.listener(|ws, _: &OpenSnippets, w, cx| {
            if matches!(ws.overlay, Some(OverlayMode::Snippets { .. })) {
                ws.overlay = None;
                ws.focus_active_pane(w, cx);
            } else {
                ws.overlay = Some(OverlayMode::Snippets {
                    query: String::new(),
                    selected: 0,
                });
                w.focus(&ws.focus_handle, cx);
            }
            cx.notify();
        }))
        .on_action(cx.listener(|ws, _: &OpenProjectSwitcher, w, cx| {
            ws.open_project_switcher(w, cx);
        }))
        .on_action(cx.listener(|ws, _: &OpenShellHistory, w, cx| {
            ws.open_shell_history(w, cx);
        }))
        .on_action(cx.listener(|ws, _: &OpenLayouts, w, cx| {
            ws.open_layouts_overlay(w, cx);
        }))
        .on_action(cx.listener(|ws, _: &ToggleZenMode, w, cx| {
            ws.toggle_zen_mode(w, cx);
        }))
        .on_action(cx.listener(|ws, _: &SaveSession, w, cx| {
            ws.save_session_to_disk(Some(w), cx);
            ws.show_toast("Workspace session saved".to_string(), cx);
        }))
        .on_action(cx.listener(|ws, _: &RestoreSession, w, cx| {
            if ws.restore_session_from_disk(w, cx) {
                ws.show_toast("Restored workspace session".to_string(), cx);
            } else {
                ws.show_toast("No saved workspace session found".to_string(), cx);
            }
        }))
        .on_action(cx.listener(|ws, _: &ToggleReplay, w, cx| ws.open_instant_replay(w, cx)))
        .on_action(cx.listener(|ws, _: &RenameTab, w, cx| ws.open_rename_tab(w, cx)))
        .on_action(cx.listener(|ws, _: &ReopenClosedTab, w, cx| ws.reopen_closed_tab(w, cx)))
        .on_action(cx.listener(|ws, _: &EmbedImage, w, cx| {
            ws.overlay = Some(OverlayMode::EmbedImage {
                input: String::new(),
            });
            w.focus(&ws.focus_handle, cx);
            cx.notify();
        }))
        .on_action(cx.listener(|ws, _: &PasteHistory, w, cx| {
            if matches!(ws.overlay, Some(OverlayMode::PasteHistory { .. })) {
                ws.overlay = None;
                ws.focus_active_pane(w, cx);
            } else {
                ws.overlay = Some(OverlayMode::PasteHistory {
                    query: String::new(),
                    selected: 0,
                });
                w.focus(&ws.focus_handle, cx);
            }
            cx.notify();
        }))
        .on_action(cx.listener(|ws, _: &SetMark, _, cx| {
            if let Some(tab) = ws.tabs.get(ws.active_tab) {
                let term = tab.active_pane.read(cx).terminal.clone();
                term.update(cx, |t, cx| t.add_mark(cx));
            }
        }))
        .on_action(cx.listener(|ws, _: &PrevMark, _, cx| {
            if let Some(tab) = ws.tabs.get(ws.active_tab) {
                let term = tab.active_pane.read(cx).terminal.clone();
                term.update(cx, |t, cx| t.jump_mark(-1, cx));
            }
        }))
        .on_action(cx.listener(|ws, _: &NextMark, _, cx| {
            if let Some(tab) = ws.tabs.get(ws.active_tab) {
                let term = tab.active_pane.read(cx).terminal.clone();
                term.update(cx, |t, cx| t.jump_mark(1, cx));
            }
        }))
        .on_action(cx.listener(|ws, _: &Quit, w, cx| {
            ws.save_session_to_disk(Some(w), cx);
            cx.quit();
        }))
        .children(tabbar)
        .children(top_statusbar)
        .child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .w_full()
                .overflow_hidden()
                .children(left_sidebar)
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .h_full()
                        .overflow_hidden()
                        .children(bg_wallpaper)
                        .children(active_pane_tree)
                        .children(search_bar)
                        .children(resize_hud),
                )
                .children(right_sidebar),
        )
        .children(bottom_statusbar)
        .children(floating_toast)
        .children(tab_drag_pill)
        .children(overlay)
        .into_any_element()
    }
}

fn expand_tilde(path: &str) -> String {
    if let Some(rest) = path.strip_prefix("~/") {
        let home = std::env::var("HOME").unwrap_or_default();
        return format!("{home}/{rest}");
    }
    path.to_string()
}

fn resolve_theme(cfg: &Config, system_dark: bool) -> Theme {
    let use_dark = match cfg.window.appearance {
        AppearanceMode::Auto => system_dark,
        AppearanceMode::Dark => true,
        AppearanceMode::Light => false,
    };
    let name = if use_dark {
        &cfg.theme
    } else {
        &cfg.theme_light
    };
    load_theme(name, &default_config_dir()).unwrap_or_default()
}

fn theme_to_palette(theme: &Theme) -> TerminalPalette {
    let mut palette = TerminalPalette::default();
    if let Some(c) = parse_hex_color(&theme.foreground) {
        palette.foreground = c;
    }
    if let Some(c) = parse_hex_color(&theme.background) {
        palette.background = c;
    }
    if let Some(c) = parse_hex_color(&theme.cursor) {
        palette.cursor = c;
    }
    if let Some(c) = parse_hex_color(&theme.selection) {
        palette.selection = c;
    }
    for (i, hex_str) in theme.ansi.iter().enumerate() {
        if let Some(c) = parse_hex_color(hex_str) {
            palette.ansi[i] = c;
        }
    }
    palette
}

fn shorten_home(path: &str) -> String {
    if let Some(home) = cached_home()
        && let Some(rest) = path.strip_prefix(home)
    {
        return if rest.is_empty() {
            "~".to_string()
        } else {
            format!("~{rest}")
        };
    }
    path.to_string()
}

fn context_bar_color(ratio: f32, is_light: bool) -> Hsla {
    if is_light {
        if ratio >= 0.80 {
            delphin_term::hex(0xd20f39)
        } else if ratio >= 0.60 {
            delphin_term::hex(0xdf8e1d)
        } else {
            delphin_term::hex(0x40a02b)
        }
    } else if ratio >= 0.80 {
        delphin_term::hex(0xf38ba8)
    } else if ratio >= 0.60 {
        delphin_term::hex(0xfab387)
    } else {
        delphin_term::hex(0xa6e3a1)
    }
}

fn quota_remaining_color(remaining: f32, is_light: bool) -> Hsla {
    if is_light {
        if remaining <= 0.15 {
            delphin_term::hex(0xd20f39)
        } else if remaining <= 0.40 {
            delphin_term::hex(0xdf8e1d)
        } else {
            delphin_term::hex(0x40a02b)
        }
    } else if remaining <= 0.15 {
        delphin_term::hex(0xf38ba8)
    } else if remaining <= 0.40 {
        delphin_term::hex(0xfab387)
    } else {
        delphin_term::hex(0xa6e3a1)
    }
}

fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Compact 20-bar sparkline mini-chart for live CPU & Memory panels (zero allocations).
fn render_sparkline(
    samples: &std::collections::VecDeque<f32>,
    color: Hsla,
    track_bg: Hsla,
    height_px: f32,
) -> AnyElement {
    let mut row = div()
        .w_full()
        .h(px(height_px))
        .px_1()
        .py(px(2.0))
        .rounded_sm()
        .bg(track_bg)
        .flex()
        .items_end()
        .gap(px(2.0));
    let count = samples.len().max(1);
    for (idx, &v) in samples.iter().enumerate() {
        let clamped = v.clamp(0.06, 1.0);
        let alpha = 0.4 + 0.6 * ((idx + 1) as f32 / count as f32);
        row = row.child(
            div()
                .flex_1()
                .h(gpui::relative(clamped))
                .rounded_t_sm()
                .bg(color.opacity(alpha)),
        );
    }
    row.into_any_element()
}

fn state_color(state: AgentState) -> Hsla {
    match state {
        AgentState::Detected => delphin_term::hex(0x94e2d5),
        AgentState::Working => delphin_term::hex(0x89b4fa),
        AgentState::NeedsInput => delphin_term::hex(0xfab387),
        AgentState::Done => delphin_term::hex(0xa6e3a1),
    }
}

fn format_elapsed(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m {}s", secs / 60, secs % 60)
    } else {
        format!("{}h {}m", secs / 3600, (secs % 3600) / 60)
    }
}

fn format_ago(updated_unix_secs: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let diff = now.saturating_sub(updated_unix_secs);
    if diff < 60 {
        "just now".to_string()
    } else if diff < 3600 {
        format!("{}m ago", diff / 60)
    } else if diff < 86_400 {
        format!("{}h ago", diff / 3600)
    } else {
        format!("{}d ago", diff / 86_400)
    }
}

/// Single-quote `raw` so it is literal in both POSIX shells (sh/bash/zsh) and fish.
/// Fish treats `\` as an escape inside `'...'`, so both `'` and `\` are moved outside quotes.
pub(crate) fn shell_quote(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('\'');
    for ch in raw.chars() {
        match ch {
            '\'' => out.push_str("'\\''"),
            '\\' => out.push_str("'\\\\'"),
            _ => out.push(ch),
        }
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    use super::shell_quote;

    #[test]
    fn shell_quote_is_safe_in_posix_and_fish() {
        assert_eq!(shell_quote("abc-123"), "'abc-123'");
        assert_eq!(
            shell_quote(r"a\'; some-command; #"),
            r"'a'\\''\''; some-command; #'"
        );
        assert_eq!(shell_quote(r"\'\"), r"''\\''\'''\\''");
    }
}

#[cfg(test)]
#[path = "tests/exit.rs"]
mod exit_tests;
