//! `Terminal` GPUI entity wrapping `alacritty_terminal::Term` and PTY I/O.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::os::fd::RawFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::event::WindowSize;
use alacritty_terminal::event_loop::{EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as TermPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::Term;
use alacritty_terminal::vte::ansi::Processor;
use anyhow::Result;
use gpui::{Context, EventEmitter, RenderImage, SvgRenderer};

use crate::graphics::{
    GraphicsCommand, InlineImagePlacement, KittyAction, KittyAssembler, compute_frame_schedule,
    decode_encoded_image, load_image_from_path, resolve_iterm2_dimensions,
};
use crate::input::{MouseEventKind, OptionAsMeta, encode_keystroke, encode_mouse, encode_paste};
use crate::osc::OscEvent;
use crate::pty::{EventProxy, GridSize, SpawnOptions, TermEvent, spawn_pty};

/// A match found by in-terminal search (`Cmd+F`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchMatch {
    pub line: i32,
    pub col_start: usize,
    pub col_end: usize,
}

/// High-level events emitted by a `Terminal` entity to workspace/agent observers.
#[derive(Debug, Clone)]
pub enum TerminalNotification {
    TitleChanged(String),
    CwdChanged(String),
    Bell,
    OscNotification { title: Option<String>, body: String },
    CommandFinished { duration_secs: u64, exit_code: Option<i32> },
    Exited(Option<i32>),
    OutputActivity,
    UserInput(Vec<u8>),
    ClipboardUsed(String),
    MarkAdded,
}

pub struct Terminal {
    pub pane_id: String,
    term: Arc<FairMutex<Term<EventProxy>>>,
    sender: EventLoopSender,
    pub raw_fd: RawFd,
    pub child_pid: u32,
    pub title: String,
    pub cwd: Option<String>,
    pub exited: bool,
    pub last_output_at: Instant,
    last_wakeup_notify: Instant,
    wakeup_pending: bool,
    pub last_exit_code: Option<i32>,
    command_started_at: Option<Instant>,
    cmd_exec_pos: Option<(usize, i32)>,
    last_cmd_range: Option<((usize, i32), (usize, i32))>,
    marks: Vec<i32>,
    replay_frames: VecDeque<String>,
    last_replay_capture: Instant,
    last_replay_hash: u64,
    pub cols: usize,
    pub rows: usize,
    pub cell_width: u16,
    pub cell_height: u16,
    pub option_as_meta: OptionAsMeta,
    pub inline_images_enabled: bool,
    inline_images: Vec<InlineImagePlacement>,
    retired_images: Vec<Arc<RenderImage>>,
    kitty_assembler: KittyAssembler,
    next_image_id: u64,
}

impl EventEmitter<TerminalNotification> for Terminal {}

impl Terminal {
    pub fn spawn(opts: SpawnOptions, cx: &mut Context<Self>) -> Result<Self> {
        let spawned = spawn_pty(&opts)?;
        let rx = spawned.rx;

        cx.spawn(async move |this, cx| {
            while let Ok(event) = rx.recv().await {
                let Ok(()) = this.update(cx, |term, cx| {
                    term.handle_event(event, cx);
                }) else {
                    break;
                };
            }
        })
        .detach();

        Ok(Self {
            pane_id: opts.pane_id,
            term: spawned.term,
            sender: spawned.sender,
            raw_fd: spawned.raw_fd,
            child_pid: spawned.child_pid,
            title: "fish".to_string(),
            cwd: opts
                .working_directory
                .map(|p| p.to_string_lossy().into_owned()),
            exited: false,
            last_output_at: Instant::now(),
            last_wakeup_notify: Instant::now() - Duration::from_secs(1),
            wakeup_pending: false,
            last_exit_code: None,
            command_started_at: None,
            cmd_exec_pos: None,
            last_cmd_range: None,
            marks: Vec::new(),
            replay_frames: VecDeque::new(),
            last_replay_capture: Instant::now() - Duration::from_secs(2),
            last_replay_hash: 0,
            cols: opts.size.num_cols as usize,
            rows: opts.size.num_lines as usize,
            cell_width: opts.size.cell_width,
            cell_height: opts.size.cell_height,
            option_as_meta: OptionAsMeta::Left,
            inline_images_enabled: true,
            inline_images: Vec::new(),
            retired_images: Vec::new(),
            kitty_assembler: KittyAssembler::new(),
            next_image_id: 1,
        })
    }

