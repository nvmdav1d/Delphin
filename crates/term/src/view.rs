//! `TerminalElement` (custom GPUI `Element`) and `TerminalView` interactive pane wrapper.

use std::cell::{Cell, RefCell};
use std::panic::Location;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::selection::SelectionType;
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};
use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, Corners, Element, ElementId, Entity,
    ExternalPaths, FocusHandle, Focusable, Font, FontFallbacks, FontFeatures, FontStyle,
    FontWeight, GlobalElementId, Hsla, InspectorElementId, KeyDownEvent, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, RenderImage,
    ScrollDelta, ScrollEvent, ShapedLine, SharedString, StrikethroughStyle, Style, TextAlign,
    TextRun, UnderlineStyle, Window, div, fill, point, prelude::*, px, size,
};

use crate::graphics::is_supported_image_path;
use crate::input::MouseEventKind;
use crate::palette::TerminalPalette;
use crate::terminal::{SearchMatch, Terminal};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorStyleConfig {
    Block,
    #[default]
    Beam,
    Underline,
}

#[derive(Debug, Clone)]
pub struct TerminalStyle {
    pub font_family: SharedString,
    pub font_size: f32,
    pub line_height: f32,
    pub ligatures: bool,
    pub cursor_style: CursorStyleConfig,
    pub cursor_blink: bool,
    pub padding: f32,
    pub opacity: f32,
    pub palette: TerminalPalette,
}

impl Default for TerminalStyle {
    fn default() -> Self {
        Self {
            font_family: "Menlo".into(),
            font_size: 14.0,
            line_height: 1.25,
            ligatures: true,
            cursor_style: CursorStyleConfig::Beam,
            cursor_blink: true,
            padding: 10.0,
            opacity: 1.0,
            palette: TerminalPalette::default(),
        }
    }
}

struct PendingDrag {
    col: usize,
    row: usize,
    origin: Point<Pixels>,
}

struct PrepaintScratch {
    row_texts: Vec<String>,
    row_runs: Vec<Vec<TextRun>>,
}

impl PrepaintScratch {
    fn new() -> Self {
        Self {
            row_texts: Vec::new(),
            row_runs: Vec::new(),
        }
    }
}

thread_local! {
    /// Shared across all panes on the UI thread (prepaint is sequential), avoiding per-pane buffers.
    static PREPAINT_SCRATCH: RefCell<PrepaintScratch> = RefCell::new(PrepaintScratch::new());
}

struct TerminalLayoutState {
    cell_size: Cell<(Pixels, Pixels)>,
    bounds: Cell<Bounds<Pixels>>,
    focused: Cell<bool>,
    resize_frozen_until: Cell<Option<Instant>>,
    has_animated_image: Cell<bool>,
    next_frame_ms: Cell<u64>,
    anim_wake_tx: smol::channel::Sender<()>,
    row_cache: RefCell<Vec<Option<(u64, ShapedLine)>>>,
}

