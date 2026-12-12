//! Extra interactive overlays: Project Switcher (Cmd+Shift+O), Shell History (Ctrl+Cmd+R),
//! and Saved Workspace Layouts & Profiles (Cmd+Shift+L).

use std::collections::HashSet;
use std::path::PathBuf;

use gpui::{AnyElement, Context, Hsla, MouseButton, Pixels, div, prelude::*, px};

use crate::layouts::{SavedLayout, builtin_layout_templates};
use crate::palette::{fuzzy_matches, fuzzy_score};
use crate::projects::ProjectEntry;
use crate::shell_history::HistoryEntry;
use crate::workspace::Workspace;

pub struct OverlayPaletteColors {
    pub bg: Hsla,
    pub fg: Hsla,
    pub accent: Hsla,
    pub max_w: Pixels,
    pub max_h: Pixels,
}

fn kbd_hint(label: &str, fg: Hsla) -> AnyElement {
    div()
        .px_1p5()
        .py_0p5()
        .rounded_sm()
        .bg(fg.opacity(0.08))
        .border_1()
        .border_color(fg.opacity(0.12))
        .text_xs()
        .text_color(fg.opacity(0.7))
        .child(label.to_string())
        .into_any_element()
}

pub fn filter_projects<'a>(query: &str, projects: &'a [ProjectEntry]) -> Vec<&'a ProjectEntry> {
    if query.trim().is_empty() {
        return projects.iter().take(60).collect();
    }
    let mut scored: Vec<(u32, usize, &'a ProjectEntry)> = projects
        .iter()
        .enumerate()
        .filter_map(|(idx, p)| {
            let s1 = fuzzy_score(query, &p.name);
            let s2 = fuzzy_score(query, &p.display_path).map(|s| s + 25);
            let s3 = p
                .branch
                .as_deref()
                .and_then(|b| fuzzy_score(query, b).map(|s| s + 40));
            let best = [s1, s2, s3].into_iter().flatten().min()?;
            Some((best, idx, p))
        })
        .collect();
    scored.sort_by_key(|(s, idx, _)| (*s, *idx));
    scored.into_iter().take(60).map(|(_, _, p)| p).collect()
}

pub fn filter_history<'a>(query: &str, entries: &'a [HistoryEntry]) -> Vec<&'a HistoryEntry> {
    if query.trim().is_empty() {
        return entries.iter().take(60).collect();
    }
    let mut scored: Vec<(u32, usize, &'a HistoryEntry)> = entries
        .iter()
        .enumerate()
        .filter_map(|(idx, e)| fuzzy_score(query, &e.command).map(|s| (s, idx, e)))
        .collect();
    scored.sort_by_key(|(s, idx, _)| (*s, *idx));
    scored.into_iter().take(60).map(|(_, _, e)| e).collect()
}

pub fn combined_layouts(
    saved: &[SavedLayout],
    query: &str,
    base_cwd: Option<String>,
) -> Vec<(SavedLayout, bool)> {
    let mut all: Vec<(SavedLayout, bool)> = saved.iter().cloned().map(|l| (l, false)).collect();
    for tmpl in builtin_layout_templates(base_cwd) {
        all.push((tmpl, true));
    }
    if query.trim().is_empty() {
        return all;
    }
    all.into_iter()
        .filter(|(l, _)| fuzzy_matches(query, &l.name) || fuzzy_matches(query, &l.description))
        .collect()
}

