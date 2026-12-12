//! Extra Settings UI tabs: Layout & Chrome customization, and Startup Scripts.

use delphin_config::{
    BarPosition, Config, LayoutPreset, SidebarPosition, TabBarStyle, TabCloseMode,
};
use gpui::{AnyElement, Context, Hsla, div, prelude::*, px};

use crate::palette::{StartupDraft, StartupDraftField};
use crate::workspace::Workspace;

fn card_box(fg: Hsla) -> gpui::Div {
    div()
        .p_3p5()
        .rounded_lg()
        .bg(fg.opacity(0.035))
        .border_1()
        .border_color(fg.opacity(0.11))
        .flex()
        .flex_col()
        .gap_2p5()
}

fn section_title(title: &str, desc: &str, fg: Hsla) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_0p5()
        .child(
            div()
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(fg)
                .child(title.to_string()),
        )
        .child(
            div()
                .text_xs()
                .text_color(fg.opacity(0.56))
                .child(desc.to_string()),
        )
}

fn chip(
    id: impl Into<gpui::ElementId>,
    label: &str,
    active: bool,
    fg: Hsla,
    accent: Hsla,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px_2p5()
        .py_1()
        .rounded_md()
        .cursor_pointer()
        .text_xs()
        .border_1()
        .border_color(if active {
            accent.opacity(0.6)
        } else {
            fg.opacity(0.14)
        })
        .bg(if active {
            accent.opacity(0.22)
        } else {
            fg.opacity(0.04)
        })
        .hover(|s| s.bg(fg.opacity(0.12)))
        .text_color(if active { fg } else { fg.opacity(0.76) })
        .font_weight(if active {
            gpui::FontWeight::SEMIBOLD
        } else {
            gpui::FontWeight::NORMAL
        })
        .child(label.to_string())
}