/// Interactive GPUI view wrapping a `Terminal` entity.
pub struct TerminalView {
    pub terminal: Entity<Terminal>,
    pub focus_handle: FocusHandle,
    pub style: TerminalStyle,
    pub mouse_disabled: bool,
    pub badge: Option<String>,
    search_matches: Vec<SearchMatch>,
    active_match: Option<usize>,
    hovered_link: Option<(usize, usize, usize)>,
    dragging: bool,
    pending_selection: Option<PendingDrag>,
    mouse_button_held: Option<u8>,
    cursor_visible: bool,
    last_keystroke: Instant,
    layout_state: Rc<TerminalLayoutState>,
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TerminalView {
    pub fn new(terminal: Entity<Terminal>, style: TerminalStyle, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        cx.observe(&terminal, |_, _, cx| cx.notify()).detach();

        let (anim_wake_tx, anim_wake_rx) = smol::channel::bounded::<()>(1);
        let layout_state = Rc::new(TerminalLayoutState {
            cell_size: Cell::new((px(8.0), px(18.0))),
            bounds: Cell::new(Bounds::new(point(px(0.0), px(0.0)), size(px(0.0), px(0.0)))),
            focused: Cell::new(false),
            resize_frozen_until: Cell::new(None),
            has_animated_image: Cell::new(false),
            next_frame_ms: Cell::new(50),
            anim_wake_tx,
            row_cache: RefCell::new(Vec::new()),
        });

        // Animated GIF ticker: sleeps on channel with 0% CPU when no GIF is visible.
        let anim_state = layout_state.clone();
        cx.spawn(async move |this, cx| {
            while anim_wake_rx.recv().await.is_ok() {
                while anim_state.has_animated_image.get() {
                    let wait_ms = anim_state.next_frame_ms.get().clamp(20, 250);
                    smol::Timer::after(Duration::from_millis(wait_ms)).await;
                    let Ok(()) = this.update(cx, |_, cx| {
                        cx.notify();
                    }) else {
                        return;
                    };
                }
            }
        })
        .detach();

        // Cursor blink timer (530ms); pauses while actively typing and skips unfocused panes.
        cx.spawn(async move |this, cx| {
            loop {
                smol::Timer::after(Duration::from_millis(530)).await;
                let Ok(()) = this.update(cx, |view, cx| {
                    if view.style.cursor_blink && view.layout_state.focused.get() {
                        if view.last_keystroke.elapsed() < Duration::from_millis(600) {
                            if !view.cursor_visible {
                                view.cursor_visible = true;
                                cx.notify();
                            }
                        } else {
                            view.cursor_visible = !view.cursor_visible;
                            cx.notify();
                        }
                    } else if !view.cursor_visible {
                        view.cursor_visible = true;
                        cx.notify();
                    }
                }) else {
                    break;
                };
            }
        })
        .detach();

        Self {
            terminal,
            focus_handle,
            style,
            mouse_disabled: false,
            badge: None,
            search_matches: Vec::new(),
            active_match: None,
            hovered_link: None,
            dragging: false,
            pending_selection: None,
            mouse_button_held: None,
            cursor_visible: true,
            last_keystroke: Instant::now() - Duration::from_secs(2),
            layout_state,
        }
    }

    pub fn freeze_resize_for(&self, duration: Duration) {
        self.layout_state
            .resize_frozen_until
            .set(Some(Instant::now() + duration));
    }

    pub fn set_mouse_disabled(&mut self, disabled: bool, cx: &mut Context<Self>) {
        self.mouse_disabled = disabled;
        if disabled {
            self.dragging = false;
            self.pending_selection = None;
            self.mouse_button_held = None;
            self.hovered_link = None;
            self.terminal.update(cx, |t, cx| t.clear_selection(cx));
        }
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        self.terminal.update(cx, |t, cx| t.select_all(cx));
    }

    pub fn set_search_matches(
        &mut self,
        matches: Vec<SearchMatch>,
        active: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.search_matches = matches;
        self.active_match = active;
        cx.notify();
    }

    pub fn set_style(&mut self, style: TerminalStyle, cx: &mut Context<Self>) {
        self.style = style;
        cx.notify();
    }

    pub fn copy(&self, cx: &mut Context<Self>) {
        if let Some(text) = self.terminal.read(cx).copy_selection() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_clipboard()
            && let Some(text) = item.text()
        {
            self.terminal.update(cx, |t, cx| t.paste(&text, cx));
        }
    }

    fn pixel_to_cell(&self, pos: Point<Pixels>) -> (usize, usize) {
        let pad = px(self.style.padding);
        let bounds = self.layout_state.bounds.get();
        let cell = self.layout_state.cell_size.get();
        let rel_x = (pos.x - bounds.origin.x - pad).max(px(0.0));
        let rel_y = (pos.y - bounds.origin.y - pad).max(px(0.0));
        let col = (rel_x / cell.0).floor().max(0.0) as usize;
        let row = (rel_y / cell.1).floor().max(0.0) as usize;
        (col, row)
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        // Built-in Cmd+C / Cmd+V / Cmd+A fallback for terminal copy/paste/select-all.
        if event.keystroke.modifiers.platform && !event.keystroke.modifiers.shift {
            match event.keystroke.key.as_str() {
                "c" => {
                    self.copy(cx);
                    cx.stop_propagation();
                    return;
                }
                "v" => {
                    self.paste(cx);
                    cx.stop_propagation();
                    return;
                }
                "a" => {
                    self.select_all(cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }

        let handled = self
            .terminal
            .update(cx, |term, cx| term.handle_keystroke(&event.keystroke, cx));
        if handled {
            self.terminal.update(cx, |t, cx| t.clear_selection(cx));
            self.last_keystroke = Instant::now();
            self.cursor_visible = true;
            cx.stop_propagation();
        }
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.mouse_disabled || !self.layout_state.bounds.get().contains(&event.position) {
            return;
        }
        window.focus(&self.focus_handle, cx);
        let (col, row) = self.pixel_to_cell(event.position);
        // Cmd+Click opens URLs in the browser or existing file[:line[:col]] links in your editor.
        if event.button == MouseButton::Left
            && event.modifiers.platform
            && let Some(link) = self.terminal.read(cx).link_at(col, row)
        {
            match link {
                crate::terminal::TerminalLink::Url(url) => {
                    let _ = std::process::Command::new("open").arg(&url).spawn();
                }
                crate::terminal::TerminalLink::FilePath { path, line, col } => {
                    open_file_in_editor(&path, line, col);
                }
            }
            cx.stop_propagation();
            return;
        }
        let btn = match event.button {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
            _ => return,
        };
        // Hold Shift to bypass terminal mouse reporting and force local selection.
        if !event.modifiers.shift
            && self.terminal.read(cx).report_mouse(
                MouseEventKind::Press(btn),
                col,
                row,
                event.modifiers.shift,
                event.modifiers.alt,
                event.modifiers.control,
            )
        {
            self.mouse_button_held = Some(btn);
            return;
        }
        if event.button == MouseButton::Left {
            match event.click_count {
                2 => {
                    self.dragging = true;
                    self.pending_selection = None;
                    self.terminal
                        .update(cx, |t, cx| t.start_selection(col, row, SelectionType::Semantic, cx));
                }
                3 => {
                    self.dragging = true;
                    self.pending_selection = None;
                    self.terminal
                        .update(cx, |t, cx| t.start_selection(col, row, SelectionType::Lines, cx));
                }
                _ => {
                    // Start selection as soon as mouse moves >= 4px (snappy, zero hold delay).
                    self.dragging = false;
                    self.pending_selection = Some(PendingDrag {
                        col,
                        row,
                        origin: event.position,
                    });
                    self.terminal.update(cx, |t, cx| t.clear_selection(cx));
                }
            }
        }
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.mouse_disabled {
            self.hovered_link = None;
            return;
        }
        let in_bounds = self.layout_state.bounds.get().contains(&event.position);
        if event.pressed_button.is_none() {
            if self.dragging || self.pending_selection.is_some() {
                self.finish_drag(cx);
            }
            self.mouse_button_held = None;

            // Cmd+Hover highlights clickable URL / file[:line[:col]] links.
            let next_hover = if in_bounds && event.modifiers.platform {
                let (col, row) = self.pixel_to_cell(event.position);
                self.terminal
                    .read(cx)
                    .link_span_at(col, row)
                    .map(|(cs, ce, _)| (row, cs, ce))
            } else {
                None
            };
            if next_hover != self.hovered_link {
                self.hovered_link = next_hover;
                cx.notify();
            }
            return;
        }
        if !in_bounds {
            return;
        }
        let (col, row) = self.pixel_to_cell(event.position);
        if let Some(btn) = self.mouse_button_held {
            let _ = self.terminal.read(cx).report_mouse(
                MouseEventKind::Drag(btn),
                col,
                row,
                event.modifiers.shift,
                event.modifiers.alt,
                event.modifiers.control,
            );
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        if let Some(ref pending) = self.pending_selection {
            let dx = f32::from(event.position.x - pending.origin.x);
            let dy = f32::from(event.position.y - pending.origin.y);
            let dist_sq = dx * dx + dy * dy;
            if dist_sq >= 16.0 {
                let (start_col, start_row) = (pending.col, pending.row);
                self.pending_selection = None;
                self.dragging = true;
                self.terminal.update(cx, |t, cx| {
                    t.start_selection(start_col, start_row, SelectionType::Simple, cx);
                    t.update_selection(col, row, cx);
                });
            }
            return;
        }
        if self.dragging {
            self.terminal
                .update(cx, |t, cx| t.update_selection(col, row, cx));
        }
    }

    fn finish_drag(&mut self, cx: &mut Context<Self>) {
        if self.dragging {
            // Auto-copy selected text on release while preserving visual highlight.
            self.copy(cx);
        }
        self.dragging = false;
        self.pending_selection = None;
    }

    fn on_external_drop(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        if self.mouse_disabled || paths.paths().is_empty() {
            return;
        }
        window.focus(&self.focus_handle, cx);
        if window.modifiers().alt
            && paths.paths().len() == 1
            && is_supported_image_path(&paths.paths()[0])
        {
            let path = paths.paths()[0].clone();
            let embedded = self.terminal.update(cx, |t, cx| t.embed_image_file(&path, cx));
            if embedded.is_ok() {
                return;
            }
        }
        let escaped: Vec<String> = paths
            .paths()
            .iter()
            .map(|p| shell_escape_path(p))
            .collect();
        let joined = escaped.join(" ") + " ";
        self.terminal.update(cx, |t, cx| t.paste(&joined, cx));
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(btn) = self.mouse_button_held.take() {
            let (col, row) = self.pixel_to_cell(event.position);
            let _ = self.terminal.read(cx).report_mouse(
                MouseEventKind::Release(btn),
                col,
                row,
                event.modifiers.shift,
                event.modifiers.alt,
                event.modifiers.control,
            );
        }
        self.finish_drag(cx);
    }

    fn on_scroll_wheel(&mut self, event: &ScrollEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.mouse_disabled || !self.layout_state.bounds.get().contains(&event.position) {
            return;
        }
        let lines = match event.delta {
            ScrollDelta::Lines(delta) => (delta.y * 3.0).round() as i32,
            ScrollDelta::Pixels(delta) => {
                let ch = self.layout_state.cell_size.get().1;
                if ch > px(0.0) {
                    (delta.y / ch).round() as i32
                } else {
                    0
                }
            }
        };
        if lines == 0 {
            return;
        }
        if !event.modifiers.shift {
            let (col, row) = self.pixel_to_cell(event.position);
            let kind = if lines > 0 {
                MouseEventKind::ScrollUp
            } else {
                MouseEventKind::ScrollDown
            };
            if self.terminal.read(cx).report_mouse(
                kind,
                col,
                row,
                event.modifiers.shift,
                event.modifiers.alt,
                event.modifiers.control,
            ) {
                return;
            }
        }
        self.terminal.update(cx, |t, cx| t.scroll_lines(lines, cx));
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        self.layout_state.focused.set(focused);
        let bg = self.style.palette.background.opacity(self.style.opacity);
        let display_offset = self.terminal.read(cx).term().lock().grid().display_offset();
        let jump_bottom = (display_offset > 0).then(|| {
            let fg = self.style.palette.foreground;
            let accent = self.style.palette.ansi[4];
            div()
                .id("jump-to-bottom-btn")
                .occlude()
                .absolute()
                .bottom(px(10.0))
                .right(px(12.0))
                .px_2p5()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .bg(self.style.palette.background.opacity(0.95))
                .border_1()
                .border_color(accent.opacity(0.6))
                .text_xs()
                .text_color(fg)
                .hover(|s| s.bg(accent.opacity(0.25)))
                .child(format!("↓ Bottom ({display_offset})"))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|view, _, _, cx| {
                    view.terminal.update(cx, |t, cx| {
                        t.term()
                            .lock()
                            .scroll_display(alacritty_terminal::grid::Scroll::Bottom);
                        cx.notify();
                    });
                }))
        });

        let badge_overlay = self.badge.as_ref().filter(|b| !b.is_empty()).map(|text| {
            div()
                .absolute()
                .top(px(8.0))
                .right(px(14.0))
                .px_2()
                .py_0p5()
                .rounded_md()
                .bg(self.style.palette.foreground.opacity(0.05))
                .text_lg()
                .font_weight(FontWeight::BOLD)
                .text_color(self.style.palette.foreground.opacity(0.16))
                .child(text.clone())
        });

        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(bg)
            .when(self.hovered_link.is_some(), |el| el.cursor_pointer())
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_drop::<ExternalPaths>(cx.listener(Self::on_external_drop))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::on_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::on_mouse_up))
            .on_scroll(cx.listener(Self::on_scroll_wheel))
            .child(TerminalElement {
                layout_state: self.layout_state.clone(),
                terminal: self.terminal.clone(),
                style: self.style.clone(),
                focused,
                cursor_visible: self.cursor_visible || !self.style.cursor_blink || !focused,
                search_matches: self.search_matches.clone(),
                active_match: self.active_match,
                hovered_link: self.hovered_link,
            })
            .children(badge_overlay)
            .children(jump_bottom)
    }
}

struct BgRect {
    row: usize,
    col_start: usize,
    col_count: usize,
    color: Hsla,
}

struct ShapedRow {
    row: usize,
    line: ShapedLine,
}

struct CursorDraw {
    row: usize,
    col: usize,
    shape: CursorShape,
    color: Hsla,
}

struct ImageDraw {
    bounds: Bounds<Pixels>,
    render_image: Arc<RenderImage>,
    frame_index: usize,
}

struct PrepaintData {
    cell_width: Pixels,
    cell_height: Pixels,
    padding: Pixels,
    bg_rects: Vec<BgRect>,
    rows: Vec<ShapedRow>,
    images: Vec<ImageDraw>,
    hovered_link: Option<(usize, usize, usize, Hsla)>,
    cursor: Option<CursorDraw>,
}

struct TerminalElement {
    layout_state: Rc<TerminalLayoutState>,
    terminal: Entity<Terminal>,
    style: TerminalStyle,
    focused: bool,
    cursor_visible: bool,
    search_matches: Vec<SearchMatch>,
    active_match: Option<usize>,
    hovered_link: Option<(usize, usize, usize)>,
}

impl Element for TerminalElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintData;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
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
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let retired = self.terminal.update(cx, |term, _| term.take_retired_images());
        for img in retired {
            let _ = window.drop_image(img);
        }

