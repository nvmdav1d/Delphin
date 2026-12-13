//! Global-hotkey quick-terminal panel (top-anchored, borderless, persistent PTY, drag-resizable).

use std::cell::RefCell;
use std::rc::Rc;

use delphin_config::{default_config_path, update_config_file};
use delphin_term::{SpawnOptions, Terminal, TerminalNotification, TerminalStyle, TerminalView};
use gpui::{
    App, Bounds, Context, Entity, FocusHandle, Focusable, MouseButton, MouseMoveEvent,
    MouseUpEvent, Pixels, Render, Subscription, Window, WindowBackgroundAppearance, WindowBounds,
    WindowHandle, WindowKind, WindowOptions, div, point, prelude::*, px, size,
};

use crate::actions::{
    ClearScrollback, ClosePane, Copy, Paste, SelectAll, ToggleQuickTerminal, ZoomIn, ZoomOut,
    ZoomReset,
};

pub struct QuickTerminalView {
    pub view: Option<Entity<TerminalView>>,
    spawn_error: Option<String>,
    base_style: TerminalStyle,
    default_font_size: f32,
    focus_handle: FocusHandle,
    height_ratio: f32,
    display_height: Pixels,
    resizing: bool,
    drag_start_y: Pixels,
    drag_start_h: Pixels,
    state: Rc<RefCell<QuickState>>,
    _close_sub: Subscription,
    _exit_sub: Subscription,
}

impl Focusable for QuickTerminalView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl QuickTerminalView {
    fn hide_window(&mut self, window: &mut Window, cx: &mut App) {
        self.finish_resize(window);
        if let Some(view) = self.view.take() {
            let term = view.read(cx).terminal.clone();
            let imgs = term.update(cx, |t, _| {
                t.shutdown();
                t.take_all_images()
            });
            for img in imgs {
                let _ = window.drop_image(img);
            }
        }
        {
            let mut st = self.state.borrow_mut();
            st.visible = false;
            st.window = None;
            st.terminal = None;
            st.opening = false;
        }
        window.remove_window();
        delphin_macos::trim_memory();
    }

    fn finish_resize(&mut self, window: &mut Window) {
        if !self.resizing {
            return;
        }
        self.resizing = false;
        let dh = f32::from(self.display_height).max(400.0);
        let cur_h = f32::from(window.viewport_size().height);
        let ratio = (((cur_h / dh).clamp(0.2, 0.85)) * 100.0).round() / 100.0;
        self.height_ratio = ratio;
        let _ = update_config_file(
            &default_config_path(),
            &["quick_terminal", "height"],
            (ratio as f64).into(),
        );
    }

    fn on_mouse_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, _cx: &mut Context<Self>) {
        if !self.resizing {
            return;
        }
        if ev.pressed_button != Some(MouseButton::Left) {
            self.finish_resize(window);
            return;
        }
        let max_h = self.display_height * 0.85;
        let new_h = (self.drag_start_h + (ev.position.y - self.drag_start_y))
            .max(px(160.0))
            .min(max_h);
        let cur_w = window.viewport_size().width;
        window.resize(size(cur_w, new_h));
    }

    fn on_mouse_up(&mut self, _ev: &MouseUpEvent, window: &mut Window, _cx: &mut Context<Self>) {
        self.finish_resize(window);
    }
}