fn toggle_row(
    id: impl Into<gpui::ElementId>,
    label: &str,
    sub: &str,
    checked: bool,
    colors: (Hsla, Hsla),
    on_toggle: impl Fn(&mut Workspace, &mut gpui::Window, &mut Context<Workspace>) + 'static,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let (fg, accent) = colors;
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_between()
        .gap_3()
        .py_1()
        .cursor_pointer()
        .on_click(cx.listener(move |ws, _, window, cx| on_toggle(ws, window, cx)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(div().text_xs().text_color(fg).child(label.to_string()))
                .child(
                    div()
                        .text_xs()
                        .text_color(fg.opacity(0.52))
                        .child(sub.to_string()),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .w(px(34.0))
                .h(px(19.0))
                .rounded_full()
                .p(px(2.0))
                .bg(if checked { accent } else { fg.opacity(0.18) })
                .flex()
                .items_center()
                .when(checked, |el| el.justify_end())
                .child(
                    div()
                        .w(px(15.0))
                        .h(px(15.0))
                        .rounded_full()
                        .bg(gpui::white()),
                ),
        )
        .into_any_element()
}

pub fn render_layout_settings(
    cfg: &Config,
    fg: Hsla,
    accent: Hsla,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let presets: &[(LayoutPreset, &str, &str)] = &[
        (
            LayoutPreset::Balanced,
            "Balanced",
            "Pills tabs, bottom statusbar, pane headers",
        ),
        (
            LayoutPreset::Minimal,
            "Minimal",
            "Auto-hide single tab, compact chrome, clean canvas",
        ),
        (
            LayoutPreset::AgentCenter,
            "Agent Command Center",
            "Open sidebar, full pane headers, top/bottom telemetry",
        ),
        (
            LayoutPreset::Zen,
            "Zen Focus",
            "Distraction-free terminal (toggle anytime with ⌘⇧Z)",
        ),
    ];

    let mut preset_grid = div().flex().flex_wrap().gap_2();
    for &(preset, name, desc) in presets {
        let active = cfg.window.layout_preset == preset;
        preset_grid = preset_grid.child(
            div()
                .id(gpui::SharedString::from(format!(
                    "layout-preset-{}",
                    preset.as_str()
                )))
                .w(px(236.0))
                .p_2p5()
                .rounded_lg()
                .cursor_pointer()
                .border_1()
                .border_color(if active {
                    accent.opacity(0.75)
                } else {
                    fg.opacity(0.13)
                })
                .bg(if active {
                    accent.opacity(0.16)
                } else {
                    fg.opacity(0.03)
                })
                .hover(|s| s.bg(fg.opacity(0.09)))
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .child(name),
                        )
                        .when(active, |el| {
                            el.child(div().text_xs().text_color(accent).child("Active"))
                        }),
                )
                .child(div().text_xs().text_color(fg.opacity(0.58)).child(desc))
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.apply_layout_preset(preset, window, cx);
                })),
        );
    }

    // Statusbar widget order builder
    let mut sb_widgets = div().flex().flex_col().gap_1();
    let total_widgets = cfg.widget.len();
    for (idx, w) in cfg.widget.iter().enumerate() {
        let id_toggle = w.id.clone();
        let id_up = w.id.clone();
        let id_down = w.id.clone();
        let enabled = w.enabled && w.location.in_statusbar();
        sb_widgets = sb_widgets.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_2p5()
                .py_1p5()
                .rounded_md()
                .bg(fg.opacity(0.03))
                .border_1()
                .border_color(fg.opacity(0.08))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id(gpui::SharedString::from(format!("sb-w-tog-{}", w.id)))
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .cursor_pointer()
                                .bg(if enabled {
                                    accent.opacity(0.22)
                                } else {
                                    fg.opacity(0.08)
                                })
                                .text_xs()
                                .text_color(if enabled { accent } else { fg.opacity(0.5) })
                                .child(if enabled { "ON" } else { "OFF" })
                                .on_click(cx.listener(move |ws, _, _, cx| {
                                    ws.toggle_widget(&id_toggle, cx);
                                })),
                        )
                        .child(div().text_xs().text_color(fg).child(w.label.clone()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(fg.opacity(0.45))
                                .child(w.location.as_str()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .when(idx > 0, |el| {
                            el.child(
                                div()
                                    .id(gpui::SharedString::from(format!("sb-w-up-{}", w.id)))
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .bg(fg.opacity(0.06))
                                    .hover(|s| s.bg(fg.opacity(0.14)))
                                    .text_xs()
                                    .text_color(fg.opacity(0.75))
                                    .child("↑")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        ws.move_widget(&id_up, -1, cx);
                                    })),
                            )
                        })
                        .when(idx + 1 < total_widgets, |el| {
                            el.child(
                                div()
                                    .id(gpui::SharedString::from(format!("sb-w-dn-{}", w.id)))
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .cursor_pointer()
                                    .bg(fg.opacity(0.06))
                                    .hover(|s| s.bg(fg.opacity(0.14)))
                                    .text_xs()
                                    .text_color(fg.opacity(0.75))
                                    .child("↓")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        ws.move_widget(&id_down, 1, cx);
                                    })),
                            )
                        }),
                ),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap_4()
        // 1. Layout Presets
        .child(
            card_box(fg)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(section_title(
                            "Layout Presets",
                            "Switch Delphin's entire chrome & focus layout in one click",
                            fg,
                        ))
                        .child(
                            div()
                                .id("open-saved-layouts-from-settings")
                                .px_2p5()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .bg(accent.opacity(0.18))
                                .border_1()
                                .border_color(accent.opacity(0.4))
                                .hover(|s| s.bg(accent.opacity(0.3)))
                                .text_xs()
                                .text_color(fg)
                                .child("Saved Layouts (⌘⇧L)…")
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.open_layouts_overlay(window, cx);
                                })),
                        ),
                )
                .child(preset_grid),
        )
        // 2. Tab Bar Builder
        .child(
            card_box(fg)
                .child(section_title(
                    "Tab Bar Builder",
                    "Customize tab chrome, badges, close buttons, and auto-hide behavior",
                    fg,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_xs().text_color(fg).child("Tab Style"))
                        .child(
                            div()
                                .flex()
                                .gap_1p5()
                                .child(
                                    chip(
                                        "lay-tab-pills",
                                        "Pills",
                                        cfg.window.tab_bar_style == TabBarStyle::Pills,
                                        fg,
                                        accent,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            ws.set_tab_bar_style(TabBarStyle::Pills, cx);
                                        },
                                    )),
                                )
                                .child(
                                    chip(
                                        "lay-tab-underline",
                                        "Underline",
                                        cfg.window.tab_bar_style == TabBarStyle::Underline,
                                        fg,
                                        accent,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            ws.set_tab_bar_style(TabBarStyle::Underline, cx);
                                        },
                                    )),
                                )
                                .child(
                                    chip(
                                        "lay-tab-minimal",
                                        "Minimal",
                                        cfg.window.tab_bar_style == TabBarStyle::Minimal,
                                        fg,
                                        accent,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            ws.set_tab_bar_style(TabBarStyle::Minimal, cx);
                                        },
                                    )),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_xs().text_color(fg).child("Close Button"))
                        .child(
                            div()
                                .flex()
                                .gap_1p5()
                                .child(
                                    chip(
                                        "lay-close-hover",
                                        "Hover",
                                        cfg.window.tab_show_close_button == TabCloseMode::Hover,
                                        fg,
                                        accent,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            ws.set_tab_close_mode(TabCloseMode::Hover, cx);
                                        },
                                    )),
                                )
                                .child(
                                    chip(
                                        "lay-close-always",
                                        "Always",
                                        cfg.window.tab_show_close_button == TabCloseMode::Always,
                                        fg,
                                        accent,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            ws.set_tab_close_mode(TabCloseMode::Always, cx);
                                        },
                                    )),
                                )
                                .child(
                                    chip(
                                        "lay-close-active",
                                        "Active Only",
                                        cfg.window.tab_show_close_button == TabCloseMode::Active,
                                        fg,
                                        accent,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            ws.set_tab_close_mode(TabCloseMode::Active, cx);
                                        },
                                    )),
                                ),
                        ),
                )
                .child(toggle_row(
                    "lay-hide-single-tab",
                    "Hide Tab Bar When Single Tab",
                    "Reclaim vertical space when only one tab is open",
                    cfg.window.hide_tab_bar_when_single,
                    (fg, accent),
                    |ws, _, cx| ws.toggle_hide_single_tab(cx),
                    cx,
                ))
                .child(toggle_row(
                    "lay-tab-index",
                    "Show Tab Numbers (1–9)",
                    "Display quick-switch index badges on tabs for ⌘1–⌘9",
                    cfg.window.tab_show_index,
                    (fg, accent),
                    |ws, _, cx| ws.toggle_tab_show_index(cx),
                    cx,
                ))
                .child(toggle_row(
                    "lay-tab-agent-badge",
                    "Show Agent Status Pills on Tabs",
                    "Display live coding-agent working/waiting dot inside tab titles",
                    cfg.window.tab_show_agent_badge,
                    (fg, accent),
                    |ws, _, cx| ws.toggle_tab_show_agent_badge(cx),
                    cx,
                ))
                .child(toggle_row(
                    "lay-compact-chrome",
                    "Compact Chrome Density",
                    "Tighter statusbar and split pane headers for maximum terminal rows",
                    cfg.window.compact_chrome,
                    (fg, accent),
                    |ws, _, cx| ws.toggle_compact_chrome(cx),
                    cx,
                )),
        )
        // 3. Statusbar & Split Panes
        .child(
            card_box(fg)
                .child(section_title(
                    "Statusbar & Split Panes",
                    "Position, pane spacing, rounded corners, and widget order",
                    fg,
                ))
                .child(toggle_row(
                    "lay-show-sb",
                    "Show Statusbar",
                    "Display directory, git branch, 5h quota, and system widgets",
                    cfg.window.show_statusbar,
                    (fg, accent),
                    |ws, _, cx| ws.toggle_show_statusbar(cx),
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_xs().text_color(fg).child("Statusbar & Sidebar"))
                        .child(
                            div()
                                .flex()
                                .gap_1p5()
                                .child(
                                    chip(
                                        "lay-sb-bottom",
                                        "Bar: Bottom",
                                        cfg.window.statusbar_position == BarPosition::Bottom,
                                        fg,
                                        accent,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            ws.set_statusbar_position_custom(
                                                BarPosition::Bottom,
                                                cx,
                                            );
                                        },
                                    )),
                                )
                                .child(
                                    chip(
                                        "lay-sb-top",
                                        "Bar: Top",
                                        cfg.window.statusbar_position == BarPosition::Top,
                                        fg,
                                        accent,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            ws.set_statusbar_position_custom(BarPosition::Top, cx);
                                        },
                                    )),
                                )
                                .child(
                                    chip(
                                        "lay-side-left",
                                        "Sidebar: Left",
                                        cfg.window.sidebar_position == SidebarPosition::Left,
                                        fg,
                                        accent,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            ws.set_sidebar_position_custom(
                                                SidebarPosition::Left,
                                                cx,
                                            );
                                        },
                                    )),
                                )
                                .child(
                                    chip(
                                        "lay-side-right",
                                        "Sidebar: Right",
                                        cfg.window.sidebar_position == SidebarPosition::Right,
                                        fg,
                                        accent,
                                    )
                                    .on_click(cx.listener(
                                        |ws, _, _, cx| {
                                            ws.set_sidebar_position_custom(
                                                SidebarPosition::Right,
                                                cx,
                                            );
                                        },
                                    )),
                                ),
                        ),
                )
                .child(toggle_row(
                    "lay-sb-cwd",
                    "Show Current Directory in Statusbar",
                    "Display active pane working directory on the left side",
                    cfg.window.statusbar_show_cwd,
                    (fg, accent),
                    |ws, _, cx| ws.toggle_statusbar_show_cwd(cx),
                    cx,
                ))
                .child(toggle_row(
                    "lay-sb-panes",
                    "Show Pane Count in Statusbar",
                    "Display active split pane count next to the directory",
                    cfg.window.statusbar_show_pane_count,
                    (fg, accent),
                    |ws, _, cx| ws.toggle_statusbar_show_pane_count(cx),
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_xs().text_color(fg).child("Split Pane Gap"))
                        .child(div().flex().gap_1p5().children(
                            [0.0f32, 4.0, 8.0, 12.0].into_iter().map(|g| {
                                chip(
                                    gpui::SharedString::from(format!("lay-gap-{}", g as i32)),
                                    &format!("{}px", g as i32),
                                    (cfg.window.pane_gap - g).abs() < 0.5,
                                    fg,
                                    accent,
                                )
                                .on_click(cx.listener(
                                    move |ws, _, _, cx| {
                                        ws.set_pane_gap(g, cx);
                                    },
                                ))
                            }),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_xs().text_color(fg).child("Pane Corner Radius"))
                        .child(div().flex().gap_1p5().children(
                            [0.0f32, 6.0, 10.0, 14.0].into_iter().map(|r| {
                                chip(
                                    gpui::SharedString::from(format!("lay-rad-{}", r as i32)),
                                    &format!("{}px", r as i32),
                                    (cfg.window.pane_corner_radius - r).abs() < 0.5,
                                    fg,
                                    accent,
                                )
                                .on_click(cx.listener(
                                    move |ws, _, _, cx| {
                                        ws.set_pane_corner_radius(r, cx);
                                    },
                                ))
                            }),
                        )),
                )
                .child(
                    div()
                        .pt_1()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(fg.opacity(0.8))
                                .child("Statusbar Widget Order"),
                        )
                        .child(sb_widgets),
                ),
        )
        .into_any_element()
}