        let text_system = window.text_system();
        let resolved_family = resolve_monospace_family(&self.style.font_family, text_system);
        let font_size = px(self.style.font_size);
        static FALLBACKS: OnceLock<FontFallbacks> = OnceLock::new();
        let fallbacks = FALLBACKS
            .get_or_init(|| {
                FontFallbacks::from_fonts(vec![
                    "Menlo".to_string(),
                    "Monaco".to_string(),
                    "Apple Symbols".to_string(),
                    "Apple Color Emoji".to_string(),
                ])
            })
            .clone();
        let features = if self.style.ligatures {
            FontFeatures::default()
        } else {
            FontFeatures::disable_ligatures()
        };
        let base_font = Font {
            family: resolved_family,
            features,
            fallbacks: Some(fallbacks),
            weight: FontWeight::NORMAL,
            style: FontStyle::Normal,
        };
        let mut bold_font = base_font.clone();
        bold_font.weight = FontWeight::BOLD;
        let mut italic_font = base_font.clone();
        italic_font.style = FontStyle::Italic;
        let mut bold_italic_font = bold_font.clone();
        bold_italic_font.style = FontStyle::Italic;

        let font_id = text_system.resolve_font(&base_font);
        let cell_width = text_system
            .advance(font_id, font_size, 'm')
            .map(|adv| adv.width)
            .unwrap_or_else(|_| px(self.style.font_size * 0.6))
            .max(px(6.0));
        let cell_height = px((self.style.font_size * self.style.line_height).ceil().max(8.0));
        let padding = px(self.style.padding);