impl Render for QuickTerminalView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let style = self
            .view
            .as_ref()
            .map(|v| v.read(cx).style.clone())
            .unwrap_or_else(|| self.base_style.clone());
        let bg = style.palette.background.opacity(style.opacity);
        let fg = style.palette.foreground;
        let is_light = fg.l < 0.5;
        let danger = if is_light {
            style.palette.ansi[1]
        } else {
            delphin_term::hex(0xf38ba8)
        };

        let content = if let Some(ref view) = self.view {
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(view.clone())
                .into_any_element()
        } else {
            let msg = self
                .spawn_error
                .clone()
                .unwrap_or_else(|| "Unable to start quick terminal shell.".to_string());
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .p_5()
                .flex()
                .flex_col()
                .justify_center()
                .gap_1p5()
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(danger)
                        .child("Quick Terminal could not start"),
                )
                .child(div().text_xs().text_color(fg.opacity(0.75)).child(msg))
                .into_any_element()
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(bg)
            .key_context("Workspace")
            .track_focus(&self.focus_handle)
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_action(cx.listener(|this, _: &ClosePane, window, cx| {
                this.hide_window(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleQuickTerminal, window, cx| {
                this.hide_window(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ClearScrollback, _, cx| {
                if let Some(ref view) = this.view {
                    view.update(cx, |v, cx| {
                        v.terminal.update(cx, |t, cx| t.clear_scrollback(cx))
                    });
                }
            }))
            .on_action(cx.listener(|this, _: &Copy, _, cx| {
                if let Some(ref view) = this.view {
                    view.update(cx, |v, cx| v.copy(cx));
                }
            }))
            .on_action(cx.listener(|this, _: &Paste, _, cx| {
                if let Some(ref view) = this.view {
                    view.update(cx, |v, cx| v.paste(cx));
                }
            }))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                if let Some(ref view) = this.view {
                    view.update(cx, |v, cx| v.select_all(cx));
                }
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| {
                if let Some(ref view) = this.view {
                    view.update(cx, |v, cx| {
                        let mut st = v.style.clone();
                        st.font_size = (st.font_size + 1.0).clamp(9.0, 40.0);
                        v.set_style(st, cx);
                    });
                }
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| {
                if let Some(ref view) = this.view {
                    view.update(cx, |v, cx| {
                        let mut st = v.style.clone();
                        st.font_size = (st.font_size - 1.0).clamp(9.0, 40.0);
                        v.set_style(st, cx);
                    });
                }
            }))
            .on_action(cx.listener(|this, _: &ZoomReset, _, cx| {
                let reset_size = this.default_font_size;
                if let Some(ref view) = this.view {
                    view.update(cx, |v, cx| {
                        let mut st = v.style.clone();
                        st.font_size = reset_size;
                        v.set_style(st, cx);
                    });
                }
            }))
            .child(content)
            .child(
                div()
                    .id("quick-term-resize-grip")
                    .relative()
                    .flex_shrink_0()
                    .h(px(10.0))
                    .w_full()
                    .cursor_row_resize()
                    .bg(fg.opacity(0.05))
                    .border_t_1()
                    .border_b_1()
                    .border_color(fg.opacity(0.12))
                    .hover(|s| s.bg(fg.opacity(0.12)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(36.0))
                            .h(px(2.5))
                            .rounded_full()
                            .bg(fg.opacity(0.32)),
                    )
                    .child(
                        div()
                            .id("quick-term-close-btn")
                            .absolute()
                            .right(px(8.0))
                            .top(px(0.0))
                            .bottom(px(0.0))
                            .px_1p5()
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .text_xs()
                            .text_color(fg.opacity(0.55))
                            .hover(|s| s.text_color(fg).bg(fg.opacity(0.14)))
                            .child("×")
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.hide_window(window, cx);
                            })),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &gpui::MouseDownEvent, window, _| {
                            this.resizing = true;
                            this.drag_start_y = ev.position.y;
                            this.drag_start_h = window.viewport_size().height;
                        }),
                    ),
            )
    }
}

struct QuickState {
    window: Option<WindowHandle<QuickTerminalView>>,
    terminal: Option<Entity<Terminal>>,
    visible: bool,
    opening: bool,
}

#[derive(Clone)]
pub struct QuickTerminalController {
    state: Rc<RefCell<QuickState>>,
}

impl Default for QuickTerminalController {
    fn default() -> Self {
        Self::new()
    }
}

impl QuickTerminalController {
    pub fn new() -> Self {
        Self {
            state: Rc::new(RefCell::new(QuickState {
                window: None,
                terminal: None,
                visible: false,
                opening: false,
            })),
        }
    }

    pub fn apply_style(&self, style: TerminalStyle, cx: &mut App) {
        let handle = self.state.borrow().window;
        if let Some(h) = handle {
            let _ = h.update(cx, |qt, _, cx| {
                qt.default_font_size = style.font_size;
                qt.base_style = style.clone();
                if let Some(ref view) = qt.view {
                    view.update(cx, |v, cx| v.set_style(style, cx));
                }
            });
        }
    }