    fn handle_event(&mut self, event: TermEvent, cx: &mut Context<Self>) {
        match event {
            TermEvent::Wakeup => {
                self.last_output_at = Instant::now();
                if self.last_replay_capture.elapsed() >= Duration::from_secs(1) {
                    self.capture_replay_frame();
                }
                if !self.wakeup_pending {
                    self.wakeup_pending = true;
                    // Micro-coalesce PTY bursts (4ms for interactive typing so fish/zsh
                    // hide-cursor + redraw + show-cursor land in one atomic frame; 12ms
                    // during sustained streaming output to prevent redraw storms).
                    let delay_ms = if self.last_wakeup_notify.elapsed() < Duration::from_millis(32) {
                        12
                    } else {
                        4
                    };
                    cx.spawn(async move |this, cx| {
                        smol::Timer::after(Duration::from_millis(delay_ms)).await;
                        let _ = this.update(cx, |term, cx| {
                            if term.wakeup_pending {
                                term.wakeup_pending = false;
                                term.last_wakeup_notify = Instant::now();
                                cx.emit(TerminalNotification::OutputActivity);
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
            }
            TermEvent::Title(title) => {
                if self.title != title {
                    self.title = title.clone();
                    cx.emit(TerminalNotification::TitleChanged(title));
                    cx.notify();
                }
            }
            TermEvent::ResetTitle => {
                if self.title != "fish" {
                    self.title = "fish".to_string();
                    cx.emit(TerminalNotification::TitleChanged(self.title.clone()));
                    cx.notify();
                }
            }
            TermEvent::Bell => {
                cx.emit(TerminalNotification::Bell);
            }
            TermEvent::ChildExit(code) => {
                self.exited = true;
                cx.emit(TerminalNotification::Exited(code));
                cx.notify();
            }
            TermEvent::PtyWrite(text) => {
                self.write_bytes(text.into_bytes());
            }
            TermEvent::Osc(osc) => match osc {
                OscEvent::Cwd(cwd) => {
                    if self.cwd.as_deref() != Some(cwd.as_str()) {
                        self.cwd = Some(cwd.clone());
                        cx.emit(TerminalNotification::CwdChanged(cwd));
                        cx.notify();
                    }
                }
                OscEvent::CommandExecuted => {
                    self.command_started_at = Some(Instant::now());
                    let guard = self.term.lock();
                    let grid = guard.grid();
                    self.cmd_exec_pos = Some((grid.history_size(), grid.cursor.point.line.0));
                }
                OscEvent::CommandFinished(exit_code) => {
                    self.last_exit_code = exit_code;
                    if let Some(start) = self.cmd_exec_pos.take() {
                        let guard = self.term.lock();
                        let grid = guard.grid();
                        self.last_cmd_range =
                            Some((start, (grid.history_size(), grid.cursor.point.line.0)));
                    }
                    if let Some(started) = self.command_started_at.take() {
                        let duration_secs = started.elapsed().as_secs();
                        cx.emit(TerminalNotification::CommandFinished {
                            duration_secs,
                            exit_code,
                        });
                    }
                }
                OscEvent::Notification { title, body } => {
                    cx.emit(TerminalNotification::OscNotification { title, body });
                }
                OscEvent::PromptStart => {
                    self.record_mark_at_cursor();
                }
                OscEvent::CommandStart => {}
                OscEvent::Graphics(cmd) => {
                    if self.inline_images_enabled {
                        self.handle_graphics_command(cmd, cx);
                    }
                }
            },
        }
    }

    fn handle_graphics_command(&mut self, cmd: GraphicsCommand, cx: &mut Context<Self>) {
        let svg_renderer: SvgRenderer = cx.svg_renderer();
        match cmd {
            GraphicsCommand::Iterm2Inline { params, data } => {
                if let Ok(image) = decode_encoded_image(&data, Some(svg_renderer)) {
                    let sz = image.size(0);
                    let pw = sz.width.0.max(1) as u32;
                    let ph = sz.height.0.max(1) as u32;
                    let (w_cols, h_rows) = resolve_iterm2_dimensions(
                        &params,
                        pw,
                        ph,
                        self.cols,
                        self.rows,
                        self.cell_width,
                        self.cell_height,
                    );
                    let preserve_aspect_ratio =
                        params.get("preserveAspectRatio").map(String::as_str) != Some("0");
                    self.place_inline_image(
                        None,
                        image,
                        w_cols,
                        h_rows,
                        pw,
                        ph,
                        preserve_aspect_ratio,
                        true,
                    );
                    cx.notify();
                }
            }
            GraphicsCommand::KittyChunk { params, payload } => {
                let Ok(Some(action)) =
                    self.kitty_assembler
                        .feed(params, payload, Some(svg_renderer))
                else {
                    return;
                };
                match action {
                    KittyAction::QueryOk(resp) => {
                        self.write_bytes(resp);
                    }
                    KittyAction::DeleteAll => {
                        for img in self.inline_images.drain(..) {
                            self.retired_images.push(img.render_image);
                        }
                        cx.notify();
                    }
                    KittyAction::DeleteById(target_id) => {
                        let mut i = 0;
                        while i < self.inline_images.len() {
                            if self.inline_images[i].kitty_id == Some(target_id) {
                                let removed = self.inline_images.remove(i);
                                self.retired_images.push(removed.render_image);
                            } else {
                                i += 1;
                            }
                        }
                        cx.notify();
                    }
                    KittyAction::Place {
                        kitty_id,
                        image,
                        cols,
                        rows,
                        move_cursor,
                        query_response,
                    } => {
                        if let Some(resp) = query_response {
                            self.write_bytes(resp);
                        }
                        let sz = image.size(0);
                        let pw = sz.width.0.max(1) as u32;
                        let ph = sz.height.0.max(1) as u32;
                        let mut fake_params = std::collections::HashMap::new();
                        if let Some(c) = cols {
                            fake_params.insert("width".into(), c.to_string());
                        }
                        if let Some(r) = rows {
                            fake_params.insert("height".into(), r.to_string());
                        }
                        let (w_cols, h_rows) = resolve_iterm2_dimensions(
                            &fake_params,
                            pw,
                            ph,
                            self.cols,
                            self.rows,
                            self.cell_width,
                            self.cell_height,
                        );
                        self.place_inline_image(
                            kitty_id,
                            image,
                            w_cols,
                            h_rows,
                            pw,
                            ph,
                            true,
                            move_cursor,
                        );
                        cx.notify();
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn place_inline_image(
        &mut self,
        kitty_id: Option<u32>,
        render_image: Arc<RenderImage>,
        width_cols: usize,
        height_rows: usize,
        pixel_width: u32,
        pixel_height: u32,
        preserve_aspect_ratio: bool,
        move_cursor: bool,
    ) {
        let (anchor_abs_line, col) = {
            let mut guard = self.term.lock();
            let col = guard.grid().cursor.point.column.0;
            let mut anchor = guard.grid().history_size()
                + guard.grid().cursor.point.line.0.max(0) as usize;
            if move_cursor && height_rows > 1 {
                let mut parser: Processor = Processor::new();
                let lfs = vec![b'\n'; height_rows.saturating_sub(1)];
                parser.advance(&mut *guard, &lfs);
                let final_abs = guard.grid().history_size()
                    + guard.grid().cursor.point.line.0.max(0) as usize;
                anchor = final_abs.saturating_sub(height_rows.saturating_sub(1));
            }
            (anchor, col)
        };

        let (frame_delays_ms, total_duration_ms) = compute_frame_schedule(&render_image);
        let id = self.next_image_id;
        self.next_image_id = self.next_image_id.wrapping_add(1).max(1);

        self.inline_images.push(InlineImagePlacement {
            id,
            kitty_id,
            anchor_abs_line,
            col,
            width_cols,
            height_rows,
            pixel_width,
            pixel_height,
            preserve_aspect_ratio,
            render_image,
            frame_delays_ms,
            total_duration_ms,
            started_at: Instant::now(),
        });

        while self.inline_images.len() > 64 {
            let evicted = self.inline_images.remove(0);
            self.retired_images.push(evicted.render_image);
        }
    }

    /// Embed a local GIF or image file directly at the current cursor position.
    pub fn embed_image_file(&mut self, path: &Path, cx: &mut Context<Self>) -> Result<()> {
        let image = load_image_from_path(path, Some(cx.svg_renderer()))?;
        let sz = image.size(0);
        let pw = sz.width.0.max(1) as u32;
        let ph = sz.height.0.max(1) as u32;
        let (w_cols, h_rows) = resolve_iterm2_dimensions(
            &std::collections::HashMap::new(),
            pw,
            ph,
            self.cols,
            self.rows,
            self.cell_width,
            self.cell_height,
        );
        self.place_inline_image(None, image, w_cols, h_rows, pw, ph, true, true);
        self.write_bytes(b"\r\n".to_vec());
        cx.notify();
        Ok(())
    }

    pub fn inline_images(&self) -> &[InlineImagePlacement] {
        &self.inline_images
    }

    pub fn take_retired_images(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.retired_images)
    }

    pub fn term(&self) -> &Arc<FairMutex<Term<EventProxy>>> {
        &self.term
    }

    pub fn write_bytes(&self, bytes: Vec<u8>) {
        if !bytes.is_empty() {
            let _ = self.sender.send(Msg::Input(Cow::Owned(bytes)));
        }
    }

    pub fn handle_keystroke(&mut self, ks: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        let mode = {
            let mut guard = self.term.lock();
            if guard.grid().display_offset() > 0 {
                guard.scroll_display(Scroll::Bottom);
            }
            *guard.mode()
        };
        if let Some(bytes) = encode_keystroke(ks, mode, self.option_as_meta) {
            self.write_bytes(bytes.clone());
            cx.emit(TerminalNotification::UserInput(bytes));
            cx.notify();
            true
        } else {
            false
        }
    }

    pub fn paste(&mut self, text: &str, cx: &mut Context<Self>) {
        let mode = *self.term.lock().mode();
        let bytes = encode_paste(text, mode);
        self.write_bytes(bytes.clone());
        cx.emit(TerminalNotification::ClipboardUsed(text.to_string()));
        cx.emit(TerminalNotification::UserInput(bytes));
        cx.notify();
    }

    fn record_mark_at_cursor(&mut self) {
        let line = {
            let guard = self.term.lock();
            guard.grid().cursor.point.line.0
        };
        if self.marks.last().copied() != Some(line) {
            self.marks.push(line);
            if self.marks.len() > 500 {
                self.marks.remove(0);
            }
        }
    }

    /// Drop a manual bookmark at the current cursor line (`Cmd+Shift+M`).
    pub fn add_mark(&mut self, cx: &mut Context<Self>) {
        self.record_mark_at_cursor();
        cx.emit(TerminalNotification::MarkAdded);
        cx.notify();
    }

    /// Jump to the previous (`delta < 0`) or next (`delta > 0`) prompt/manual mark (`Cmd+Shift+Up/Down`).
    pub fn jump_mark(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.marks.is_empty() {
            return;
        }
        let target_line = {
            let guard = self.term.lock();
            let grid = guard.grid();
            let cur_top_line = -(grid.display_offset() as i32);
            if delta < 0 {
                self.marks
                    .iter()
                    .rev()
                    .find(|&&m| m < cur_top_line)
                    .copied()
            } else {
                self.marks
                    .iter()
                    .find(|&&m| m > cur_top_line)
                    .copied()
            }
        };
        if let Some(line) = target_line {
            self.scroll_to_line(line, cx);
        } else if delta > 0 {
            self.term.lock().scroll_display(Scroll::Bottom);
            cx.notify();
        }
    }

    /// Clear scrollback history and redraw prompt (`Cmd+K`).
    pub fn clear_scrollback(&mut self, cx: &mut Context<Self>) {
        {
            let mut guard = self.term.lock();
            guard.grid_mut().clear_history();
            guard.scroll_display(Scroll::Bottom);
        }
        for img in self.inline_images.drain(..) {
            self.retired_images.push(img.render_image);
        }
        // Send Ctrl+L so the shell redraws a clean prompt at the top.
        self.write_bytes(vec![0x0c]);
        cx.notify();
    }

    /// Select all text in scrollback + visible screen (`Cmd+A`).
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        {
            let mut guard = self.term.lock();
            let grid = guard.grid();
            let top = grid.topmost_line();
            let bottom = grid.bottommost_line();
            let last_col = Column(grid.columns().saturating_sub(1));
            let mut sel = Selection::new(SelectionType::Lines, TermPoint::new(top, Column(0)), Side::Left);
            sel.update(TermPoint::new(bottom, last_col), Side::Right);
            guard.selection = Some(sel);
        }
        cx.notify();
    }

    /// Case-insensitive search across scrollback history and visible screen.
    pub fn search(&self, query: &str) -> Vec<SearchMatch> {
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let guard = self.term.lock();
        let grid = guard.grid();
        let top = grid.topmost_line().0;
        let bottom = grid.bottommost_line().0;
        let cols = grid.columns();
        let mut matches = Vec::new();

        for line_i in top..=bottom {
            let row = &grid[Line(line_i)];
            let mut text = String::with_capacity(cols);
            let mut byte_to_col = Vec::with_capacity(cols);
            for col in 0..cols {
                let ch = row[Column(col)].c;
                let c = if ch == '\0' { ' ' } else { ch };
                let lower = c.to_ascii_lowercase();
                let start_b = text.len();
                text.push(lower);
                for _ in start_b..text.len() {
                    byte_to_col.push(col);
                }
            }
            let mut offset = 0;
            while let Some(pos) = text[offset..].find(&q) {
                let b_start = offset + pos;
                let b_end = b_start + q.len();
                if let (Some(&col_start), Some(&col_end_inc)) =
                    (byte_to_col.get(b_start), byte_to_col.get(b_end.saturating_sub(1)))
                {
                    matches.push(SearchMatch {
                        line: line_i,
                        col_start,
                        col_end: col_end_inc + 1,
                    });
                }
                offset = b_end;
            }
        }
        matches
    }

    /// Extract the output text of the most recent shell command (via OSC 133 C/D marks).
    pub fn last_command_output(&self) -> Option<String> {
        let guard = self.term.lock();
        let grid = guard.grid();
        let h_now = grid.history_size();
        let (start_line, end_line) = if let Some(((h0, l0), (h1, l1))) = self.last_cmd_range {
            (
                l0 - (h_now.saturating_sub(h0) as i32) + 1,
                l1 - (h_now.saturating_sub(h1) as i32),
            )
        } else if let Some((h0, l0)) = self.cmd_exec_pos {
            (
                l0 - (h_now.saturating_sub(h0) as i32) + 1,
                grid.cursor.point.line.0,
            )
        } else {
            return None;
        };

        let top = grid.topmost_line().0;
        let bottom = grid.bottommost_line().0;
        let from = start_line.clamp(top, bottom);
        let to = end_line.clamp(top, bottom);
        if from > to {
            return None;
        }

        let cols = grid.columns();
        let mut lines: Vec<String> = Vec::with_capacity((to - from + 1) as usize);
        for line_i in from..=to {
            let row = &grid[Line(line_i)];
            let mut s = String::with_capacity(cols);
            for col in 0..cols {
                let ch = row[Column(col)].c;
                s.push(if ch == '\0' { ' ' } else { ch });
            }
            lines.push(s.trim_end().to_string());
        }
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        let joined = lines.join("\n");
        if joined.trim().is_empty() {
            None
        } else {
            Some(joined)
        }
    }

    /// Return the text of the current cursor line (used by output triggers).
    pub fn current_line_text(&self) -> String {
        let guard = self.term.lock();
        let grid = guard.grid();
        let cur_line = grid.cursor.point.line.0;
        let cols = grid.columns();
        let row = &grid[Line(cur_line)];
        let mut text = String::with_capacity(cols);
        for c in 0..cols {
            let ch = row[Column(c)].c;
            text.push(if ch == '\0' { ' ' } else { ch });
        }
        text.trim().to_string()
    }

    /// Scroll the terminal so `line` (grid line index) is visible near the center.
    pub fn scroll_to_line(&mut self, line: i32, cx: &mut Context<Self>) {
        let mut guard = self.term.lock();
        let screen_lines = guard.grid().screen_lines() as i32;
        let cur_offset = guard.grid().display_offset() as i32;
        let target_offset = (-line + screen_lines / 2).max(0);
        let delta = target_offset - cur_offset;
        if delta != 0 {
            guard.scroll_display(Scroll::Delta(delta));
        }
        drop(guard);
        cx.notify();
    }

    fn capture_replay_frame(&mut self) {
        self.last_replay_capture = Instant::now();
        let guard = self.term.lock();
        let grid = guard.grid();
        let cols = grid.columns();
        let rows = grid.screen_lines();
        let mut frame = String::with_capacity(rows * 32);
        let mut line_buf = String::with_capacity(cols);
        for r in 0..rows {
            if r > 0 {
                frame.push('\n');
            }
            let line = &grid[Line(r as i32)];
            line_buf.clear();
            for c in 0..cols {
                let ch = line[Column(c)].c;
                line_buf.push(if ch == '\0' { ' ' } else { ch });
            }
            frame.push_str(line_buf.trim_end());
        }
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        frame.hash(&mut hasher);
        let h = hasher.finish();
        if h != self.last_replay_hash {
            self.last_replay_hash = h;
            if self.replay_frames.len() >= 20 {
                self.replay_frames.pop_front();
            }
            frame.shrink_to_fit();
            self.replay_frames.push_back(frame);
        }
    }

    /// Snapshot recent screen frames for Instant Replay scrubbing.
    pub fn replay_frames(&self) -> Vec<Vec<String>> {
        self.replay_frames
            .iter()
            .map(|f| f.split('\n').map(str::to_string).collect())
            .collect()
    }

    /// Extract an `http://` or `https://` URL under `(col, row)` on the visible screen.
    pub fn url_at(&self, col: usize, row: usize) -> Option<String> {
        match self.link_at(col, row) {
            Some(TerminalLink::Url(u)) => Some(u),
            _ => None,
        }
    }

    /// Extract a clickable URL or existing `file[:line[:col]]` under `(col, row)`.
    pub fn link_at(&self, col: usize, row: usize) -> Option<TerminalLink> {
        self.link_span_at(col, row).map(|(_, _, link)| link)
    }

    /// Extract `(col_start, col_end_exclusive, link)` under `(col, row)` on the visible screen.
    pub fn link_span_at(&self, col: usize, row: usize) -> Option<(usize, usize, TerminalLink)> {
        let guard = self.term.lock();
        let grid = guard.grid();
        let display_offset = grid.display_offset() as i32;
        let line_idx = row as i32 - display_offset;
        if line_idx < grid.topmost_line().0 || line_idx > grid.bottommost_line().0 {
            return None;
        }
        let cols = grid.columns();
        let line = &grid[Line(line_idx)];
        let mut text = String::with_capacity(cols);
        for c in 0..cols {
            let ch = line[Column(c)].c;
            text.push(if ch == '\0' { ' ' } else { ch });
        }
        drop(guard);
        let (start, end) = token_span_at_col(&text, col)?;
        if let Some(url) = extract_url_at_col(&text, col) {
            return Some((start, end, TerminalLink::Url(url)));
        }
        extract_file_link_at_col(&text, col, self.cwd.as_deref())
            .map(|link| (start, end, link))
    }

    pub fn copy_selection(&self) -> Option<String> {
        let guard = self.term.lock();
        guard.selection_to_string().filter(|s| !s.is_empty())
    }

    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.term.lock().selection = None;
        cx.notify();
    }

    pub fn start_selection(&mut self, col: usize, row: usize, kind: SelectionType, cx: &mut Context<Self>) {
        let mut guard = self.term.lock();
        let display_offset = guard.grid().display_offset() as i32;
        let point = TermPoint::new(Line(row as i32 - display_offset), Column(col));
        guard.selection = Some(Selection::new(kind, point, Side::Left));
        cx.notify();
    }

    pub fn update_selection(&mut self, col: usize, row: usize, cx: &mut Context<Self>) {
        let mut guard = self.term.lock();
        let display_offset = guard.grid().display_offset() as i32;
        let point = TermPoint::new(Line(row as i32 - display_offset), Column(col));
        if let Some(ref mut sel) = guard.selection {
            sel.update(point, Side::Right);
        }
        cx.notify();
    }

    pub fn scroll_lines(&mut self, delta: i32, cx: &mut Context<Self>) {
        if delta != 0 {
            self.term.lock().scroll_display(Scroll::Delta(delta));
            cx.notify();
        }
    }

    /// Forward a mouse event to the PTY if the terminal app requested mouse reporting.
    /// Returns `true` if consumed by the app (so caller should skip local selection/scrollback).
    pub fn report_mouse(
        &self,
        kind: MouseEventKind,
        col: usize,
        row: usize,
        shift: bool,
        alt: bool,
        ctrl: bool,
    ) -> bool {
        let mode = *self.term.lock().mode();
        if let Some(bytes) = encode_mouse(kind, col, row, shift, alt, ctrl, mode) {
            self.write_bytes(bytes);
            true
        } else {
            false
        }
    }

    pub fn resize(&mut self, cols: usize, rows: usize, cell_width: u16, cell_height: u16) {
        let cols = cols.max(2);
        let rows = rows.max(1);
        if cols == self.cols
            && rows == self.rows
            && cell_width == self.cell_width
            && cell_height == self.cell_height
        {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.cell_width = cell_width;
        self.cell_height = cell_height;

        self.term.lock().resize(GridSize { cols, rows });
        let _ = self.sender.send(Msg::Resize(WindowSize {
            num_lines: rows as u16,
            num_cols: cols as u16,
            cell_width,
            cell_height,
        }));
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.sender.send(Msg::Shutdown);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalLink {
    Url(String),
    FilePath {
        path: PathBuf,
        line: Option<usize>,
        col: Option<usize>,
    },
}

fn token_span_at_col(line: &str, col: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = line.chars().collect();
    if col >= chars.len() || chars[col].is_whitespace() {
        return None;
    }
    let mut start = col;
    while start > 0 && !chars[start - 1].is_whitespace() {
        start -= 1;
    }
    let mut end = col + 1;
    while end < chars.len() && !chars[end].is_whitespace() {
        end += 1;
    }
    while start < end && matches!(chars[start], '(' | '[' | '<' | '"' | '\'') {
        start += 1;
    }
    while end > start && matches!(chars[end - 1], ')' | ']' | '>' | '"' | '\'' | '.' | ',' | ';') {
        end -= 1;
    }
    (start < end).then_some((start, end))
}

pub fn extract_file_link_at_col(line: &str, col: usize, cwd: Option<&str>) -> Option<TerminalLink> {
    let chars: Vec<char> = line.chars().collect();
    if col >= chars.len() || chars[col].is_whitespace() {
        return None;
    }
    let mut start = col;
    while start > 0 && !chars[start - 1].is_whitespace() {
        start -= 1;
    }
    let mut end = col + 1;
    while end < chars.len() && !chars[end].is_whitespace() {
        end += 1;
    }
    let token: String = chars[start..end].iter().collect();
    let cleaned = token
        .trim_start_matches(['(', '[', '<', '"', '\''])
        .trim_end_matches([')', ']', '>', '"', '\'', '.', ',', ';']);
    if cleaned.is_empty() || cleaned.contains("://") {
        return None;
    }

    // Parse optional :line[:col] suffix.
    let mut path_part = cleaned;
    let mut line_num: Option<usize> = None;
    let mut col_num: Option<usize> = None;
    if let Some((prefix, last)) = cleaned.rsplit_once(':')
        && let Ok(n1) = last.parse::<usize>()
    {
        if let Some((prefix2, mid)) = prefix.rsplit_once(':')
            && let Ok(n0) = mid.parse::<usize>()
        {
            path_part = prefix2;
            line_num = Some(n0);
            col_num = Some(n1);
        } else {
            path_part = prefix;
            line_num = Some(n1);
        }
    }

    if !path_part.contains('/') && !path_part.contains('.') {
        return None;
    }

    let expanded = if let Some(rest) = path_part.strip_prefix("~/") {
        let home = std::env::var("HOME").unwrap_or_default();
        PathBuf::from(home).join(rest)
    } else {
        let p = Path::new(path_part);
        if p.is_absolute() {
            p.to_path_buf()
        } else if let Some(base) = cwd {
            Path::new(base).join(p)
        } else {
            p.to_path_buf()
        }
    };

    if expanded.exists() {
        Some(TerminalLink::FilePath {
            path: expanded,
            line: line_num,
            col: col_num,
        })
    } else {
        None
    }
}

pub fn extract_url_at_col(line: &str, col: usize) -> Option<String> {
    let chars: Vec<char> = line.chars().collect();
    if col >= chars.len() || chars[col].is_whitespace() {
        return None;
    }
    let mut start = col;
    while start > 0 && !chars[start - 1].is_whitespace() {
        start -= 1;
    }
    let mut end = col + 1;
    while end < chars.len() && !chars[end].is_whitespace() {
        end += 1;
    }
    let token: String = chars[start..end].iter().collect();
    let cleaned = token
        .trim_start_matches(['(', '[', '<', '"', '\''])
        .trim_end_matches([')', ']', '>', '"', '\'', '.', ',', ';', ':']);
    if cleaned.starts_with("https://") || cleaned.starts_with("http://") {
        Some(cleaned.to_string())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::term::{Config as TermConfig, Term};
    use alacritty_terminal::vte::ansi::Processor;

    use super::*;

    #[test]
    fn feeds_fish_session_into_term_grid() {
        let (tx, _rx) = smol::channel::unbounded();
        let proxy = EventProxy::new(tx);
        let mut term = Term::new(TermConfig::default(), &GridSize { cols: 40, rows: 10 }, proxy);
        let mut parser: Processor = Processor::new();
        let sample = b"\x1b[32muser@mac\x1b[0m ~/proj> echo hello\r\nhello\r\n";
        parser.advance(&mut term, sample);

        let content = term.renderable_content();
        let mut lines = vec![String::new(); 3];
        for cell in content.display_iter {
            let row = cell.point.line.0;
            if (0..3).contains(&row) {
                lines[row as usize].push(cell.cell.c);
            }
        }
        assert!(lines[0].trim_end().starts_with("user@mac ~/proj> echo hello"));
        assert_eq!(lines[1].trim_end(), "hello");
    }

    #[test]
    fn extracts_urls_under_cursor_col() {
        let line = "See (https://example.com/docs/intro), for details.";
        assert_eq!(
            extract_url_at_col(line, 12).as_deref(),
            Some("https://example.com/docs/intro")
        );
        assert_eq!(extract_url_at_col(line, 1), None);
    }
}