        // Save bounds & metrics lock-free for mouse hit-testing.
        self.layout_state.cell_size.set((cell_width, cell_height));
        self.layout_state.bounds.set(bounds);

        let resize_frozen = self
            .layout_state
            .resize_frozen_until
            .get()
            .is_some_and(|until| Instant::now() < until);

        if !resize_frozen && bounds.size.width >= px(32.0) && bounds.size.height >= px(24.0) {
            let inner_w = (bounds.size.width - padding * 2.0).max(cell_width);
            let inner_h = (bounds.size.height - padding * 2.0).max(cell_height);
            let cols = (inner_w / cell_width).floor().max(2.0) as usize;
            let rows_count = (inner_h / cell_height).floor().max(1.0) as usize;

            self.terminal.update(cx, |term, _| {
                term.resize(
                    cols,
                    rows_count,
                    f32::from(cell_width).round() as u16,
                    f32::from(cell_height).round() as u16,
                );
            });
        }

        let term_ref = self.terminal.read(cx);
        let term_arc = term_ref.term().clone();
        let palette = &self.style.palette;
        let mut bg_rects: Vec<BgRect> = Vec::with_capacity(16);
        let mut shaped_rows = Vec::new();

        let (display_offset, history_size, screen_lines, cursor) = PREPAINT_SCRATCH.with(|cell| {
        let guard = term_arc.lock();
        let content = guard.renderable_content();
        let display_offset = content.display_offset as i32;
        let selection = content.selection;
        let history_size = guard.grid().history_size();
        let screen_lines = guard.grid().screen_lines();
        let screen_cols = guard.grid().columns();
        shaped_rows.reserve(screen_lines);
        let mut scratch = cell.borrow_mut();
        if scratch.row_texts.len() < screen_lines {
            scratch
                .row_texts
                .resize_with(screen_lines, || String::with_capacity(screen_cols));
            scratch.row_runs.resize_with(screen_lines, Vec::new);
        } else {
            scratch.row_texts.truncate(screen_lines);
            scratch.row_runs.truncate(screen_lines);
        }
        for s in &mut scratch.row_texts {
            s.clear();
        }
        for r in &mut scratch.row_runs {
            r.clear();
        }
        let PrepaintScratch {
            row_texts,
            row_runs,
        } = &mut *scratch;

        for indexed in content.display_iter {
            let row_i = indexed.point.line.0 + display_offset;
            if row_i < 0 || row_i as usize >= screen_lines {
                continue;
            }
            let row = row_i as usize;
            let col = indexed.point.column.0;
            let cell = indexed.cell;

            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }

            let mut fg = palette.resolve(cell.fg);
            let mut bg = if cell.bg == Color::Named(NamedColor::Background) {
                None
            } else {
                Some(palette.resolve(cell.bg))
            };

            if cell.flags.contains(Flags::INVERSE) {
                let old_fg = fg;
                fg = bg.unwrap_or(palette.background);
                bg = Some(old_fg);
            }
            if cell.flags.contains(Flags::DIM) {
                fg = fg.opacity(0.65);
            }

            let is_selected = selection
                .as_ref()
                .is_some_and(|sel| sel.contains_cell(&indexed, content.cursor.point, content.cursor.shape));
            if is_selected {
                bg = Some(palette.selection);
            }

            if let Some(bg_color) = bg {
                let width_cols = if cell.flags.contains(Flags::WIDE_CHAR) { 2 } else { 1 };
                if let Some(last) = bg_rects.last_mut()
                    && last.row == row
                    && last.col_start + last.col_count == col
                    && last.color == bg_color
                {
                    last.col_count += width_cols;
                } else {
                    bg_rects.push(BgRect {
                        row,
                        col_start: col,
                        col_count: width_cols,
                        color: bg_color,
                    });
                }
            }

            let ch = if cell.flags.contains(Flags::HIDDEN) || cell.c == '\0' {
                ' '
            } else {
                cell.c
            };
            let start_len = row_texts[row].len();
            row_texts[row].push(ch);
            if let Some(zw) = cell.zerowidth() {
                for &z in zw {
                    row_texts[row].push(z);
                }
            }
            let byte_len = row_texts[row].len() - start_len;

            let is_bold = cell.flags.contains(Flags::BOLD);
            let is_italic = cell.flags.contains(Flags::ITALIC);
            let font = match (is_bold, is_italic) {
                (false, false) => &base_font,
                (true, false) => &bold_font,
                (false, true) => &italic_font,
                (true, true) => &bold_italic_font,
            };

            let underline = if cell.flags.contains(Flags::UNDERLINE)
                || cell.flags.contains(Flags::DOUBLE_UNDERLINE)
                || cell.flags.contains(Flags::UNDERCURL)
            {
                Some(UnderlineStyle {
                    color: Some(fg),
                    thickness: px(1.0),
                    wavy: cell.flags.contains(Flags::UNDERCURL),
                })
            } else {
                None
            };

            let strikethrough = if cell.flags.contains(Flags::STRIKEOUT) {
                Some(StrikethroughStyle {
                    color: Some(fg),
                    thickness: px(1.0),
                })
            } else {
                None
            };

            let runs = &mut row_runs[row];
            if let Some(last) = runs.last_mut()
                && last.color == fg
                && last.font == *font
                && last.underline == underline
                && last.strikethrough == strikethrough
            {
                last.len += byte_len;
            } else {
                runs.push(TextRun {
                    len: byte_len,
                    font: font.clone(),
                    color: fg,
                    background_color: None,
                    underline,
                    strikethrough,
                });
            }
        }

        let cursor_point = content.cursor.point;
        let cursor_row_i = cursor_point.line.0 + display_offset;
        let cursor = if self.cursor_visible
            && content.cursor.shape != CursorShape::Hidden
            && cursor_row_i >= 0
            && (cursor_row_i as usize) < screen_lines
        {
            let shape = match content.cursor.shape {
                CursorShape::Block => match self.style.cursor_style {
                    CursorStyleConfig::Block => CursorShape::Block,
                    CursorStyleConfig::Beam => CursorShape::Beam,
                    CursorStyleConfig::Underline => CursorShape::Underline,
                },
                other => other,
            };
            Some(CursorDraw {
                row: cursor_row_i as usize,
                col: cursor_point.column.0,
                shape: if self.focused {
                    shape
                } else {
                    CursorShape::HollowBlock
                },
                color: palette.cursor,
            })
        } else {
            None
        };

        drop(guard);

        // Overlay visible Cmd+F search match highlights.
        for (idx, m) in self.search_matches.iter().enumerate() {
            let row_i = m.line + display_offset;
            if row_i >= 0 && (row_i as usize) < screen_lines && m.col_end > m.col_start {
                let is_active = self.active_match == Some(idx);
                let color = if is_active {
                    crate::palette::hex_alpha(0xfab387, 0.55)
                } else {
                    crate::palette::hex_alpha(0xf9e2af, 0.30)
                };
                bg_rects.push(BgRect {
                    row: row_i as usize,
                    col_start: m.col_start,
                    col_count: m.col_end - m.col_start,
                    color,
                });
            }
        }

        let mut row_cache = self.layout_state.row_cache.borrow_mut();
        if row_cache.len() != screen_lines {
            row_cache.resize(screen_lines, None);
        }
        let font_size_bits = f32::from(font_size).to_bits();

        for (row, (text, runs)) in row_texts.iter().zip(row_runs.iter_mut()).enumerate() {
            let trimmed_len = text.trim_end_matches(' ').len();
            let has_decoration = runs
                .iter()
                .any(|r| r.underline.is_some() || r.strikethrough.is_some());
            if trimmed_len == 0 && !has_decoration {
                row_cache[row] = None;
                continue;
            }
            // Trim invisible trailing spaces from shaping when no underline/strikethrough is present,
            // and keep `scratch.row_texts[row]` capacity allocated for the next frame.
            let slice = if !has_decoration && trimmed_len < text.len() {
                let mut rem = text.len() - trimmed_len;
                while rem > 0 {
                    if let Some(last) = runs.last_mut() {
                        if last.len <= rem {
                            rem -= last.len;
                            runs.pop();
                        } else {
                            last.len -= rem;
                            rem = 0;
                        }
                    } else {
                        break;
                    }
                }
                &text[..trimmed_len]
            } else {
                text.as_str()
            };
            if slice.is_empty() || runs.is_empty() {
                row_cache[row] = None;
                continue;
            }
            let row_hash = hash_shaped_row(font_size_bits, &self.style.font_family, slice, runs);
            let line = if let Some((cached_h, ref cached_line)) = row_cache[row]
                && cached_h == row_hash
            {
                cached_line.clone()
            } else {
                let s: SharedString = SharedString::new(slice);
                let shaped = text_system.shape_line(s, font_size, runs, None);
                row_cache[row] = Some((row_hash, shaped.clone()));
                shaped
            };
            shaped_rows.push(ShapedRow { row, line });
        }
        (display_offset, history_size, screen_lines, cursor)
        });

        // Snapshot visible inline images & animated GIFs.
        let now = Instant::now();
        let view_top_abs = history_size.saturating_sub(display_offset.max(0) as usize);
        let view_bottom_abs = view_top_abs + screen_lines;
        let origin = point(bounds.origin.x + padding, bounds.origin.y + padding);
        let mut images = Vec::new();
        let mut any_animated = false;
        let mut min_wait_ms = 250u64;

        for placement in self.terminal.read(cx).inline_images() {
            let img_top = placement.anchor_abs_line;
            let img_bottom = img_top + placement.height_rows;
            if img_bottom <= view_top_abs || img_top >= view_bottom_abs {
                continue;
            }
            let rel_row = img_top as isize - view_top_abs as isize;
            let box_x = origin.x + cell_width * placement.col as f32;
            let box_y = origin.y + cell_height * rel_row as f32;
            let box_w = cell_width * placement.width_cols as f32;
            let box_h = cell_height * placement.height_rows as f32;

            let (draw_w, draw_h) = if placement.preserve_aspect_ratio
                && placement.pixel_width > 0
                && placement.pixel_height > 0
            {
                let pw = placement.pixel_width as f32;
                let ph = placement.pixel_height as f32;
                let bw = f32::from(box_w);
                let bh = f32::from(box_h);
                let scale = (bw / pw).min(bh / ph);
                (px(pw * scale), px(ph * scale))
            } else {
                (box_w, box_h)
            };

            let frame_index = placement.current_frame_index(now);
            if let Some(wait) = placement.next_frame_wait(now) {
                any_animated = true;
                min_wait_ms = min_wait_ms.min(wait.as_millis() as u64);
            }
            images.push(ImageDraw {
                bounds: Bounds::new(point(box_x, box_y), size(draw_w, draw_h)),
                render_image: placement.render_image.clone(),
                frame_index,
            });
        }

        self.layout_state.has_animated_image.set(any_animated);
        self.layout_state.next_frame_ms.set(min_wait_ms);
        if any_animated {
            let _ = self.layout_state.anim_wake_tx.try_send(());
        }

        let link_color = palette.ansi[4];
        let hovered_link = self.hovered_link.map(|(r, cs, ce)| (r, cs, ce, link_color));

        PrepaintData {
            cell_width,
            cell_height,
            padding,
            bg_rects,
            rows: shaped_rows,
            images,
            hovered_link,
            cursor,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let origin = point(
            bounds.origin.x + prepaint.padding,
            bounds.origin.y + prepaint.padding,
        );
        let cw = prepaint.cell_width;
        let ch = prepaint.cell_height;

        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for rect in &prepaint.bg_rects {
                let b = Bounds::new(
                    point(
                        origin.x + cw * rect.col_start as f32,
                        origin.y + ch * rect.row as f32,
                    ),
                    size(cw * rect.col_count as f32, ch),
                );
                window.paint_quad(fill(b, rect.color));
            }

            for img in &prepaint.images {
                let _ = window.paint_image(
                    img.bounds,
                    img.bounds,
                    Corners::all(px(3.0)),
                    img.render_image.clone(),
                    img.frame_index,
                    false,
                );
            }

            for row in &prepaint.rows {
                let pos = point(origin.x, origin.y + ch * row.row as f32);
                let _ = row
                    .line
                    .paint(pos, ch, TextAlign::Left, None, window, cx);
            }

            if let Some((row, col_start, col_end, color)) = prepaint.hovered_link
                && col_end > col_start
            {
                let x = origin.x + cw * col_start as f32;
                let y = origin.y + ch * (row as f32 + 1.0) - px(1.5);
                let w = cw * (col_end - col_start) as f32;
                window.paint_quad(fill(Bounds::new(point(x, y), size(w, px(1.2))), color));
            }

            if let Some(ref cur) = prepaint.cursor {
                let x = origin.x + cw * cur.col as f32;
                let y = origin.y + ch * cur.row as f32;
                match cur.shape {
                    CursorShape::Block => {
                        window.paint_quad(fill(
                            Bounds::new(point(x, y), size(cw, ch)),
                            cur.color.opacity(0.65),
                        ));
                    }
                    CursorShape::Beam => {
                        window.paint_quad(fill(
                            Bounds::new(point(x, y), size(px(2.0), ch)),
                            cur.color,
                        ));
                    }
                    CursorShape::Underline => {
                        window.paint_quad(fill(
                            Bounds::new(point(x, y + ch - px(2.0)), size(cw, px(2.0))),
                            cur.color,
                        ));
                    }
                    CursorShape::HollowBlock => {
                        let b = Bounds::new(point(x, y), size(cw, ch));
                        let t = px(1.0);
                        let c = cur.color.opacity(0.5);
                        window.paint_quad(fill(Bounds::new(b.origin, size(cw, t)), c));
                        window.paint_quad(fill(Bounds::new(point(x, y + ch - t), size(cw, t)), c));
                        window.paint_quad(fill(Bounds::new(b.origin, size(t, ch)), c));
                        window.paint_quad(fill(Bounds::new(point(x + cw - t, y), size(t, ch)), c));
                    }
                    CursorShape::Hidden => {}
                }
            }
        });
    }
}

