//! Global-hotkey quick-terminal panel (top-anchored, borderless, persistent PTY, drag-resizable).

use std::cell::RefCell;
use std::rc::Rc;

use delphin_config::{default_config_path, update_config_file};
use delphin_term::{SpawnOptions, Terminal, TerminalStyle, TerminalView};
use gpui::{
    App, Bounds, Context, Entity, FocusHandle, Focusable, MouseButton, MouseMoveEvent,
    MouseUpEvent, Pixels, Render, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle,
    WindowKind, WindowOptions, div, point, prelude::*, px, size,
};

use crate::actions::{
    ClearScrollback, ClosePane, Copy, Paste, SelectAll, ToggleQuickTerminal, ZoomIn, ZoomOut,
    ZoomReset,
};

pub struct QuickTerminalView {
    pub view: Entity<TerminalView>,
    focus_handle: FocusHandle,
    height_ratio: f32,
    display_height: Pixels,
    resizing: bool,
    drag_start_y: Pixels,
    drag_start_h: Pixels,
}

impl Focusable for QuickTerminalView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl QuickTerminalView {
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
        let style = self.view.read(cx).style.clone();
        let bg = style.palette.background.opacity(style.opacity);
        let fg = style.palette.foreground;
        let accent = style.palette.ansi[4];

        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(bg)
            .track_focus(&self.focus_handle)
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_action(cx.listener(|_, _: &ClosePane, window, _| {
                window.remove_window();
            }))
            .on_action(cx.listener(|_, _: &ToggleQuickTerminal, window, _| {
                window.remove_window();
            }))
            .on_action(cx.listener(|this, _: &ClearScrollback, _, cx| {
                this.view
                    .update(cx, |v, cx| v.terminal.update(cx, |t, cx| t.clear_scrollback(cx)));
            }))
            .on_action(cx.listener(|this, _: &Copy, _, cx| {
                this.view.update(cx, |v, cx| v.copy(cx));
            }))
            .on_action(cx.listener(|this, _: &Paste, _, cx| {
                this.view.update(cx, |v, cx| v.paste(cx));
            }))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                this.view.update(cx, |v, cx| v.select_all(cx));
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, _, cx| {
                this.view.update(cx, |v, cx| {
                    let mut st = v.style.clone();
                    st.font_size = (st.font_size + 1.0).clamp(9.0, 40.0);
                    v.set_style(st, cx);
                });
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, _, cx| {
                this.view.update(cx, |v, cx| {
                    let mut st = v.style.clone();
                    st.font_size = (st.font_size - 1.0).clamp(9.0, 40.0);
                    v.set_style(st, cx);
                });
            }))
            .on_action(cx.listener(|this, _: &ZoomReset, _, cx| {
                this.view.update(cx, |v, cx| {
                    let mut st = v.style.clone();
                    st.font_size = 14.0;
                    v.set_style(st, cx);
                });
            }))
            .child(div().flex_1().min_h_0().w_full().overflow_hidden().child(self.view.clone()))
            .child(
                div()
                    .id("quick-term-resize-grip")
                    .flex_shrink_0()
                    .h(px(6.0))
                    .w_full()
                    .cursor_row_resize()
                    .bg(fg.opacity(0.08))
                    .border_b_1()
                    .border_color(accent.opacity(0.45))
                    .hover(|s| s.bg(accent.opacity(0.35)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().w(px(36.0)).h(px(2.0)).rounded_full().bg(fg.opacity(0.3)))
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
            })),
        }
    }

    pub fn apply_style(&self, style: TerminalStyle, cx: &mut App) {
        let handle = self.state.borrow().window;
        if let Some(h) = handle {
            let _ = h.update(cx, |qt, _, cx| {
                qt.view.update(cx, |v, cx| v.set_style(style, cx));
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
            if st.visible
                && let Some(handle) = st.window.take()
            {
                st.visible = false;
                if handle
                    .update(cx, |_, window, _| {
                        window.remove_window();
                    })
                    .is_ok()
                {
                    return;
                }
            }
        }

        let display_bounds = cx
            .primary_display()
            .map(|d| d.bounds())
            .unwrap_or_else(|| Bounds::new(point(px(0.0), px(0.0)), size(px(1440.0), px(900.0))));

        let clamped_ratio = height_ratio.clamp(0.2, 0.85);
        let h = display_bounds.size.height * clamped_ratio;
        let bounds = Bounds::new(
            point(display_bounds.origin.x, display_bounds.origin.y + px(28.0)),
            size(display_bounds.size.width, h),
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

        let existing_term = self
            .state
            .borrow()
            .terminal
            .clone()
            .filter(|t| !t.read(cx).exited);
        let state = self.state.clone();
        let display_h = display_bounds.size.height;
        let open_task = cx.open_window(options, move |window, cx| {
            let term = existing_term.unwrap_or_else(|| {
                cx.new(|cx| {
                    Terminal::spawn(spawn_opts, cx).expect("failed to spawn quick terminal PTY")
                })
            });
            let view = cx.new(|cx| TerminalView::new(term, style, cx));
            let focus = view.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
            cx.new(|cx| QuickTerminalView {
                view,
                focus_handle: cx.focus_handle(),
                height_ratio: clamped_ratio,
                display_height: display_h,
                resizing: false,
                drag_start_y: px(0.0),
                drag_start_h: h,
            })
        });

        cx.spawn(async move |cx| {
            if let Ok(handle) = open_task.await {
                let mut st = state.borrow_mut();
                let _ = handle.update(cx, |qt, _, cx| {
                    st.terminal = Some(qt.view.read(cx).terminal.clone());
                });
                st.window = Some(handle);
                st.visible = true;
                cx.update(|cx| cx.activate(true));
            }
        })
        .detach();
    }
}