pub fn render_project_switcher_modal(
    query: &str,
    projects: &[ProjectEntry],
    loading: bool,
    selected: usize,
    open_cwds: &HashSet<PathBuf>,
    colors: OverlayPaletteColors,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let OverlayPaletteColors {
        bg,
        fg,
        accent,
        max_w,
        max_h,
    } = colors;
    let filtered = filter_projects(query, projects);

    let mut rows = div()
        .id("proj-rows-scroll")
        .flex()
        .flex_col()
        .gap_1()
        .mt_2()
        .max_h(max_h - px(110.0))
        .overflow_y_scroll();

    if loading && filtered.is_empty() {
        rows = rows.child(
            div()
                .p_3()
                .text_xs()
                .text_color(fg.opacity(0.6))
                .child("Scanning git repositories & recent projects…"),
        );
    } else if filtered.is_empty() {
        rows =
            rows.child(div().p_3().text_xs().text_color(fg.opacity(0.6)).child(
                "No matching projects found in ~/Projects, ~/Developer, ~/code, or ~/Desktop.",
            ));
    } else {
        for (idx, proj) in filtered.iter().enumerate() {
            let is_sel = idx == selected;
            let is_open = open_cwds.contains(&proj.path);
            let path_clone = proj.path.clone();
            let branch_pill = proj.branch.as_ref().map(|b| {
                div()
                    .flex_shrink_0()
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .bg(accent.opacity(0.16))
                    .text_xs()
                    .text_color(accent)
                    .child(format!("⎇ {b}"))
            });
            let open_pill = is_open.then(|| {
                div()
                    .flex_shrink_0()
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .bg(fg.opacity(0.1))
                    .text_xs()
                    .text_color(fg.opacity(0.8))
                    .child("OPEN")
            });

            rows = rows.child(
                div()
                    .id(gpui::SharedString::from(format!("proj-row-{idx}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2p5()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(if is_sel {
                        accent.opacity(0.22)
                    } else {
                        gpui::transparent_black()
                    })
                    .hover(|s| s.bg(fg.opacity(0.10)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(if proj.is_git {
                                                accent
                                            } else {
                                                fg.opacity(0.45)
                                            })
                                            .child(if proj.is_git { "◆" } else { "▸" }),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(fg)
                                            .child(proj.name.clone()),
                                    )
                                    .children(open_pill),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_xs()
                                    .text_color(fg.opacity(0.55))
                                    .child(proj.display_path.clone()),
                            ),
                    )
                    .children(branch_pill)
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.open_project_path(path_clone.clone(), false, false, window, cx);
                    })),
            );
        }
    }

    div()
        .id("project-switcher-modal")
        .w(max_w)
        .max_h(max_h)
        .p_3()
        .rounded_xl()
        .bg(bg.opacity(0.98))
        .border_1()
        .border_color(fg.opacity(0.16))
        .shadow_lg()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .pb_2()
                .border_b_1()
                .border_color(fg.opacity(0.12))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .text_color(if query.is_empty() {
                            fg.opacity(0.55)
                        } else {
                            fg
                        })
                        .child(if query.is_empty() {
                            "Jump to project or git repo…".to_string()
                        } else {
                            query.to_string()
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(fg.opacity(0.45))
                        .child(format!("{} repos", filtered.len())),
                ),
        )
        .child(rows)
        .child(
            div()
                .mt_2()
                .pt_2()
                .border_t_1()
                .border_color(fg.opacity(0.10))
                .flex()
                .items_center()
                .gap_1p5()
                .child(kbd_hint("↩ Open / Switch Tab", fg))
                .child(kbd_hint("⇧↩ Split Right", fg))
                .child(kbd_hint("⌥↩ cd Here", fg))
                .child(kbd_hint("⎋ Close", fg)),
        )
        .into_any_element()
}

pub fn render_shell_history_modal(
    query: &str,
    entries: &[HistoryEntry],
    loading: bool,
    selected: usize,
    colors: OverlayPaletteColors,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let OverlayPaletteColors {
        bg,
        fg,
        accent,
        max_w,
        max_h,
    } = colors;
    let filtered = filter_history(query, entries);

    let mut rows = div()
        .id("hist-rows-scroll")
        .flex()
        .flex_col()
        .gap_1()
        .mt_2()
        .max_h(max_h - px(110.0))
        .overflow_y_scroll();

    if loading && filtered.is_empty() {
        rows = rows.child(
            div()
                .p_3()
                .text_xs()
                .text_color(fg.opacity(0.6))
                .child("Loading zsh / fish / bash history…"),
        );
    } else if filtered.is_empty() {
        rows = rows.child(
            div()
                .p_3()
                .text_xs()
                .text_color(fg.opacity(0.6))
                .child("No matching shell history entries."),
        );
    } else {
        for (idx, entry) in filtered.iter().enumerate() {
            let is_sel = idx == selected;
            let cmd_clone = entry.command.clone();
            let preview: String = entry.command.replace('\n', " ↵ ");
            let count_badge = (entry.count > 1).then(|| {
                div()
                    .flex_shrink_0()
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .bg(fg.opacity(0.08))
                    .text_xs()
                    .text_color(fg.opacity(0.55))
                    .child(format!("×{}", entry.count))
            });

            rows = rows.child(
                div()
                    .id(gpui::SharedString::from(format!("hist-row-{idx}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2p5()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(if is_sel {
                        accent.opacity(0.22)
                    } else {
                        gpui::transparent_black()
                    })
                    .hover(|s| s.bg(fg.opacity(0.10)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_xs()
                            .text_color(if is_sel { fg } else { fg.opacity(0.86) })
                            .child(preview),
                    )
                    .children(count_badge)
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.insert_shell_history_command(&cmd_clone, false, window, cx);
                    })),
            );
        }
    }

    div()
        .id("shell-history-modal")
        .w(max_w)
        .max_h(max_h)
        .p_3()
        .rounded_xl()
        .bg(bg.opacity(0.98))
        .border_1()
        .border_color(fg.opacity(0.16))
        .shadow_lg()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .pb_2()
                .border_b_1()
                .border_color(fg.opacity(0.12))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .text_color(if query.is_empty() {
                            fg.opacity(0.55)
                        } else {
                            fg
                        })
                        .child(if query.is_empty() {
                            "Fuzzy search shell history…".to_string()
                        } else {
                            query.to_string()
                        }),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(fg.opacity(0.45))
                        .child(format!("{} matches", filtered.len())),
                ),
        )
        .child(rows)
        .child(
            div()
                .mt_2()
                .pt_2()
                .border_t_1()
                .border_color(fg.opacity(0.10))
                .flex()
                .items_center()
                .gap_1p5()
                .child(kbd_hint("↩ Insert", fg))
                .child(kbd_hint("⇧↩ Run Now", fg))
                .child(kbd_hint("⎋ Close", fg)),
        )
        .into_any_element()
}