fn resolve_monospace_family(
    requested: &SharedString,
    text_system: &gpui::WindowTextSystem,
) -> SharedString {
    // Cache only the last `(requested, resolved)` pair instead of retaining all system font names.
    static LAST_RESOLVED: OnceLock<std::sync::Mutex<(String, SharedString)>> = OnceLock::new();
    let cache = LAST_RESOLVED.get_or_init(|| std::sync::Mutex::new((String::new(), "Menlo".into())));
    if let Ok(guard) = cache.lock()
        && guard.0 == requested.as_ref()
    {
        return guard.1.clone();
    }

    let installed = text_system.all_font_names();
    let resolved: SharedString = if installed
        .iter()
        .any(|name| name.eq_ignore_ascii_case(requested.as_ref()))
    {
        requested.clone()
    } else {
        [
            "Menlo",
            "IBM Plex Mono",
            "SF Mono",
            "JetBrains Mono",
            "Monaco",
            "Courier New",
        ]
        .into_iter()
        .find(|fb| installed.iter().any(|name| name.eq_ignore_ascii_case(fb)))
        .map(SharedString::from)
        .unwrap_or_else(|| requested.clone())
    };

    if let Ok(mut guard) = cache.lock() {
        *guard = (requested.to_string(), resolved.clone());
    }
    resolved
}

