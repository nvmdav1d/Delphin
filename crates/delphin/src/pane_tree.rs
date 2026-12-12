//! Binary split tree of terminal panes with directional navigation, draggable dividers, and split headers.

use std::collections::HashMap;
use std::sync::OnceLock;

use delphin_agents::{AgentSession, AgentState};
use delphin_term::TerminalView;
use gpui::{AnyElement, Context, Entity, Hsla, MouseButton, div, prelude::*, px};

use crate::workspace::Workspace;

pub fn cached_home() -> Option<&'static str> {
    static HOME: OnceLock<Option<String>> = OnceLock::new();
    HOME.get_or_init(|| std::env::var("HOME").ok().filter(|s| !s.is_empty()))
        .as_deref()
}

pub fn cached_user() -> Option<&'static str> {
    static USER: OnceLock<Option<String>> = OnceLock::new();
    USER.get_or_init(|| std::env::var("USER").ok().filter(|s| !s.is_empty()))
        .as_deref()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitAxis {
    Vertical,   // side-by-side (left | right)
    Horizontal, // top / bottom
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusDir {
    Left,
    Right,
    Up,
    Down,
}

pub struct Tab {
    pub id: String,
    pub custom_title: Option<String>,
    pub root: PaneNode,
    pub active_pane: Entity<TerminalView>,
    pub zoomed: bool,
}

impl Tab {
    pub fn title(
        &self,
        pane_processes: &HashMap<String, String>,
        agents: Option<&delphin_agents::AgentRegistry>,
        cx: &gpui::App,
    ) -> String {
        if let Some(ref custom) = self.custom_title
            && !custom.trim().is_empty()
        {
            return custom.clone();
        }
        let term = self.active_pane.read(cx).terminal.read(cx);
        let agent_name = agents
            .and_then(|reg| reg.get(&term.pane_id))
            .map(|s| s.agent.display_name());
        let proc_name = pane_processes.get(&term.pane_id).map(String::as_str);
        compute_tab_title(
            agent_name,
            proc_name,
            term.cwd.as_deref(),
            &term.title,
            cached_home(),
            cached_user(),
        )
    }

    pub fn agent_state(
        &self,
        agents: &delphin_agents::AgentRegistry,
        cx: &gpui::App,
    ) -> Option<(delphin_ipc::AgentKind, AgentState)> {
        for leaf in self.root.leaves() {
            let pane_id = &leaf.read(cx).terminal.read(cx).pane_id;
            if let Some(sess) = agents.get(pane_id) {
                return Some((sess.agent, sess.state));
            }
        }
        None
    }
}

pub fn is_login_shell_name(name: &str) -> bool {
    let trimmed = name.trim_start_matches('-').to_ascii_lowercase();
    matches!(trimmed.as_str(), "fish" | "zsh" | "bash" | "sh" | "login")
}

/// Format a working directory into a concise tab/header label without ever showing the raw username for `$HOME`.
pub fn format_cwd_label(cwd: &str, home: Option<&str>) -> String {
    let trimmed = cwd.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_string();
    }
    if let Some(h) = home
        .map(|s| s.trim_end_matches('/'))
        .filter(|s| !s.is_empty())
    {
        if trimmed == h {
            return "~".to_string();
        }
        if let Some(rest) = trimmed.strip_prefix(h).and_then(|r| r.strip_prefix('/')) {
            // Direct child of home (e.g. `~/Desktop`, `~/Downloads`) -> `~/Desktop`.
            if !rest.contains('/') {
                return format!("~/{}", truncate_label(rest, 22));
            }
        }
    }
    let folder = trimmed.rsplit('/').find(|s| !s.is_empty()).unwrap_or("/");
    truncate_label(folder, 24)
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn is_generic_osc_title(
    title: &str,
    cwd: Option<&str>,
    home: Option<&str>,
    user: Option<&str>,
) -> bool {
    let t = title.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("delphin") || t == "~" || t == "/" {
        return true;
    }
    if is_login_shell_name(t) {
        return true;
    }
    if let Some(u) = user
        && !u.is_empty()
        && (t.eq_ignore_ascii_case(u) || t.starts_with(&format!("{u}@")))
    {
        return true;
    }
    if let Some(h) = home
        && !h.is_empty()
        && (t == h || t.contains(h))
    {
        return true;
    }
    if let Some(c) = cwd
        && !c.is_empty()
        && t == c
    {
        return true;
    }
    // Common fish default titles like "fish /Users/..." or "fish ~"
    if let Some((first, _)) = t.split_once(' ')
        && is_login_shell_name(first)
    {
        return true;
    }
    false
}

/// Pure tab title resolution:
/// 1. Active agent (`agy · proj` or `agy`)
/// 2. Foreground command (`cargo · proj` or `nvim`)
/// 3. Meaningful OSC title (non-shell, non-username)
/// 4. Smart folder label (`~`, `~/Desktop`, `proj`, `/`)
pub fn compute_tab_title(
    agent_name: Option<&str>,
    proc_name: Option<&str>,
    cwd: Option<&str>,
    osc_title: &str,
    home: Option<&str>,
    user: Option<&str>,
) -> String {
    let folder = cwd.map(|c| format_cwd_label(c, home));
    let non_home_folder = folder.as_deref().filter(|f| *f != "~");

    if let Some(agent) = agent_name {
        return match non_home_folder {
            Some(f) => format!("{agent} · {f}"),
            None => agent.to_string(),
        };
    }

    if let Some(proc) = proc_name
        .map(str::trim)
        .filter(|p| !p.is_empty() && !is_login_shell_name(p))
    {
        // If an app (e.g. nvim, ssh) set a descriptive OSC title, use it when concise.
        let osc = osc_title.trim();
        if !is_generic_osc_title(osc, cwd, home, user) {
            return truncate_label(osc, 26);
        }
        return match non_home_folder {
            Some(f) => format!("{proc} · {f}"),
            None => truncate_label(proc, 24),
        };
    }

    let osc = osc_title.trim();
    if !is_generic_osc_title(osc, cwd, home, user) {
        return truncate_label(osc, 26);
    }

    folder.unwrap_or_else(|| "~".to_string())
}

#[derive(Clone)]
pub enum PaneNode {
    Leaf(Entity<TerminalView>),
    Split {
        axis: SplitAxis,
        ratio: f32,
        first: Box<PaneNode>,
        second: Box<PaneNode>,
    },
}

#[derive(Clone, Copy)]
pub struct PaneChrome {
    pub fg: Hsla,
    pub accent: Hsla,
    pub show_headers: bool,
    pub is_split: bool,
    pub inactive_dim: f32,
    pub pane_gap: f32,
    pub pane_corner_radius: f32,
    pub compact_chrome: bool,
    pub spinner_char: &'static str,
}

impl PaneNode {
    pub fn leaves(&self) -> Vec<Entity<TerminalView>> {
        let mut out = Vec::new();
        self.collect_leaves(&mut out);
        out
    }

    pub fn leaf_count(&self) -> usize {
        match self {
            Self::Leaf(_) => 1,
            Self::Split { first, second, .. } => first.leaf_count() + second.leaf_count(),
        }
    }

    fn collect_leaves(&self, out: &mut Vec<Entity<TerminalView>>) {
        match self {
            Self::Leaf(v) => out.push(v.clone()),
            Self::Split { first, second, .. } => {
                first.collect_leaves(out);
                second.collect_leaves(out);
            }
        }
    }

    fn contains(&self, target: &Entity<TerminalView>) -> bool {
        match self {
            Self::Leaf(v) => v == target,
            Self::Split { first, second, .. } => first.contains(target) || second.contains(target),
        }
    }

    fn first_leaf(&self) -> Entity<TerminalView> {
        match self {
            Self::Leaf(v) => v.clone(),
            Self::Split { first, .. } => first.first_leaf(),
        }
    }

    fn last_leaf(&self) -> Entity<TerminalView> {
        match self {
            Self::Leaf(v) => v.clone(),
            Self::Split { second, .. } => second.last_leaf(),
        }
    }

    /// Find the nearest neighbor pane in `dir` from `active`.
    pub fn neighbor_in_direction(
        &self,
        active: &Entity<TerminalView>,
        dir: FocusDir,
    ) -> Option<Entity<TerminalView>> {
        let Self::Split {
            axis,
            first,
            second,
            ..
        } = self
        else {
            return None;
        };

        let in_first = first.contains(active);
        let in_second = second.contains(active);
        if !in_first && !in_second {
            return None;
        }

        if in_first && let Some(found) = first.neighbor_in_direction(active, dir) {
            return Some(found);
        }
        if in_second && let Some(found) = second.neighbor_in_direction(active, dir) {
            return Some(found);
        }

        match (*axis, dir, in_first) {
            (SplitAxis::Vertical, FocusDir::Right, true) => Some(second.first_leaf()),
            (SplitAxis::Vertical, FocusDir::Left, false) => Some(first.last_leaf()),
            (SplitAxis::Horizontal, FocusDir::Down, true) => Some(second.first_leaf()),
            (SplitAxis::Horizontal, FocusDir::Up, false) => Some(first.last_leaf()),
            _ => None,
        }
    }

    /// Fraction of the total container along `target_axis` occupied by the split node at `path`.
    pub fn ratio_span_for_path(&self, path: &[bool], target_axis: SplitAxis) -> f32 {
        let Self::Split {
            axis,
            ratio,
            first,
            second,
        } = self
        else {
            return 1.0;
        };
        let Some((&go_second, rest)) = path.split_first() else {
            return 1.0;
        };
        let factor = if *axis == target_axis {
            if go_second { 1.0 - *ratio } else { *ratio }
        } else {
            1.0
        };
        let child_span = if go_second {
            second.ratio_span_for_path(rest, target_axis)
        } else {
            first.ratio_span_for_path(rest, target_axis)
        };
        (factor * child_span).max(0.1)
    }

    /// Adjust the split ratio at `path` (sequence of `false`=first, `true`=second).
    pub fn adjust_ratio(&mut self, path: &[bool], delta: f32) {
        if let Self::Split {
            ratio,
            first,
            second,
            ..
        } = self
        {
            match path.split_first() {
                None => *ratio = (*ratio + delta).clamp(0.15, 0.85),
                Some((false, rest)) => first.adjust_ratio(rest, delta),
                Some((true, rest)) => second.adjust_ratio(rest, delta),
            }
        }
    }

    /// Reset the split ratio at `path` back to 0.5.
    pub fn reset_ratio(&mut self, path: &[bool]) {
        if let Self::Split {
            ratio,
            first,
            second,
            ..
        } = self
        {
            match path.split_first() {
                None => *ratio = 0.5,
                Some((false, rest)) => first.reset_ratio(rest),
                Some((true, rest)) => second.reset_ratio(rest),
            }
        }
    }

    /// Reset all split ratios in this tree to 0.5.
    pub fn equalize(&mut self) {
        if let Self::Split {
            ratio,
            first,
            second,
            ..
        } = self
        {
            *ratio = 0.5;
            first.equalize();
            second.equalize();
        }
    }

    /// Adjust the nearest ancestor split matching `axis` containing `target`.
    pub fn resize_pane_in_direction(
        &mut self,
        target: &Entity<TerminalView>,
        target_axis: SplitAxis,
        delta: f32,
    ) -> bool {
        let Self::Split {
            axis,
            ratio,
            first,
            second,
        } = self
        else {
            return false;
        };
        let in_first = first.contains(target);
        let in_second = second.contains(target);
        if !in_first && !in_second {
            return false;
        }
        if in_first && first.resize_pane_in_direction(target, target_axis, delta) {
            return true;
        }
        if in_second && second.resize_pane_in_direction(target, target_axis, delta) {
            return true;
        }
        if *axis == target_axis {
            *ratio = (*ratio + delta).clamp(0.15, 0.85);
            return true;
        }
        false
    }

    pub fn split_target(
        &mut self,
        target: &Entity<TerminalView>,
        new_view: Entity<TerminalView>,
        axis: SplitAxis,
    ) -> bool {
        match self {
            Self::Leaf(v) if v == target => {
                let old = v.clone();
                *self = Self::Split {
                    axis,
                    ratio: 0.5,
                    first: Box::new(Self::Leaf(old)),
                    second: Box::new(Self::Leaf(new_view)),
                };
                true
            }
            Self::Leaf(_) => false,
            Self::Split { first, second, .. } => {
                first.split_target(target, new_view.clone(), axis)
                    || second.split_target(target, new_view, axis)
            }
        }
    }

    /// Remove `target` from the tree. Returns `None` if this was the last leaf.
    pub fn remove_target(self, target: &Entity<TerminalView>) -> Option<Self> {
        match self {
            Self::Leaf(v) => {
                if &v == target {
                    None
                } else {
                    Some(Self::Leaf(v))
                }
            }
            Self::Split {
                axis,
                ratio,
                first,
                second,
            } => match (first.remove_target(target), second.remove_target(target)) {
                (None, None) => None,
                (Some(only), None) | (None, Some(only)) => Some(only),
                (Some(f), Some(s)) => Some(Self::Split {
                    axis,
                    ratio,
                    first: Box::new(f),
                    second: Box::new(s),
                }),
            },
        }
    }

    pub fn render_tree(
        &self,
        active: &Entity<TerminalView>,
        chrome: PaneChrome,
        agent_map: &HashMap<String, AgentSession>,
        path: Vec<bool>,
        cx: &mut Context<Workspace>,
    ) -> AnyElement {
        let PaneChrome {
            fg,
            accent,
            show_headers,
            is_split,
            inactive_dim,
            pane_gap,
            pane_corner_radius,
            compact_chrome,
            spinner_char,
        } = chrome;
        match self {
            Self::Leaf(view) => {
                let is_active = view == active;
                let clicked_view = view.clone();
                let split_v_view = view.clone();
                let split_h_view = view.clone();
                let close_view = view.clone();

                let term = view.read(cx).terminal.read(cx);
                let pane_id = term.pane_id.clone();
                let pane_label = term
                    .cwd
                    .as_deref()
                    .map(|p| format_cwd_label(p, cached_home()))
                    .unwrap_or_else(|| term.title.clone());
                let is_light = fg.l < 0.5;
                let agent_badge = agent_map.get(&pane_id).map(|sess| {
                    let dot_color = match (sess.state, is_light) {
                        (AgentState::Detected, true) => delphin_term::hex(0x179299),
                        (AgentState::Detected, false) => delphin_term::hex(0x94e2d5),
                        (AgentState::Working, true) => delphin_term::hex(0x1e66f5),
                        (AgentState::Working, false) => delphin_term::hex(0x89b4fa),
                        (AgentState::NeedsInput, true) => delphin_term::hex(0xdf8e1d),
                        (AgentState::NeedsInput, false) => delphin_term::hex(0xfab387),
                        (AgentState::Done, true) => delphin_term::hex(0x40a02b),
                        (AgentState::Done, false) => delphin_term::hex(0xa6e3a1),
                    };
                    let mut text = match sess.state {
                        AgentState::Working => {
                            format!("{spinner_char} {}", sess.agent.display_name())
                        }
                        _ => sess.agent.display_name().to_string(),
                    };
                    if let Some(ref tool) = sess.current_tool {
                        text.push_str(&format!(" · {tool}"));
                    }
                    div()
                        .flex_shrink_0()
                        .max_w(px(150.0))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(dot_color.opacity(if is_light { 0.14 } else { 0.18 }))
                        .text_xs()
                        .text_color(dot_color)
                        .child(text)
                });

                let header = show_headers.then(|| {
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .h(px(if compact_chrome { 20.0 } else { 24.0 }))
                        .px_2p5()
                        .bg(if is_active {
                            fg.opacity(0.06)
                        } else {
                            fg.opacity(0.02)
                        })
                        .border_b_1()
                        .border_color(if is_active {
                            accent.opacity(0.45)
                        } else {
                            fg.opacity(0.08)
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .w(px(6.0))
                                        .h(px(6.0))
                                        .rounded_full()
                                        .bg(if is_active { accent } else { fg.opacity(0.25) }),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_xs()
                                        .font_weight(if is_active {
                                            gpui::FontWeight::MEDIUM
                                        } else {
                                            gpui::FontWeight::NORMAL
                                        })
                                        .text_color(if is_active { fg } else { fg.opacity(0.62) })
                                        .child(pane_label),
                                )
                                .children(agent_badge),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(
                                    div()
                                        .id(gpui::SharedString::from(format!("ph-sv-{pane_id}")))
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(fg.opacity(0.65))
                                        .hover(|s| s.bg(fg.opacity(0.12)).text_color(fg))
                                        .child("◫")
                                        .on_click(cx.listener(move |ws, _, window, cx| {
                                            cx.stop_propagation();
                                            ws.split_pane(
                                                split_v_view.clone(),
                                                SplitAxis::Vertical,
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    div()
                                        .id(gpui::SharedString::from(format!("ph-sh-{pane_id}")))
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(fg.opacity(0.65))
                                        .hover(|s| s.bg(fg.opacity(0.12)).text_color(fg))
                                        .child("⬓")
                                        .on_click(cx.listener(move |ws, _, window, cx| {
                                            cx.stop_propagation();
                                            ws.split_pane(
                                                split_h_view.clone(),
                                                SplitAxis::Horizontal,
                                                window,
                                                cx,
                                            );
                                        })),
                                )
                                .child(
                                    div()
                                        .id(gpui::SharedString::from(format!("ph-x-{pane_id}")))
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_sm()
                                        .cursor_pointer()
                                        .text_xs()
                                        .text_color(fg.opacity(0.65))
                                        .hover(|s| s.bg(fg.opacity(0.12)).text_color(fg))
                                        .child("×")
                                        .on_click(cx.listener(move |ws, _, window, cx| {
                                            cx.stop_propagation();
                                            ws.close_pane_view(close_view.clone(), window, cx);
                                        })),
                                ),
                        )
                });

                let dim_base = if is_light {
                    gpui::white()
                } else {
                    gpui::black()
                };
                let dim_overlay = (is_split && !is_active && inactive_dim > 0.005).then(|| {
                    div()
                        .absolute()
                        .inset_0()
                        .bg(dim_base.opacity(inactive_dim.clamp(0.0, 0.55)))
                });

                let half_gap = if is_split {
                    (pane_gap * 0.5).clamp(0.0, 10.0)
                } else {
                    0.0
                };
                let radius = if is_split || pane_corner_radius > 0.0 {
                    pane_corner_radius.clamp(0.0, 16.0)
                } else {
                    0.0
                };

                let pane_inner = div()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .w_full()
                    .h_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .when(radius > 0.5, |el| {
                        el.rounded(px(radius))
                            .border_1()
                            .border_color(if is_active {
                                accent.opacity(0.45)
                            } else {
                                fg.opacity(0.1)
                            })
                    })
                    .when(is_split && !show_headers && radius <= 0.5, |el| {
                        el.border_t_2().border_color(if is_active {
                            accent.opacity(0.75)
                        } else {
                            gpui::transparent_black()
                        })
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |ws, _, _, cx| {
                            ws.set_active_pane(clicked_view.clone(), cx);
                        }),
                    )
                    .children(header)
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .w_full()
                            .overflow_hidden()
                            .child(view.clone())
                            .children(dim_overlay),
                    );

                if half_gap > 0.5 {
                    div()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .w_full()
                        .h_full()
                        .flex()
                        .p(px(half_gap))
                        .child(pane_inner)
                        .into_any_element()
                } else {
                    pane_inner.into_any_element()
                }
            }
            Self::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let mut left_path = path.clone();
                left_path.push(false);
                let mut right_path = path.clone();
                right_path.push(true);

                let first_el = first.render_tree(active, chrome, agent_map, left_path, cx);
                let second_el = second.render_tree(active, chrome, agent_map, right_path, cx);
                let pct1 = (*ratio * 100.0).clamp(15.0, 85.0);
                let pct2 = 100.0 - pct1;
                let div_id = gpui::SharedString::from(format!(
                    "split-div-{}",
                    path.iter()
                        .map(|b| if *b { '1' } else { '0' })
                        .collect::<String>()
                ));
                let drag_axis = *axis;
                let drag_path = path;

                match axis {
                    SplitAxis::Vertical => div()
                        .flex()
                        .flex_row()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .w_full()
                        .h_full()
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .min_w_0()
                                .min_h_0()
                                .flex_basis(gpui::relative(pct1 / 100.0))
                                .flex_grow(pct1)
                                .flex_shrink(1.0)
                                .overflow_hidden()
                                .child(first_el),
                        )
                        .child(
                            div()
                                .id(div_id)
                                .flex_shrink_0()
                                .w(px(4.0))
                                .h_full()
                                .cursor_col_resize()
                                .bg(fg.opacity(0.12))
                                .hover(|s| s.bg(accent.opacity(0.65)))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |ws, ev: &gpui::MouseDownEvent, _, cx| {
                                        cx.stop_propagation();
                                        if ev.click_count == 2 {
                                            ws.reset_split_ratio(drag_path.clone(), cx);
                                        } else {
                                            ws.begin_split_drag(
                                                drag_path.clone(),
                                                drag_axis,
                                                ev.position,
                                            );
                                        }
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .h_full()
                                .min_w_0()
                                .min_h_0()
                                .flex_basis(gpui::relative(pct2 / 100.0))
                                .flex_grow(pct2)
                                .flex_shrink(1.0)
                                .overflow_hidden()
                                .child(second_el),
                        )
                        .into_any_element(),
                    SplitAxis::Horizontal => div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .w_full()
                        .h_full()
                        .overflow_hidden()
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .min_h_0()
                                .flex_basis(gpui::relative(pct1 / 100.0))
                                .flex_grow(pct1)
                                .flex_shrink(1.0)
                                .overflow_hidden()
                                .child(first_el),
                        )
                        .child(
                            div()
                                .id(div_id)
                                .flex_shrink_0()
                                .h(px(4.0))
                                .w_full()
                                .cursor_row_resize()
                                .bg(fg.opacity(0.12))
                                .hover(|s| s.bg(accent.opacity(0.65)))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |ws, ev: &gpui::MouseDownEvent, _, cx| {
                                        cx.stop_propagation();
                                        if ev.click_count == 2 {
                                            ws.reset_split_ratio(drag_path.clone(), cx);
                                        } else {
                                            ws.begin_split_drag(
                                                drag_path.clone(),
                                                drag_axis,
                                                ev.position,
                                            );
                                        }
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .min_h_0()
                                .flex_basis(gpui::relative(pct2 / 100.0))
                                .flex_grow(pct2)
                                .flex_shrink(1.0)
                                .overflow_hidden()
                                .child(second_el),
                        )
                        .into_any_element(),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_smart_tab_titles_without_showing_username() {
        let home = Some("/Users/davidguenthner");
        let user = Some("davidguenthner");

        // Home directory shows "~", never the raw username.
        assert_eq!(
            compute_tab_title(None, Some("fish"), home, "davidguenthner", home, user),
            "~"
        );
        assert_eq!(
            compute_tab_title(
                None,
                Some("zsh"),
                home,
                "fish /Users/davidguenthner",
                home,
                user
            ),
            "~"
        );
        assert_eq!(
            compute_tab_title(None, None, Some("/"), "delphin", home, user),
            "/"
        );
        assert_eq!(
            compute_tab_title(
                None,
                Some("fish"),
                Some("/Users/davidguenthner/Desktop"),
                "delphin",
                home,
                user
            ),
            "~/Desktop"
        );
        assert_eq!(
            compute_tab_title(
                None,
                Some("fish"),
                Some("/Users/davidguenthner/Desktop/agy test project terminal/proj"),
                "delphin",
                home,
                user
            ),
            "proj"
        );

        // Active agent shows agent name (+ folder when not in home).
        assert_eq!(
            compute_tab_title(
                Some("agy"),
                Some("node"),
                Some("/Users/davidguenthner/Desktop/proj"),
                "delphin",
                home,
                user
            ),
            "agy · proj"
        );
        assert_eq!(
            compute_tab_title(Some("Claude"), Some("node"), home, "delphin", home, user),
            "Claude"
        );

        // Foreground command shows command + folder, or meaningful OSC title.
        assert_eq!(
            compute_tab_title(
                None,
                Some("cargo"),
                Some("/Users/davidguenthner/code/delphin"),
                "delphin",
                home,
                user
            ),
            "cargo · delphin"
        );
        assert_eq!(
            compute_tab_title(
                None,
                Some("nvim"),
                Some("/Users/davidguenthner/code/delphin"),
                "nvim main.rs",
                home,
                user
            ),
            "nvim main.rs"
        );
    }
}