pub fn render_startup_settings(
    cfg: &Config,
    startup_draft: Option<&StartupDraft>,
    fg: Hsla,
    accent: Hsla,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let presets: &[(&str, &str)] = &[
        ("fastfetch", "fastfetch"),
        ("clear && fastfetch", "clear && fastfetch"),
        ("neofetch", "neofetch"),
        ("git status -sb", "git status -sb"),
        ("ls -la", "ls -la"),
    ];

    let render_slot = |field: StartupDraftField,
                       title: &'static str,
                       desc: &'static str,
                       current: Option<&str>,
                       cx: &mut Context<Workspace>| {
        let is_editing = startup_draft.is_some_and(|d| d.field == field);
        let display_val = if is_editing {
            startup_draft.map(|d| d.value.as_str()).unwrap_or("")
        } else {
            current.unwrap_or("")
        };
        let slot_id = match field {
            StartupDraftField::AppOpen => "app-open",
            StartupDraftField::NewWindow => "new-win",
            StartupDraftField::NewTab => "new-tab",
        };

        let mut preset_row = div().flex().flex_wrap().items_center().gap_1p5();
        for &(label, cmd) in presets {
            let active = current.map(str::trim) == Some(cmd);
            preset_row = preset_row.child(
                chip(
                    gpui::SharedString::from(format!("st-pre-{slot_id}-{label}")),
                    label,
                    active,
                    fg,
                    accent,
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.set_startup_script(field, Some(cmd.to_string()), cx);
                })),
            );
        }

        card_box(fg)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(section_title(title, desc, fg))
                    .when(current.is_some_and(|s| !s.trim().is_empty()), |el| {
                        el.child(
                            div()
                                .id(gpui::SharedString::from(format!("st-clear-{slot_id}")))
                                .px_2()
                                .py_0p5()
                                .rounded_md()
                                .cursor_pointer()
                                .bg(fg.opacity(0.07))
                                .hover(|s| s.bg(fg.opacity(0.15)))
                                .text_xs()
                                .text_color(fg.opacity(0.75))
                                .child("Clear")
                                .on_click(cx.listener(move |ws, _, _, cx| {
                                    ws.set_startup_script(field, None, cx);
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .id(gpui::SharedString::from(format!("st-input-{slot_id}")))
                    .px_2p5()
                    .py_2()
                    .rounded_md()
                    .cursor_text()
                    .bg(fg.opacity(if is_editing { 0.09 } else { 0.04 }))
                    .border_1()
                    .border_color(if is_editing {
                        accent.opacity(0.75)
                    } else {
                        fg.opacity(0.14)
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.begin_edit_startup_script(field, cx);
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(if display_val.is_empty() {
                                fg.opacity(0.45)
                            } else {
                                fg
                            })
                            .child(if is_editing {
                                format!("{display_val}▎")
                            } else if display_val.is_empty() {
                                "Click to type a command (e.g. fastfetch) or script path (~/.config/delphin/init.sh)…".to_string()
                            } else {
                                display_val.to_string()
                            }),
                    )
                    .when(is_editing, |el| {
                        el.child(
                            div()
                                .id(gpui::SharedString::from(format!("st-save-{slot_id}")))
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .cursor_pointer()
                                .bg(accent.opacity(0.28))
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .child("Save ↩")
                                .on_click(cx.listener(|ws, _, _, cx| {
                                    ws.commit_startup_draft(cx);
                                })),
                        )
                    }),
            )
            .child(preset_row)
    };

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            card_box(fg)
                .child(section_title(
                    "Startup Scripts & Commands",
                    "Automatically run commands like fastfetch or custom shell scripts while keeping your interactive shell open",
                    fg,
                ))
                .child(toggle_row(
                    "st-master-enabled",
                    "Enable Startup Scripts",
                    "Master switch to run configured startup scripts without erasing them",
                    cfg.startup.enabled,
                    (fg, accent),
                    |ws, _, cx| ws.toggle_startup_enabled(cx),
                    cx,
                ))
                .child(toggle_row(
                    "st-run-on-split",
                    "Also Run New-Tab Script on Split Panes",
                    "Run your New Tab command whenever you split a pane (⌘D / ⌘⇧D)",
                    cfg.startup.run_on_split,
                    (fg, accent),
                    |ws, _, cx| ws.toggle_startup_run_on_split(cx),
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_xs().text_color(fg).child("Shell Init Delay"))
                        .child(
                            div()
                                .flex()
                                .gap_1p5()
                                .children([80u64, 140, 250, 500].into_iter().map(|ms| {
                                    chip(
                                        gpui::SharedString::from(format!("st-delay-{ms}")),
                                        &format!("{ms}ms"),
                                        cfg.startup.delay_ms == ms,
                                        fg,
                                        accent,
                                    )
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        ws.set_startup_delay_ms(ms, cx);
                                    }))
                                })),
                        ),
                ),
        )
        .child(render_slot(
            StartupDraftField::AppOpen,
            "When Delphin Opens",
            "Runs once in the initial tab when Delphin launches (takes priority over New Window / New Tab on first launch)",
            cfg.startup.on_app_open.as_deref(),
            cx,
        ))
        .child(render_slot(
            StartupDraftField::NewWindow,
            "On Each New Window (⌘N)",
            "Runs in the first tab of every newly opened Delphin window",
            cfg.startup.on_new_window.as_deref(),
            cx,
        ))
        .child(render_slot(
            StartupDraftField::NewTab,
            "On Each New Tab (⌘T)",
            "Runs in every newly opened tab (e.g. fastfetch or a project status script)",
            cfg.startup.on_new_tab.as_deref(),
            cx,
        ))
        .into_any_element()
}