fn open_file_in_editor(path: &std::path::Path, line: Option<usize>, col: Option<usize>) {
    let target_with_loc = match line {
        Some(l) => match col {
            Some(c) => format!("{}:{l}:{c}", path.display()),
            None => format!("{}:{l}", path.display()),
        },
        None => path.display().to_string(),
    };
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_default();
    let base = std::path::Path::new(&editor)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let launched = match base.as_str() {
        "code" | "cursor" | "windsurf" => std::process::Command::new(&editor)
            .arg("--goto")
            .arg(&target_with_loc)
            .spawn()
            .is_ok(),
        "zed" | "subl" => std::process::Command::new(&editor)
            .arg(&target_with_loc)
            .spawn()
            .is_ok(),
        _ => false,
    };

    if !launched {
        let _ = std::process::Command::new("open").arg(path).spawn();
    }
}

fn shell_escape_path(path: &std::path::Path) -> String {
    let raw = path.to_string_lossy();
    let escaped = raw.replace('\'', "'\\''");
    format!("'{escaped}'")
}

/// Fast non-cryptographic hash of a terminal row's text and style runs for `ShapedLine` caching.
fn hash_shaped_row(font_size_bits: u32, family: &str, text: &str, runs: &[TextRun]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    font_size_bits.hash(&mut h);
    family.hash(&mut h);
    text.hash(&mut h);
    runs.len().hash(&mut h);
    for r in runs {
        r.len.hash(&mut h);
        r.color.h.to_bits().hash(&mut h);
        r.color.s.to_bits().hash(&mut h);
        r.color.l.to_bits().hash(&mut h);
        r.color.a.to_bits().hash(&mut h);
        r.font.weight.0.to_bits().hash(&mut h);
        (r.font.style as u8).hash(&mut h);
        r.underline.is_some().hash(&mut h);
        if let Some(u) = r.underline {
            u.wavy.hash(&mut h);
        }
        r.strikethrough.is_some().hash(&mut h);
    }
    h.finish()
}