pub fn render_layouts_modal(
    query: &str,
    saved: &[SavedLayout],
    selected: usize,
    saving_name: Option<&str>,
    base_cwd: Option<String>,
    colors: OverlayPaletteColors,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let OverlayPaletteColors {
        bg,
        fg,
        accent,
        max_w,
        max_h,
    } = colors;
    let items = combined_layouts(saved, query, base_cwd);

    let save_banner =
        saving_name.map(|name| {
            div()
                .mt_2()
                .p_2p5()
                .rounded_lg()
                .bg(accent.opacity(0.12))
                .border_1()
                .border_color(accent.opacity(0.4))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(div().flex_1().min_w_0().text_xs().text_color(fg).child(
                    if name.is_empty() {
                        "Type a name for the current window layout and press ↩…".to_string()
                    } else {
                        format!("Save current window as: {name}▎")
                    },
                ))
                .child(
                    div()
                        .id("layout-save-confirm")
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(accent.opacity(0.28))
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .child("Save")
                        .on_click(cx.listener(|ws, _, _, cx| {
                            ws.confirm_save_layout(cx);
                        })),
                )
        });

    let mut rows = div()
        .id("layouts-rows-scroll")
        .flex()
        .flex_col()
        .gap_1()
        .mt_2()
        .max_h(max_h - px(140.0))
        .overflow_y_scroll();

    if items.is_empty() {
        rows = rows.child(
            div()
                .p_3()
                .text_xs()
                .text_color(fg.opacity(0.6))
                .child("No matching workspace layouts."),
        );
    } else {
        for (idx, (layout, is_template)) in items.iter().enumerate() {
            let is_sel = idx == selected && saving_name.is_none();
            let layout_launch = layout.clone();
            let layout_id_del = layout.id.clone();

            let badge = div()
                .flex_shrink_0()
                .px_1p5()
                .py_0p5()
                .rounded_sm()
                .bg(if *is_template {
                    fg.opacity(0.08)
                } else {
                    accent.opacity(0.16)
                })
                .text_xs()
                .text_color(if *is_template {
                    fg.opacity(0.65)
                } else {
                    accent
                })
                .child(if *is_template { "Template" } else { "Saved" });

            let delete_btn = (!*is_template).then(|| {
                div()
                    .id(gpui::SharedString::from(format!("layout-del-{idx}")))
                    .flex_shrink_0()
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(fg.opacity(0.45))
                    .hover(|s| s.bg(fg.opacity(0.14)).text_color(fg))
                    .child("×")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        cx.stop_propagation();
                        ws.delete_saved_layout(&layout_id_del, cx);
                    }))
            });

            rows = rows.child(
                div()
                    .id(gpui::SharedString::from(format!("layout-row-{idx}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_2p5()
                    .py_1p5()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(if is_sel {
                        accent.opacity(0.22)
                    } else {
                        gpui::transparent_black()
                    })
                    .hover(|s| s.bg(fg.opacity(0.10)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child(layout.name.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(fg.opacity(0.58))
                                    .child(layout.summary()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(badge)
                            .children(delete_btn),
                    )
                    .on_click(cx.listener(move |ws, _, window, cx| {
                        ws.launch_saved_layout(&layout_launch, window, cx);
                    })),
            );
        }
    }

    div()
        .id("layouts-modal")
        .w(max_w)
        .max_h(max_h)
        .p_3()
        .rounded_xl()
        .bg(bg.opacity(0.98))
        .border_1()
        .border_color(fg.opacity(0.16))
        .shadow_lg()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .pb_2()
                .border_b_1()
                .border_color(fg.opacity(0.12))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_sm()
                        .text_color(if query.is_empty() {
                            fg.opacity(0.55)
                        } else {
                            fg
                        })
                        .child(if query.is_empty() {
                            "Workspace Layouts & Profiles…".to_string()
                        } else {
                            query.to_string()
                        }),
                )
                .child(
                    div()
                        .id("layout-save-current-btn")
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(accent.opacity(0.2))
                        .border_1()
                        .border_color(accent.opacity(0.4))
                        .hover(|s| s.bg(accent.opacity(0.32)))
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(fg)
                        .child("+ Save Current Window")
                        .on_click(cx.listener(|ws, _, _, cx| {
                            ws.begin_save_layout_inline(cx);
                        })),
                ),
        )
        .children(save_banner)
        .child(rows)
        .child(
            div()
                .mt_2()
                .pt_2()
                .border_t_1()
                .border_color(fg.opacity(0.10))
                .flex()
                .items_center()
                .gap_1p5()
                .child(kbd_hint("↩ Launch Layout", fg))
                .child(kbd_hint("⎋ Close", fg)),
        )
        .into_any_element()
}