    pub fn toggle(
        &mut self,
        spawn_opts: SpawnOptions,
        style: TerminalStyle,
        height_ratio: f32,
        blur: bool,
        cx: &mut App,
    ) {
        {
            let mut st = self.state.borrow_mut();
            if st.opening {
                return;
            }
            if st.visible
                && let Some(handle) = st.window.take()
            {
                st.visible = false;
                st.terminal = None;
                drop(st);
                if handle
                    .update(cx, |qt, window, cx| {
                        qt.hide_window(window, cx);
                    })
                    .is_ok()
                {
                    return;
                }
                st = self.state.borrow_mut();
            }
            st.opening = true;
        }

        let (display_bounds, visible_bounds) = cx
            .primary_display()
            .map(|d| (d.bounds(), d.visible_bounds()))
            .unwrap_or_else(|| {
                let b = Bounds::new(point(px(0.0), px(0.0)), size(px(1440.0), px(900.0)));
                (b, b)
            });

        let safe_top = visible_bounds
            .origin
            .y
            .max(display_bounds.origin.y + px(38.0));
        let avail_h =
            (visible_bounds.origin.y + visible_bounds.size.height - safe_top).max(px(200.0));
        let clamped_ratio = height_ratio.clamp(0.2, 0.85);
        let h = (display_bounds.size.height * clamped_ratio).min(avail_h);
        let bounds = Bounds::new(
            point(visible_bounds.origin.x, safe_top),
            size(visible_bounds.size.width, h),
        );

        let bg_appearance = if blur {
            WindowBackgroundAppearance::Blurred
        } else if style.opacity < 0.999 {
            WindowBackgroundAppearance::Transparent
        } else {
            WindowBackgroundAppearance::Opaque
        };

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: None,
            kind: WindowKind::PopUp,
            window_background: bg_appearance,
            focus: true,
            show: true,
            ..Default::default()
        };

        let state = self.state.clone();
        let display_h = display_bounds.size.height;
        let default_font_size = style.font_size;
        let state_after = self.state.clone();
        let open_task = cx.open_window(options, move |window, cx| {
            let term = cx.new(|cx| match Terminal::spawn(spawn_opts.clone(), cx) {
                Ok(t) => t,
                Err(e) => {
                    eprintln!(
                        "delphin: quick terminal PTY spawn failed ({}): {e}",
                        spawn_opts.shell
                    );
                    let fallback = SpawnOptions {
                        shell: "/bin/sh".to_string(),
                        shell_args: vec!["-l".to_string()],
                        working_directory: None,
                        ..spawn_opts.clone()
                    };
                    Terminal::spawn(fallback, cx)
                        .expect("failed to spawn fallback /bin/sh quick terminal")
                }
            });
            state.borrow_mut().terminal = Some(term.clone());
            let base_style = style.clone();
            let exit_term = term.clone();
            let term_view = cx.new(|cx| TerminalView::new(term, style, cx));
            let focus_handle = cx.focus_handle();
            focus_handle.focus(window, cx);
            let close_state = state.clone();
            let close_sub = cx.observe_release(&term_view, move |_, _| {
                let mut st = close_state.borrow_mut();
                st.visible = false;
                st.window = None;
                st.terminal = None;
                st.opening = false;
            });
            cx.new(|cx| {
                let exit_sub = cx.subscribe_in(
                    &exit_term,
                    window,
                    |this: &mut QuickTerminalView, _, event, window, cx| {
                        if matches!(event, TerminalNotification::Exited(_)) {
                            this.hide_window(window, cx);
                        }
                    },
                );
                QuickTerminalView {
                    view: Some(term_view),
                    spawn_error: None,
                    base_style,
                    default_font_size,
                    focus_handle,
                    height_ratio: clamped_ratio,
                    display_height: display_h,
                    resizing: false,
                    drag_start_y: px(0.0),
                    drag_start_h: px(0.0),
                    state: state.clone(),
                    _close_sub: close_sub,
                    _exit_sub: exit_sub,
                }
            })
        });
        cx.spawn(async move |_| match open_task.await {
            Ok(handle) => {
                let mut st = state_after.borrow_mut();
                st.window = Some(handle);
                st.visible = true;
                st.opening = false;
            }
            Err(e) => {
                eprintln!("delphin: failed to open quick terminal window: {e}");
                let mut st = state_after.borrow_mut();
                st.visible = false;
                st.opening = false;
            }
        })
        .detach();
    }
}
