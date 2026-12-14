//! Two-pane macOS-style Settings dialog (Cmd+,) that writes changes back to
//! `~/.config/delphin/config.toml` via comment-preserving `toml_edit`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use std::time::Duration;

use delphin_agents::inspect_agent_statuses;
use delphin_config::{
    AppearanceMode, BadgeMode, BarPosition, Config, CursorStyle, OptionAsMetaConfig,
    SidebarPosition, THEME_FAMILIES, TabBarStyle, WidgetConfig, WidgetDisplayMode, WidgetKind,
    WidgetLocation, custom_theme_names, default_config_dir, load_theme,
};
use delphin_ipc::AgentKind;
use delphin_term::parse_hex_color;
use gpui::{
    Animation, AnimationExt, AnyElement, Context, Hsla, div, ease_out_quint, prelude::*, px,
};

use crate::actions::{
    ACTION_SPECS, active_keys_for, format_display_shortcut, normalize_keybind_spec,
};
use crate::palette::{SettingsTab, StartupDraft, WidgetDraft, WidgetDraftField};
use crate::workspace::Workspace;

const NAV_ITEMS: &[(SettingsTab, &str, &str)] = &[
    (SettingsTab::Appearance, "◐", "Appearance"),
    (SettingsTab::Layout, "◫", "Layout & Chrome"),
    (SettingsTab::FontCursor, "Aa", "Font & Cursor"),
    (SettingsTab::Startup, "⚡", "Startup Scripts"),
    (SettingsTab::ShellInput, ">_", "Shell & Input"),
    (SettingsTab::Agents, "◎", "Agents & agy"),
    (SettingsTab::Widgets, "⊞", "Widgets & Panels"),
    (SettingsTab::QuickTerminal, "⬓", "Quick Terminal"),
    (SettingsTab::Shortcuts, "⌘", "Shortcuts"),
];

#[derive(Clone, Copy)]
pub struct SettingsColors {
    pub bg: Hsla,
    pub fg: Hsla,
    pub accent: Hsla,
}

#[derive(Clone, Copy)]
pub struct SettingsPanelState<'a> {
    pub active_tab: SettingsTab,
    pub effective_dark: bool,
    pub recording_keybind: Option<&'a str>,
    pub widget_draft: Option<&'a WidgetDraft>,
    pub startup_draft: Option<&'a StartupDraft>,
}

pub fn render_settings_panel(
    state: SettingsPanelState<'_>,
    cfg: &Config,
    colors: SettingsColors,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let SettingsPanelState {
        active_tab,
        effective_dark,
        recording_keybind,
        widget_draft,
        startup_draft,
    } = state;
    let SettingsColors { bg, fg, accent } = colors;
    let panel_bg = bg.opacity(0.98);
    let sidebar_bg = fg.opacity(0.04);
    let border = fg.opacity(0.14);
    let muted = fg.opacity(0.58);

    // Left navigation sidebar
    let mut nav = div()
        .id("settings-nav-scroll")
        .flex_shrink_0()
        .w(px(176.0))
        .h_full()
        .min_h_0()
        .overflow_y_scroll()
        .bg(sidebar_bg)
        .border_r_1()
        .border_color(border)
        .p_3p5()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .px_2p5()
                .pb_2()
                .text_xs()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(muted)
                .child("SETTINGS"),
        );

    for &(tab, icon, label) in NAV_ITEMS {
        let is_active = tab == active_tab;
        nav = nav.child(
            div()
                .id(gpui::SharedString::from(format!("settings-nav-{label}")))
                .flex()
                .items_center()
                .gap_2p5()
                .px_2p5()
                .py_2()
                .rounded_lg()
                .cursor_pointer()
                .text_xs()
                .border_1()
                .border_color(if is_active {
                    accent.opacity(0.32)
                } else {
                    gpui::transparent_black()
                })
                .bg(if is_active {
                    accent.opacity(0.16)
                } else {
                    gpui::transparent_black()
                })
                .hover(|s| {
                    s.bg(if is_active {
                        accent.opacity(0.28)
                    } else {
                        fg.opacity(0.08)
                    })
                })
                .text_color(if is_active { fg } else { fg.opacity(0.75) })
                .font_weight(if is_active {
                    gpui::FontWeight::SEMIBOLD
                } else {
                    gpui::FontWeight::NORMAL
                })
                .child(
                    div()
                        .w(px(18.0))
                        .text_color(if is_active { accent } else { muted })
                        .child(icon),
                )
                .child(label)
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.set_settings_tab(tab, cx);
                })),
        );
    }

    let active_cfg_label = if std::env::var_os("DELPHIN_CONFIG_DIR").is_some() {
        delphin_config::default_config_path()
            .to_string_lossy()
            .into_owned()
    } else {
        "~/.config/delphin/config.toml".to_string()
    };

    nav = nav
        .child(div().flex_1())
        .child(
            div()
                .id("settings-run-setup-wizard")
                .mx_1()
                .mb_1p5()
                .px_2()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .bg(fg.opacity(0.06))
                .border_1()
                .border_color(border)
                .hover(|s| s.bg(accent.opacity(0.18)).border_color(accent.opacity(0.5)))
                .text_xs()
                .text_color(fg.opacity(0.85))
                .child("Run Setup Wizard…")
                .on_click(cx.listener(|ws, _, window, cx| {
                    ws.open_setup_wizard(window, cx);
                })),
        )
        .child(
            div()
                .px_2()
                .pt_2()
                .border_t_1()
                .border_color(border)
                .text_xs()
                .text_color(muted)
                .truncate()
                .child(active_cfg_label),
        );

    let (title, subtitle) = match active_tab {
        SettingsTab::Appearance => ("Appearance", "Themes, translucency, and window spacing"),
        SettingsTab::Layout => (
            "Layout & Chrome",
            "One-click layout presets, tab bar & statusbar builder, and pane geometry",
        ),
        SettingsTab::FontCursor => ("Font & Cursor", "Typography, ligatures, and cursor shape"),
        SettingsTab::Startup => (
            "Startup Scripts",
            "Run commands like fastfetch or scripts on app open, new windows, and new tabs",
        ),
        SettingsTab::ShellInput => (
            "Shell & Input",
            "Default login shell, Option key, and scrollback",
        ),
        SettingsTab::Agents => (
            "Agents & agy",
            "Notifications, long commands, and hook integration",
        ),
        SettingsTab::Widgets => (
            "Widgets & Panels",
            "Create live custom widgets, multi-line sidebar panels, or toggle built-ins",
        ),
        SettingsTab::QuickTerminal => {
            ("Quick Terminal", "Global drop-down hotkey and panel height")
        }
        SettingsTab::Shortcuts => (
            "Shortcuts",
            "Click any shortcut to rebind it (saved to config.toml)",
        ),
    };

    let body = match active_tab {
        SettingsTab::Appearance => render_appearance(cfg, effective_dark, fg, accent, cx),
        SettingsTab::Layout => crate::settings_extra::render_layout_settings(cfg, fg, accent, cx),
        SettingsTab::FontCursor => render_font_cursor(cfg, bg, fg, accent, cx),
        SettingsTab::Startup => {
            crate::settings_extra::render_startup_settings(cfg, startup_draft, fg, accent, cx)
        }
        SettingsTab::ShellInput => render_shell_input(cfg, fg, accent, cx),
        SettingsTab::Agents => render_agents(cfg, fg, accent, cx),
        SettingsTab::Widgets => render_widgets(cfg, widget_draft, fg, accent, cx),
        SettingsTab::QuickTerminal => render_quick_terminal(cfg, fg, accent, cx),
        SettingsTab::Shortcuts => render_shortcuts(cfg, recording_keybind, fg, accent, cx),
    };

    div()
        .w_full()
        .h_full()
        .bg(panel_bg)
        .border_1()
        .border_color(border)
        .rounded_xl()
        .shadow_lg()
        .overflow_hidden()
        .flex()
        .flex_row()
        .text_color(fg)
        .child(nav)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .min_h_0()
                .h_full()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .px_6()
                        .py_3p5()
                        .border_b_1()
                        .border_color(border)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_base()
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .child(title),
                                )
                                .child(div().text_xs().text_color(muted).child(subtitle)),
                        )
                        .child(
                            div()
                                .id("close-settings")
                                .px_3()
                                .py_1p5()
                                .rounded_lg()
                                .cursor_pointer()
                                .bg(fg.opacity(0.08))
                                .border_1()
                                .border_color(fg.opacity(0.10))
                                .hover(|s| s.bg(fg.opacity(0.15)))
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(fg.opacity(0.9))
                                .child("Done")
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.close_overlay(cx);
                                    ws.focus_active_pane(window, cx);
                                })),
                        ),
                )
                .child(
                    div()
                        .id("settings-body-scroll")
                        .flex_1()
                        .w_full()
                        .min_w_0()
                        .min_h_0()
                        .overflow_y_scroll()
                        .overflow_x_hidden()
                        .p_5()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .child(
                            div()
                                .id(gpui::SharedString::from(format!(
                                    "settings-tab-body-{active_tab:?}"
                                )))
                                .flex()
                                .flex_col()
                                .gap_4()
                                .child(body)
                                .with_animation(
                                    gpui::SharedString::from(format!(
                                        "settings-tab-enter-{active_tab:?}"
                                    )),
                                    Animation::new(Duration::from_millis(130))
                                        .with_easing(ease_out_quint()),
                                    |el, delta| {
                                        el.opacity(0.35 + 0.65 * delta).mt(px(4.0 * (1.0 - delta)))
                                    },
                                ),
                        ),
                ),
        )
        .into_any_element()
}

fn setting_card(fg: Hsla, rows: Vec<AnyElement>) -> AnyElement {
    let border = fg.opacity(0.10);
    let mut card = div()
        .rounded_xl()
        .bg(fg.opacity(0.035))
        .border_1()
        .border_color(border)
        .flex()
        .flex_col();
    let len = rows.len();
    for (i, row) in rows.into_iter().enumerate() {
        card = card.child(
            div()
                .px_4()
                .py_3()
                .when(i + 1 < len, |el| el.border_b_1().border_color(border))
                .child(row),
        );
    }
    card.into_any_element()
}

fn setting_row(
    title: &'static str,
    desc: &'static str,
    fg: Hsla,
    control: AnyElement,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_6()
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap_0p5()
                .min_w_0()
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(fg)
                        .child(title),
                )
                .child(div().text_xs().text_color(fg.opacity(0.60)).child(desc)),
        )
        .child(div().flex_shrink_0().child(control))
        .into_any_element()
}

fn toggle_switch(
    id: &'static str,
    on: bool,
    fg: Hsla,
    accent: Hsla,
    on_toggle: impl Fn(&mut Workspace, &gpui::ClickEvent, &mut gpui::Window, &mut Context<Workspace>)
    + 'static,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    div()
        .id(id)
        .w(px(36.0))
        .h(px(20.0))
        .p(px(2.0))
        .rounded_full()
        .cursor_pointer()
        .flex()
        .items_center()
        .when(on, |el| el.justify_end().bg(accent))
        .when(!on, |el| {
            el.justify_start()
                .bg(fg.opacity(0.22))
                .border_1()
                .border_color(fg.opacity(0.18))
        })
        .child(
            div()
                .w(px(16.0))
                .h(px(16.0))
                .rounded_full()
                .bg(gpui::white())
                .border_1()
                .border_color(fg.opacity(0.16)),
        )
        .on_click(cx.listener(on_toggle))
        .into_any_element()
}

fn stepper(
    id_prefix: &'static str,
    value_label: String,
    fg: Hsla,
    on_dec: impl Fn(&mut Workspace, &gpui::ClickEvent, &mut gpui::Window, &mut Context<Workspace>)
    + 'static,
    on_inc: impl Fn(&mut Workspace, &gpui::ClickEvent, &mut gpui::Window, &mut Context<Workspace>)
    + 'static,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let border = fg.opacity(0.16);
    div()
        .flex()
        .items_center()
        .rounded_md()
        .border_1()
        .border_color(border)
        .bg(fg.opacity(0.05))
        .overflow_hidden()
        .child(
            div()
                .id(gpui::SharedString::from(format!("{id_prefix}-dec")))
                .px_2p5()
                .py_1()
                .cursor_pointer()
                .text_xs()
                .hover(|s| s.bg(fg.opacity(0.14)))
                .child("−")
                .on_click(cx.listener(on_dec)),
        )
        .child(
            div()
                .px_2p5()
                .py_1()
                .border_l_1()
                .border_r_1()
                .border_color(border)
                .text_xs()
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(value_label),
        )
        .child(
            div()
                .id(gpui::SharedString::from(format!("{id_prefix}-inc")))
                .px_2p5()
                .py_1()
                .cursor_pointer()
                .text_xs()
                .hover(|s| s.bg(fg.opacity(0.14)))
                .child("+")
                .on_click(cx.listener(on_inc)),
        )
        .into_any_element()
}

fn segmented_control(
    id_prefix: &'static str,
    options: &[(&'static str, &'static str)],
    current: &str,
    fg: Hsla,
    accent: Hsla,
    config_path: &'static [&'static str],
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let border = fg.opacity(0.16);
    let mut row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .p(px(2.0))
        .rounded_md()
        .bg(fg.opacity(0.06))
        .border_1()
        .border_color(border)
        .gap_0p5();

    for &(label, value) in options {
        let active = current.eq_ignore_ascii_case(value);
        row = row.child(
            div()
                .id(gpui::SharedString::from(format!("{id_prefix}-{value}")))
                .px_2p5()
                .py_0p5()
                .rounded_sm()
                .cursor_pointer()
                .text_xs()
                .bg(if active {
                    accent.opacity(0.28)
                } else {
                    gpui::transparent_black()
                })
                .hover(|s| {
                    s.bg(if active {
                        accent.opacity(0.35)
                    } else {
                        fg.opacity(0.10)
                    })
                })
                .text_color(if active { fg } else { fg.opacity(0.7) })
                .font_weight(if active {
                    gpui::FontWeight::SEMIBOLD
                } else {
                    gpui::FontWeight::NORMAL
                })
                .child(label)
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.update_config_setting(config_path, value.into(), cx);
                })),
        );
    }
    row.into_any_element()
}

fn theme_family_grid(
    cfg: &Config,
    effective_dark: bool,
    fg: Hsla,
    accent: Hsla,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let config_dir = default_config_dir();
    let border = fg.opacity(0.14);

    let mut grid = div().flex().flex_wrap().gap_2();
    for &(family_name, dark_id, light_id) in THEME_FAMILIES {
        let preview_id = if effective_dark { dark_id } else { light_id };
        let active = if effective_dark {
            cfg.theme == dark_id
        } else {
            cfg.theme_light == light_id
        };
        let loaded = load_theme(preview_id, &config_dir).ok();
        let t_bg = loaded
            .as_ref()
            .and_then(|t| parse_hex_color(&t.background))
            .unwrap_or(delphin_term::hex(0x1e1e2e));
        let t_fg = loaded
            .as_ref()
            .and_then(|t| parse_hex_color(&t.foreground))
            .unwrap_or(fg);
        let variant_label = loaded
            .as_ref()
            .map(|t| t.name.clone())
            .unwrap_or_else(|| preview_id.to_string());
        let swatches: Vec<Hsla> = loaded
            .as_ref()
            .map(|t| {
                [1usize, 2, 3, 4, 5]
                    .into_iter()
                    .filter_map(|i| parse_hex_color(&t.ansi[i]))
                    .collect()
            })
            .unwrap_or_default();

        grid = grid.child(
            div()
                .id(gpui::SharedString::from(format!("theme-fam-{dark_id}")))
                .w(px(164.0))
                .p_2p5()
                .rounded_lg()
                .cursor_pointer()
                .bg(t_bg)
                .border_2()
                .border_color(if active { accent } else { border })
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(t_fg)
                        .child(family_name),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(t_fg.opacity(0.6))
                        .child(variant_label),
                )
                .child(
                    div().flex().gap_1().mt_1().children(
                        swatches
                            .into_iter()
                            .map(|c| div().w(px(10.0)).h(px(10.0)).rounded_full().bg(c)),
                    ),
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.set_theme_family(dark_id, light_id, cx);
                })),
        );
    }
    grid.into_any_element()
}

fn render_appearance(
    cfg: &Config,
    effective_dark: bool,
    fg: Hsla,
    accent: Hsla,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let opacity = cfg.window.opacity;
    let blur = cfg.window.blur;
    let padding = cfg.window.padding;
    let inline_images = cfg.window.inline_images;
    let bg_img_opacity = cfg.window.background_image_opacity;
    let bg_img_label = cfg
        .window
        .background_image
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|p| {
            Path::new(p)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(p)
                .to_string()
        })
        .unwrap_or_else(|| "None".to_string());
    let has_bg_img = cfg
        .window
        .background_image
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let mode_str = match cfg.window.appearance {
        AppearanceMode::Auto => "auto",
        AppearanceMode::Dark => "dark",
        AppearanceMode::Light => "light",
    };

    let badge_str = match cfg.window.badge {
        BadgeMode::Off => "off",
        BadgeMode::Folder => "folder",
        BadgeMode::App => "app",
        BadgeMode::Custom => "custom",
    };

    let custom_names = custom_theme_names(&default_config_dir());
    let custom_section = {
        let config_dir = default_config_dir();
        let border = fg.opacity(0.14);
        let mut cards = div().flex().flex_wrap().gap_2();
        for cname in custom_names {
            let active = if effective_dark {
                cfg.theme == cname
            } else {
                cfg.theme_light == cname
            };
            let loaded = load_theme(&cname, &config_dir).ok();
            let t_bg = loaded
                .as_ref()
                .and_then(|t| parse_hex_color(&t.background))
                .unwrap_or(delphin_term::hex(0x1e1e2e));
            let t_fg = loaded
                .as_ref()
                .and_then(|t| parse_hex_color(&t.foreground))
                .unwrap_or(fg);
            let title = loaded
                .as_ref()
                .map(|t| t.name.clone())
                .unwrap_or_else(|| cname.clone());
            let c_click = cname.clone();
            cards = cards.child(
                div()
                    .id(gpui::SharedString::from(format!("custom-theme-{cname}")))
                    .w(px(164.0))
                    .p_2()
                    .rounded_lg()
                    .cursor_pointer()
                    .bg(t_bg)
                    .border_2()
                    .border_color(if active { accent } else { border })
                    .text_xs()
                    .text_color(t_fg)
                    .child(title)
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.set_theme_family(&c_click, &c_click, cx);
                    })),
            );
        }

        div()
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
                            .text_color(fg.opacity(0.75))
                            .child("Custom Themes (~/.config/delphin/themes/)"),
                    )
                    .child(
                        div()
                            .id("new-custom-theme-btn")
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .bg(accent.opacity(0.22))
                            .hover(|s| s.bg(accent.opacity(0.32)))
                            .border_1()
                            .border_color(accent)
                            .text_xs()
                            .text_color(fg)
                            .child("+ New Custom Theme")
                            .on_click(
                                cx.listener(|ws, _, _, cx| ws.create_and_open_custom_theme(cx)),
                            ),
                    ),
            )
            .child(cards)
    };

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(setting_card(
            fg,
            vec![setting_row(
                "Theme Mode",
                "Switch between each theme's dark and light version (or follow macOS)",
                fg,
                segmented_control(
                    "appearance-mode",
                    &[("Auto", "auto"), ("Dark", "dark"), ("Light", "light")],
                    mode_str,
                    fg,
                    accent,
                    &["window", "appearance"],
                    cx,
                ),
            )],
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(fg.opacity(0.75))
                        .child(if effective_dark {
                            "Bundled Themes (Dark)"
                        } else {
                            "Bundled Themes (Light)"
                        }),
                )
                .child(theme_family_grid(cfg, effective_dark, fg, accent, cx)),
        )
        .child(custom_section)
        .child(setting_card(
            fg,
            vec![
                setting_row(
                    "Pane Watermark Badge",
                    "Subtle top-right corner label inside each terminal pane",
                    fg,
                    segmented_control(
                        "pane-badge",
                        &[("Off", "off"), ("Folder", "folder"), ("App", "app")],
                        badge_str,
                        fg,
                        accent,
                        &["window", "badge"],
                        cx,
                    ),
                ),
                setting_row(
                    "Window Opacity",
                    "Background translucency behind terminal panes",
                    fg,
                    stepper(
                        "opacity",
                        format!("{:.0}%", opacity * 100.0),
                        fg,
                        move |ws, _, _, cx| {
                            let next = ((opacity - 0.05).max(0.05) * 100.0).round() / 100.0;
                            ws.update_config_setting(&["window", "opacity"], (next as f64).into(), cx);
                        },
                        move |ws, _, _, cx| {
                            let next = ((opacity + 0.05).min(1.0) * 100.0).round() / 100.0;
                            ws.update_config_setting(&["window", "opacity"], (next as f64).into(), cx);
                        },
                        cx,
                    ),
                ),
                setting_row(
                    "Background Blur",
                    "Native macOS vibrancy frosted glass effect",
                    fg,
                    toggle_switch(
                        "toggle-blur",
                        blur,
                        fg,
                        accent,
                        move |ws, _, _, cx| {
                            ws.update_config_setting(&["window", "blur"], (!blur).into(), cx);
                        },
                        cx,
                    ),
                ),
                setting_row(
                    "Pane Padding",
                    "Inner margin around terminal cells",
                    fg,
                    stepper(
                        "padding",
                        format!("{:.0}px", padding),
                        fg,
                        move |ws, _, _, cx| {
                            let next = (padding - 2.0).max(0.0) as i64;
                            ws.update_config_setting(&["window", "padding"], next.into(), cx);
                        },
                        move |ws, _, _, cx| {
                            let next = (padding + 2.0).min(32.0) as i64;
                            ws.update_config_setting(&["window", "padding"], next.into(), cx);
                        },
                        cx,
                    ),
                ),
                setting_row(
                    "Inline Images & GIFs",
                    "Render iTerm2 OSC 1337 & Kitty graphics (including animated GIFs) inside panes",
                    fg,
                    toggle_switch(
                        "toggle-inline-images",
                        inline_images,
                        fg,
                        accent,
                        move |ws, _, _, cx| {
                            ws.update_config_setting(
                                &["window", "inline_images"],
                                (!inline_images).into(),
                                cx,
                            );
                        },
                        cx,
                    ),
                ),
                setting_row(
                    "Background GIF / Image",
                    "Set a background wallpaper or animated GIF (copies path from clipboard)",
                    fg,
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(fg.opacity(0.06))
                                .text_xs()
                                .text_color(fg.opacity(0.78))
                                .child(bg_img_label),
                        )
                        .child(
                            div()
                                .id("paste-bg-img-btn")
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .bg(accent.opacity(0.22))
                                .hover(|s| s.bg(accent.opacity(0.32)))
                                .text_xs()
                                .child("Paste Path")
                                .on_click(cx.listener(|ws, _, _, cx| {
                                    ws.set_background_image_from_clipboard(cx);
                                })),
                        )
                        .when(has_bg_img, |el| {
                            el.child(
                                div()
                                    .id("clear-bg-img-btn")
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .bg(fg.opacity(0.08))
                                    .hover(|s| s.bg(fg.opacity(0.16)))
                                    .text_xs()
                                    .child("Clear")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.clear_background_image(cx);
                                    })),
                            )
                        })
                        .into_any_element(),
                ),
                setting_row(
                    "Background Image Opacity",
                    "Visibility of background image or GIF behind terminal panes",
                    fg,
                    stepper(
                        "bg-img-opacity",
                        format!("{:.0}%", bg_img_opacity * 100.0),
                        fg,
                        move |ws, _, _, cx| {
                            let next = ((bg_img_opacity - 0.05).max(0.05) * 100.0).round() / 100.0;
                            ws.update_config_setting(
                                &["window", "background_image_opacity"],
                                (next as f64).into(),
                                cx,
                            );
                        },
                        move |ws, _, _, cx| {
                            let next = ((bg_img_opacity + 0.05).min(0.80) * 100.0).round() / 100.0;
                            ws.update_config_setting(
                                &["window", "background_image_opacity"],
                                (next as f64).into(),
                                cx,
                            );
                        },
                        cx,
                    ),
                ),
            ],
        ))
        .child({
            let cur_accent = cfg.window.accent_color.as_deref();
            let show_statusbar = cfg.window.show_statusbar;
            let show_pane_headers = cfg.window.show_pane_headers;
            let sidebar_w = cfg.window.sidebar_width.clamp(220.0, 440.0);
            let inactive_dim = cfg.window.inactive_pane_dim.clamp(0.0, 0.40);
            let tab_h = cfg.window.tab_bar_height;

            const ACCENT_PRESETS: &[(&str, &str)] = &[
                ("Blue", "#89b4fa"),
                ("Mauve", "#cba6f7"),
                ("Pink", "#f5c2e7"),
                ("Red", "#f38ba8"),
                ("Peach", "#fab387"),
                ("Yellow", "#f9e2af"),
                ("Green", "#a6e3a1"),
                ("Teal", "#94e2d5"),
            ];
            let mut swatches = div().flex().items_center().gap_1p5().flex_wrap();
            swatches = swatches.child(
                div()
                    .id("accent-reset-default")
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .cursor_pointer()
                    .text_xs()
                    .border_1()
                    .border_color(if cur_accent.is_none() {
                        accent
                    } else {
                        fg.opacity(0.18)
                    })
                    .bg(if cur_accent.is_none() {
                        accent.opacity(0.22)
                    } else {
                        fg.opacity(0.06)
                    })
                    .text_color(fg)
                    .child("Theme")
                    .on_click(cx.listener(|ws, _, _, cx| {
                        ws.clear_accent_color(cx);
                    })),
            );
            for &(name, hex_val) in ACCENT_PRESETS {
                let selected = cur_accent.is_some_and(|c| c.eq_ignore_ascii_case(hex_val));
                let col = parse_hex_color(hex_val).unwrap_or(accent);
                swatches = swatches.child(
                    div()
                        .id(gpui::SharedString::from(format!("accent-swatch-{name}")))
                        .w(px(18.0))
                        .h(px(18.0))
                        .rounded_full()
                        .cursor_pointer()
                        .bg(col)
                        .border_2()
                        .border_color(if selected { fg } else { gpui::transparent_black() })
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.update_config_setting(&["window", "accent_color"], hex_val.into(), cx);
                        })),
                );
            }

            let mut tab_density = div()
                .flex()
                .items_center()
                .p(px(2.0))
                .rounded_md()
                .bg(fg.opacity(0.06))
                .border_1()
                .border_color(fg.opacity(0.14))
                .gap_0p5();
            for (lbl, h_val) in [("Compact", 32.0f64), ("Normal", 38.0), ("Roomy", 44.0)] {
                let active = (tab_h as f64 - h_val).abs() < 2.5;
                tab_density = tab_density.child(
                    div()
                        .id(gpui::SharedString::from(format!("tab-h-{lbl}")))
                        .px_2()
                        .py_0p5()
                        .rounded_sm()
                        .cursor_pointer()
                        .text_xs()
                        .bg(if active {
                            accent.opacity(0.28)
                        } else {
                            gpui::transparent_black()
                        })
                        .hover(|s| s.bg(fg.opacity(0.12)))
                        .text_color(if active { fg } else { fg.opacity(0.7) })
                        .child(lbl)
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.update_config_setting(&["window", "tab_bar_height"], h_val.into(), cx);
                        })),
                );
            }

            setting_card(
                fg,
                vec![
                    setting_row(
                        "Accent Color",
                        "Override the active accent color for tabs, borders, and highlights",
                        fg,
                        swatches.into_any_element(),
                    ),
                    setting_row(
                        "Tab Bar Style",
                        "Visual style for workspace tabs",
                        fg,
                        segmented_control(
                            "tab-bar-style",
                            &[
                                ("Pills", "pills"),
                                ("Underline", "underline"),
                                ("Minimal", "minimal"),
                            ],
                            match cfg.window.tab_bar_style {
                                TabBarStyle::Pills => "pills",
                                TabBarStyle::Underline => "underline",
                                TabBarStyle::Minimal => "minimal",
                            },
                            fg,
                            accent,
                            &["window", "tab_bar_style"],
                            cx,
                        ),
                    ),
                    setting_row(
                        "Tab Bar Density",
                        "Height of the top tab bar",
                        fg,
                        tab_density.into_any_element(),
                    ),
                    setting_row(
                        "Show Status Bar",
                        "Display cwd, pane count, and live widgets bar",
                        fg,
                        toggle_switch(
                            "toggle-statusbar",
                            show_statusbar,
                            fg,
                            accent,
                            move |ws, _, _, cx| {
                                ws.update_config_setting(
                                    &["window", "show_statusbar"],
                                    (!show_statusbar).into(),
                                    cx,
                                );
                            },
                            cx,
                        ),
                    ),
                    setting_row(
                        "Status Bar Position",
                        "Dock the status bar at the bottom or top of the window",
                        fg,
                        segmented_control(
                            "statusbar-pos",
                            &[("Bottom", "bottom"), ("Top", "top")],
                            match cfg.window.statusbar_position {
                                BarPosition::Bottom => "bottom",
                                BarPosition::Top => "top",
                            },
                            fg,
                            accent,
                            &["window", "statusbar_position"],
                            cx,
                        ),
                    ),
                    setting_row(
                        "Sidebar Position",
                        "Dock the Agents & Panels sidebar on the right or left",
                        fg,
                        segmented_control(
                            "sidebar-pos",
                            &[("Left", "left"), ("Right", "right")],
                            match cfg.window.sidebar_position {
                                SidebarPosition::Left => "left",
                                SidebarPosition::Right => "right",
                            },
                            fg,
                            accent,
                            &["window", "sidebar_position"],
                            cx,
                        ),
                    ),
                    setting_row(
                        "Sidebar Width",
                        "Width of the Agents & Panels sidebar",
                        fg,
                        stepper(
                            "sidebar-width",
                            format!("{:.0}px", sidebar_w),
                            fg,
                            move |ws, _, _, cx| {
                                let next = (sidebar_w - 20.0).max(220.0) as i64;
                                ws.update_config_setting(
                                    &["window", "sidebar_width"],
                                    next.into(),
                                    cx,
                                );
                            },
                            move |ws, _, _, cx| {
                                let next = (sidebar_w + 20.0).min(440.0) as i64;
                                ws.update_config_setting(
                                    &["window", "sidebar_width"],
                                    next.into(),
                                    cx,
                                );
                            },
                            cx,
                        ),
                    ),
                    setting_row(
                        "Split Pane Headers",
                        "Show title and agent badge header bars on split panes",
                        fg,
                        toggle_switch(
                            "toggle-pane-headers",
                            show_pane_headers,
                            fg,
                            accent,
                            move |ws, _, _, cx| {
                                ws.update_config_setting(
                                    &["window", "show_pane_headers"],
                                    (!show_pane_headers).into(),
                                    cx,
                                );
                            },
                            cx,
                        ),
                    ),
                    setting_row(
                        "Dim Inactive Splits",
                        "Subtly darken unfocused split panes so the active pane stands out",
                        fg,
                        stepper(
                            "inactive-dim",
                            format!("{:.0}%", inactive_dim * 100.0),
                            fg,
                            move |ws, _, _, cx| {
                                let next = ((inactive_dim - 0.05).max(0.0) * 100.0).round() / 100.0;
                                ws.update_config_setting(
                                    &["window", "inactive_pane_dim"],
                                    (next as f64).into(),
                                    cx,
                                );
                            },
                            move |ws, _, _, cx| {
                                let next =
                                    ((inactive_dim + 0.05).min(0.40) * 100.0).round() / 100.0;
                                ws.update_config_setting(
                                    &["window", "inactive_pane_dim"],
                                    (next as f64).into(),
                                    cx,
                                );
                            },
                            cx,
                        ),
                    ),
                ],
            )
        })
        .into_any_element()
}

pub(crate) fn cached_installed_fonts(
    cx: &mut Context<Workspace>,
) -> &'static std::collections::HashSet<String> {
    static INSTALLED: std::sync::OnceLock<std::collections::HashSet<String>> =
        std::sync::OnceLock::new();
    INSTALLED.get_or_init(|| {
        cx.text_system()
            .all_font_names()
            .into_iter()
            .map(|n| n.to_ascii_lowercase())
            .collect()
    })
}

fn font_family_grid(
    current: &str,
    bg: Hsla,
    fg: Hsla,
    accent: Hsla,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    const FONT_PRESETS: &[(&str, &str)] = &[
        ("Menlo", "Menlo"),
        ("SF Mono", "SF Mono"),
        ("JetBrains Mono", "JetBrains Mono"),
        ("Fira Code", "Fira Code"),
        ("IBM Plex Mono", "IBM Plex Mono"),
        ("Monaco", "Monaco"),
        ("Cascadia Code", "Cascadia Code"),
        ("MesloLGS NF", "MesloLGS NF"),
        ("Courier New", "Courier New"),
        ("Georgia", "Georgia"),
    ];

    let installed = cached_installed_fonts(cx);
    let border = fg.opacity(0.14);
    let mut grid = div().flex().flex_wrap().gap_2();

    let mut choices: Vec<(String, String)> = FONT_PRESETS
        .iter()
        .map(|&(label, val)| (label.to_string(), val.to_string()))
        .collect();
    if !choices
        .iter()
        .any(|(_, val)| val.eq_ignore_ascii_case(current))
        && !current.trim().is_empty()
    {
        choices.insert(0, (current.to_string(), current.to_string()));
    }

    for (idx, (label, family)) in choices.into_iter().enumerate() {
        let active = current.eq_ignore_ascii_case(&family);
        let is_installed = installed.contains(&family.to_ascii_lowercase());
        let family_for_click = family.clone();

        grid = grid.child(
            div()
                .id(gpui::SharedString::from(format!("font-card-{idx}")))
                .w(px(158.0))
                .p_2p5()
                .rounded_lg()
                .cursor_pointer()
                .bg(if active {
                    accent.opacity(0.16)
                } else {
                    bg.opacity(0.65)
                })
                .border_2()
                .border_color(if active { accent } else { border })
                .hover(|s| {
                    s.bg(if active {
                        accent.opacity(0.22)
                    } else {
                        fg.opacity(0.08)
                    })
                })
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .truncate()
                                .child(label),
                        )
                        .when(!is_installed, |el| {
                            el.child(
                                div()
                                    .text_xs()
                                    .text_color(fg.opacity(0.42))
                                    .child("fallback"),
                            )
                        }),
                )
                .child(
                    div()
                        .when(is_installed, |el| el.font_family(family))
                        .text_xs()
                        .text_color(if is_installed {
                            fg.opacity(0.85)
                        } else {
                            fg.opacity(0.45)
                        })
                        .truncate()
                        .child("Aa Bb 0O != =>"),
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.update_config_setting(
                        &["font", "family"],
                        family_for_click.clone().into(),
                        cx,
                    );
                })),
        );
    }

    grid.into_any_element()
}

fn render_font_cursor(
    cfg: &Config,
    bg: Hsla,
    fg: Hsla,
    accent: Hsla,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let font_size = cfg.font.size;
    let line_height = cfg.font.line_height;
    let ligatures = cfg.font.ligatures;
    let cursor_blink = cfg.cursor.blink;
    let cur_str = match cfg.cursor.style {
        CursorStyle::Beam => "beam",
        CursorStyle::Block => "block",
        CursorStyle::Underline => "underline",
    };

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            // Live font preview card
            div()
                .p_3p5()
                .rounded_xl()
                .bg(bg)
                .border_1()
                .border_color(fg.opacity(0.16))
                .flex()
                .flex_col()
                .gap_1p5()
                .child(div().text_xs().text_color(fg.opacity(0.55)).child(format!(
                    "Preview · {} · {:.0}px · {:.2}×",
                    cfg.font.family, font_size, line_height
                )))
                .child(
                    div()
                        .font_family(cfg.font.family.clone())
                        .text_size(px(font_size))
                        .line_height(px(font_size * line_height))
                        .text_color(fg)
                        .child("user@mac ~/proj ❯ cargo build --release => OK"),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(fg.opacity(0.75))
                        .child("Font Family (falls back to Menlo if not installed)"),
                )
                .child(font_family_grid(&cfg.font.family, bg, fg, accent, cx)),
        )
        .child(setting_card(
            fg,
            vec![
                setting_row(
                    "Font Size",
                    "Terminal glyph size in points",
                    fg,
                    stepper(
                        "font-size",
                        format!("{:.0}px", font_size),
                        fg,
                        move |ws, _, _, cx| {
                            let next = (font_size - 1.0).max(9.0) as i64;
                            ws.update_config_setting(&["font", "size"], next.into(), cx);
                        },
                        move |ws, _, _, cx| {
                            let next = (font_size + 1.0).min(32.0) as i64;
                            ws.update_config_setting(&["font", "size"], next.into(), cx);
                        },
                        cx,
                    ),
                ),
                setting_row(
                    "Line Height",
                    "Vertical spacing multiplier between rows",
                    fg,
                    stepper(
                        "line-height",
                        format!("{:.2}×", line_height),
                        fg,
                        move |ws, _, _, cx| {
                            let next = (((line_height - 0.05).max(1.0)) * 100.0).round() / 100.0;
                            ws.update_config_setting(
                                &["font", "line_height"],
                                (next as f64).into(),
                                cx,
                            );
                        },
                        move |ws, _, _, cx| {
                            let next = (((line_height + 0.05).min(2.0)) * 100.0).round() / 100.0;
                            ws.update_config_setting(
                                &["font", "line_height"],
                                (next as f64).into(),
                                cx,
                            );
                        },
                        cx,
                    ),
                ),
                setting_row(
                    "Font Ligatures",
                    "Combine multi-character operators like -> and !=",
                    fg,
                    toggle_switch(
                        "toggle-ligatures",
                        ligatures,
                        fg,
                        accent,
                        move |ws, _, _, cx| {
                            ws.update_config_setting(
                                &["font", "ligatures"],
                                (!ligatures).into(),
                                cx,
                            );
                        },
                        cx,
                    ),
                ),
            ],
        ))
        .child(setting_card(
            fg,
            vec![
                setting_row(
                    "Cursor Style",
                    "Shape of the active terminal cursor",
                    fg,
                    segmented_control(
                        "cursor-style",
                        &[
                            ("Beam", "beam"),
                            ("Block", "block"),
                            ("Underline", "underline"),
                        ],
                        cur_str,
                        fg,
                        accent,
                        &["cursor", "style"],
                        cx,
                    ),
                ),
                setting_row(
                    "Cursor Blink",
                    "Blink the cursor every 530ms when focused",
                    fg,
                    toggle_switch(
                        "cursor-blink",
                        cursor_blink,
                        fg,
                        accent,
                        move |ws, _, _, cx| {
                            ws.update_config_setting(
                                &["cursor", "blink"],
                                (!cursor_blink).into(),
                                cx,
                            );
                        },
                        cx,
                    ),
                ),
            ],
        ))
        .into_any_element()
}

fn render_shell_input(
    cfg: &Config,
    fg: Hsla,
    accent: Hsla,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let opt_meta_str = match cfg.option_as_meta {
        OptionAsMetaConfig::Left => "left",
        OptionAsMetaConfig::Both => "both",
        OptionAsMetaConfig::None => "none",
    };
    let scrollback = cfg.scrollback;

    setting_card(
        fg,
        vec![
            setting_row(
                "Default Shell",
                "Login shell spawned for new tabs and splits",
                fg,
                segmented_control(
                    "shell",
                    &[
                        ("fish", "/opt/homebrew/bin/fish"),
                        ("zsh", "/bin/zsh"),
                        ("bash", "/bin/bash"),
                    ],
                    &cfg.shell,
                    fg,
                    accent,
                    &["shell"],
                    cx,
                ),
            ),
            setting_row(
                "Option as Meta",
                "Send ESC prefix for Option+key shortcuts in fish/vim",
                fg,
                segmented_control(
                    "opt-meta",
                    &[("Left", "left"), ("Both", "both"), ("None", "none")],
                    opt_meta_str,
                    fg,
                    accent,
                    &["option_as_meta"],
                    cx,
                ),
            ),
            setting_row(
                "Scrollback History",
                "Maximum lines retained per pane (applies to new panes)",
                fg,
                stepper(
                    "scrollback",
                    format!("{}k", scrollback / 1000),
                    fg,
                    move |ws, _, _, cx| {
                        let next = scrollback.saturating_sub(5_000).max(2_000) as i64;
                        ws.update_config_setting(&["scrollback"], next.into(), cx);
                    },
                    move |ws, _, _, cx| {
                        let next = (scrollback + 5_000).min(100_000) as i64;
                        ws.update_config_setting(&["scrollback"], next.into(), cx);
                    },
                    cx,
                ),
            ),
        ],
    )
}

fn render_agents(cfg: &Config, fg: Hsla, accent: Hsla, cx: &mut Context<Workspace>) -> AnyElement {
    let notify_unfocused = cfg.agents.notify_only_when_unfocused;
    let long_cmd = cfg.agents.long_command_seconds;
    let skip_permissions = cfg.agents.claude_skip_permissions;
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
    let statuses = inspect_agent_statuses(&home);
    let is_light = fg.l < 0.5;
    let ok_col = if is_light {
        delphin_term::hex(0x40a02b)
    } else {
        delphin_term::hex(0xa6e3a1)
    };
    let warn_col = if is_light {
        delphin_term::hex(0xdf8e1d)
    } else {
        delphin_term::hex(0xfab387)
    };

    let status_rows: Vec<AnyElement> = statuses
        .into_iter()
        .map(|st| {
            let install_badge = if st.installed {
                div()
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .bg(ok_col.opacity(0.18))
                    .text_xs()
                    .text_color(ok_col)
                    .child("Installed")
            } else {
                div()
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .bg(fg.opacity(0.08))
                    .text_xs()
                    .text_color(fg.opacity(0.5))
                    .child("Not found")
            };
            let hook_badge = if st.hooks_installed {
                div()
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .bg(accent.opacity(0.2))
                    .text_xs()
                    .text_color(accent)
                    .child("Hooks Active")
            } else {
                div()
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .bg(warn_col.opacity(0.14))
                    .text_xs()
                    .text_color(if st.installed {
                        warn_col
                    } else {
                        fg.opacity(0.45)
                    })
                    .child("No hooks")
            };
            let row = div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(fg)
                                .child(st.agent.display_name()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(fg.opacity(0.6))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(st.config_path.display().to_string()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap_1p5()
                        .child(install_badge)
                        .child(hook_badge),
                );
            if st.agent != AgentKind::Claude {
                return row.into_any_element();
            }
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(row)
                .child(div().pl_4().child(setting_row(
                    "Skip Permission Prompts (Insecure)",
                    "Claude runs any command and edits any file without asking",
                    fg,
                    toggle_switch(
                        "claude-skip-permissions",
                        skip_permissions,
                        fg,
                        accent,
                        move |ws, _, _, cx| {
                            ws.update_config_setting(
                                &["agents", "claude_skip_permissions"],
                                (!skip_permissions).into(),
                                cx,
                            );
                        },
                        cx,
                    ),
                )))
                .into_any_element()
        })
        .collect();

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(setting_card(
            fg,
            vec![
                setting_row(
                    "Notify Only When Unfocused",
                    "Skip macOS alerts if the active pane is already focused",
                    fg,
                    toggle_switch(
                        "notify-unfocused",
                        notify_unfocused,
                        fg,
                        accent,
                        move |ws, _, _, cx| {
                            ws.update_config_setting(
                                &["agents", "notify_only_when_unfocused"],
                                (!notify_unfocused).into(),
                                cx,
                            );
                        },
                        cx,
                    ),
                ),
                setting_row(
                    "Long Command Threshold",
                    "Notify when a normal shell command runs longer than this",
                    fg,
                    stepper(
                        "long-cmd",
                        format!("{long_cmd}s"),
                        fg,
                        move |ws, _, _, cx| {
                            let next = long_cmd.saturating_sub(5).max(5) as i64;
                            ws.update_config_setting(&["agents", "long_command_seconds"], next.into(), cx);
                        },
                        move |ws, _, _, cx| {
                            let next = (long_cmd + 5).min(300) as i64;
                            ws.update_config_setting(&["agents", "long_command_seconds"], next.into(), cx);
                        },
                        cx,
                    ),
                ),
            ],
        ))
        .child(setting_card(fg, status_rows))
        .child(setting_card(
            fg,
            vec![setting_row(
                "Agent Hooks (agy, Claude, Codex, OpenCode, Gemini)",
                "Idempotent hook entries with *.delphin-bak backups for exact status & notifications",
                fg,
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .id("install-hooks-btn")
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .bg(accent.opacity(0.28))
                            .hover(|s| s.bg(accent.opacity(0.38)))
                            .border_1()
                            .border_color(accent)
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child("Install Hooks")
                            .on_click(cx.listener(|ws, _, _, cx| ws.run_install_hooks(cx))),
                    )
                    .child(
                        div()
                            .id("remove-hooks-btn")
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .bg(fg.opacity(0.08))
                            .hover(|s| s.bg(fg.opacity(0.16)))
                            .border_1()
                            .border_color(fg.opacity(0.16))
                            .text_xs()
                            .child("Remove")
                            .on_click(cx.listener(|ws, _, _, cx| ws.run_remove_hooks(cx))),
                    )
                    .into_any_element(),
            )],
        ))
        .into_any_element()
}

fn render_widgets(
    cfg: &Config,
    widget_draft: Option<&WidgetDraft>,
    fg: Hsla,
    accent: Hsla,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let border = fg.opacity(0.14);
    let muted = fg.opacity(0.58);

    // Interactive Widget & Panel Creator form (when open)
    let creator_card = widget_draft.map(|draft| {
        let is_edit = draft.editing_id.is_some();
        let label_focused = draft.focused_field == WidgetDraftField::Label;
        let cmd_focused = draft.focused_field == WidgetDraftField::Command;

        const ICONS: &[Option<&str>] = &[
            None,
            Some("•"),
            Some("◈"),
            Some("▸"),
            Some("⌥"),
            Some("◎"),
        ];
        let mut icon_row = div().flex().items_center().gap_1().flex_wrap();
        for (i, &ic) in ICONS.iter().enumerate() {
            let selected = draft.icon.as_deref() == ic;
            let ic_owned = ic.map(str::to_string);
            icon_row = icon_row.child(
                div()
                    .id(gpui::SharedString::from(format!("wd-icon-{i}")))
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .cursor_pointer()
                    .text_xs()
                    .border_1()
                    .border_color(if selected { accent } else { border })
                    .bg(if selected {
                        accent.opacity(0.24)
                    } else {
                        fg.opacity(0.05)
                    })
                    .text_color(fg)
                    .child(ic.unwrap_or("None"))
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.set_widget_draft_icon(ic_owned.clone(), cx);
                    })),
            );
        }

        let mut mode_row = div().flex().items_center().gap_1();
        for (lbl, mode) in [
            ("Chip", WidgetDisplayMode::Chip),
            ("Card", WidgetDisplayMode::Card),
            ("Progress", WidgetDisplayMode::Progress),
            ("Log Panel", WidgetDisplayMode::Log),
        ] {
            let active = draft.display_mode == mode;
            mode_row = mode_row.child(
                div()
                    .id(gpui::SharedString::from(format!("wd-mode-{lbl}")))
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .cursor_pointer()
                    .text_xs()
                    .border_1()
                    .border_color(if active { accent } else { border })
                    .bg(if active {
                        accent.opacity(0.24)
                    } else {
                        fg.opacity(0.05)
                    })
                    .text_color(fg)
                    .child(lbl)
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.set_widget_draft_display_mode(mode, cx);
                    })),
            );
        }

        let mut loc_row = div().flex().items_center().gap_1();
        for (lbl, loc) in [
            ("Statusbar", WidgetLocation::Statusbar),
            ("Sidebar", WidgetLocation::Sidebar),
            ("Both", WidgetLocation::Both),
        ] {
            let active = draft.location == loc;
            loc_row = loc_row.child(
                div()
                    .id(gpui::SharedString::from(format!("wd-loc-{lbl}")))
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .cursor_pointer()
                    .text_xs()
                    .border_1()
                    .border_color(if active { accent } else { border })
                    .bg(if active {
                        accent.opacity(0.24)
                    } else {
                        fg.opacity(0.05)
                    })
                    .text_color(fg)
                    .child(lbl)
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.set_widget_draft_location(loc, cx);
                    })),
            );
        }

        let mut int_row = div().flex().items_center().gap_1().flex_wrap();
        for (lbl, secs) in [
            ("1s", 1u64),
            ("2s", 2),
            ("5s", 5),
            ("10s", 10),
            ("30s", 30),
            ("60s", 60),
            ("5m", 300),
        ] {
            let active = draft.interval_secs == secs;
            int_row = int_row.child(
                div()
                    .id(gpui::SharedString::from(format!("wd-int-{lbl}")))
                    .px_2()
                    .py_0p5()
                    .rounded_sm()
                    .cursor_pointer()
                    .text_xs()
                    .border_1()
                    .border_color(if active { accent } else { border })
                    .bg(if active {
                        accent.opacity(0.24)
                    } else {
                        fg.opacity(0.05)
                    })
                    .text_color(fg)
                    .child(lbl)
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.set_widget_draft_interval(secs, cx);
                    })),
            );
        }

        const COLORS: &[(&str, Option<&str>)] = &[
            ("Auto", None),
            ("Green", Some("#a6e3a1")),
            ("Blue", Some("#89b4fa")),
            ("Mauve", Some("#cba6f7")),
            ("Peach", Some("#fab387")),
            ("Yellow", Some("#f9e2af")),
            ("Red", Some("#f38ba8")),
            ("Teal", Some("#94e2d5")),
        ];
        let mut col_row = div().flex().items_center().gap_1p5().flex_wrap();
        for &(name, hex_opt) in COLORS {
            let selected = match (draft.color.as_deref(), hex_opt) {
                (None, None) => true,
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                _ => false,
            };
            let hex_owned = hex_opt.map(str::to_string);
            if let Some(hex_val) = hex_opt {
                let c = parse_hex_color(hex_val).unwrap_or(accent);
                col_row = col_row.child(
                    div()
                        .id(gpui::SharedString::from(format!("wd-col-{name}")))
                        .w(px(18.0))
                        .h(px(18.0))
                        .rounded_full()
                        .cursor_pointer()
                        .bg(c)
                        .border_2()
                        .border_color(if selected { fg } else { gpui::transparent_black() })
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.set_widget_draft_color(hex_owned.clone(), cx);
                        })),
                );
            } else {
                col_row = col_row.child(
                    div()
                        .id("wd-col-auto")
                        .px_2()
                        .py_0p5()
                        .rounded_sm()
                        .cursor_pointer()
                        .text_xs()
                        .border_1()
                        .border_color(if selected { accent } else { border })
                        .bg(if selected {
                            accent.opacity(0.22)
                        } else {
                            fg.opacity(0.05)
                        })
                        .text_color(fg)
                        .child("Accent")
                        .on_click(cx.listener(|ws, _, _, cx| {
                            ws.set_widget_draft_color(None, cx);
                        })),
                );
            }
        }

        let preview = if draft.test_running {
            Some(
                div()
                    .p_2()
                    .rounded_sm()
                    .bg(fg.opacity(0.05))
                    .text_xs()
                    .text_color(muted)
                    .child("Running command…"),
            )
        } else {
            draft.test_output.as_ref().map(|res| match res {
                Ok(out) => div()
                    .p_2()
                    .rounded_sm()
                    .bg(delphin_term::hex_alpha(0xa6e3a1, 0.12))
                    .border_1()
                    .border_color(delphin_term::hex_alpha(0xa6e3a1, 0.4))
                    .font_family(cfg.font.family.clone())
                    .text_xs()
                    .text_color(fg)
                    .child(out.clone()),
                Err(err) => div()
                    .p_2()
                    .rounded_sm()
                    .bg(delphin_term::hex_alpha(0xf38ba8, 0.12))
                    .border_1()
                    .border_color(delphin_term::hex_alpha(0xf38ba8, 0.4))
                    .text_xs()
                    .text_color(delphin_term::hex(0xf38ba8))
                    .child(err.clone()),
            })
        };

        div()
            .p_3()
            .rounded_lg()
            .bg(accent.opacity(0.07))
            .border_1()
            .border_color(accent.opacity(0.45))
            .flex()
            .flex_col()
            .gap_2p5()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(accent)
                            .child(if is_edit {
                                "Edit Widget"
                            } else {
                                "New Widget"
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("Tab switches fields · ⌘↩ saves · Esc cancels"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_xs().text_color(muted).child("Label"))
                    .child(
                        div()
                            .id("wd-input-label")
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .cursor_text()
                            .bg(fg.opacity(0.06))
                            .border_1()
                            .border_color(if label_focused { accent } else { border })
                            .text_xs()
                            .text_color(if draft.label.is_empty() && !label_focused {
                                muted
                            } else {
                                fg
                            })
                            .child(if label_focused {
                                format!("{}▌", draft.label)
                            } else if draft.label.is_empty() {
                                "e.g. Git Status, Docker, Battery…".to_string()
                            } else {
                                draft.label.clone()
                            })
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.set_widget_draft_field(WidgetDraftField::Label, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("Shell Command (plain text, multi-line log, or JSON {text, percent, color})"),
                    )
                    .child(
                        div()
                            .id("wd-input-cmd")
                            .px_2p5()
                            .py_1p5()
                            .rounded_md()
                            .cursor_text()
                            .bg(fg.opacity(0.06))
                            .border_1()
                            .border_color(if cmd_focused { accent } else { border })
                            .font_family(cfg.font.family.clone())
                            .text_xs()
                            .text_color(if draft.command.is_empty() && !cmd_focused {
                                muted
                            } else {
                                fg
                            })
                            .child(if cmd_focused {
                                format!("{}▌", draft.command)
                            } else if draft.command.is_empty() {
                                "e.g. git status -sb".to_string()
                            } else {
                                draft.command.clone()
                            })
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.set_widget_draft_field(WidgetDraftField::Command, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(div().text_xs().text_color(muted).child("Icon"))
                    .child(icon_row),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_xs().text_color(muted).child("Panel Style"))
                            .child(mode_row),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_xs().text_color(muted).child("Placement"))
                            .child(loc_row),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_xs().text_color(muted).child("Refresh"))
                            .child(int_row),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().text_xs().text_color(muted).child("Color"))
                            .child(col_row),
                    ),
            )
            .children(preview)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pt_1()
                    .child(
                        div()
                            .id("wd-test-btn")
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .bg(fg.opacity(0.08))
                            .hover(|s| s.bg(fg.opacity(0.16)))
                            .border_1()
                            .border_color(border)
                            .text_xs()
                            .text_color(fg)
                            .child(if draft.test_running {
                                "Testing…"
                            } else {
                                "▶ Test Command"
                            })
                            .on_click(cx.listener(|ws, _, _, cx| {
                                ws.test_widget_draft(cx);
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("wd-cancel-btn")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .bg(fg.opacity(0.06))
                                    .hover(|s| s.bg(fg.opacity(0.14)))
                                    .text_xs()
                                    .text_color(muted)
                                    .child("Cancel")
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.cancel_widget_draft(cx);
                                    })),
                            )
                            .child(
                                div()
                                    .id("wd-save-btn")
                                    .px_3()
                                    .py_1()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .bg(accent.opacity(0.28))
                                    .hover(|s| s.bg(accent.opacity(0.4)))
                                    .border_1()
                                    .border_color(accent)
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(fg)
                                    .child(if is_edit {
                                        "Update Widget"
                                    } else {
                                        "Save Widget / Panel"
                                    })
                                    .on_click(cx.listener(|ws, _, _, cx| {
                                        ws.save_widget_draft(cx);
                                    })),
                            ),
                    ),
            )
            .with_animation(
                "widget-creator-enter",
                Animation::new(Duration::from_millis(140)).with_easing(ease_out_quint()),
                |el, delta| el.opacity(0.2 + 0.8 * delta).mt(px(6.0 * (1.0 - delta))),
            )
    });

    let total_widgets = cfg.widget.len();
    let mut rows: Vec<AnyElement> = Vec::new();
    for (idx, w) in cfg.widget.iter().enumerate() {
        let id_toggle = w.id.clone();
        let id_remove = w.id.clone();
        let id_edit = w.id.clone();
        let id_up = w.id.clone();
        let id_down = w.id.clone();
        let is_custom = w.kind == WidgetKind::Command;
        let desc = match (&w.kind, &w.command) {
            (WidgetKind::AgyTokens, _) => {
                "Live Antigravity 5h subscription limit remaining, model & context bar".to_string()
            }
            (WidgetKind::Cpu, _) => "Real-time macOS CPU load percentage".to_string(),
            (WidgetKind::Memory, _) => "Live macOS RAM used vs total GB".to_string(),
            (WidgetKind::Git, _) => "Active pane's Git branch from .git/HEAD".to_string(),
            (WidgetKind::Clock, _) => "Local time (HH:MM)".to_string(),
            (WidgetKind::Command, Some(cmd)) => {
                format!("{} ({}s): {cmd}", w.display_mode.as_str(), w.interval_secs)
            }
            (WidgetKind::Command, None) => "Custom command widget".to_string(),
        };
        let label_display = match w.icon.as_deref().filter(|s| !s.is_empty()) {
            Some(ic) => format!("{ic} {}", w.label),
            None => w.label.clone(),
        };

        let mut loc_seg = div()
            .flex()
            .items_center()
            .p(px(2.0))
            .rounded_md()
            .bg(fg.opacity(0.06))
            .border_1()
            .border_color(border)
            .gap_0p5();

        for (loc_label, loc_val) in [
            ("Bar", WidgetLocation::Statusbar),
            ("Side", WidgetLocation::Sidebar),
            ("Both", WidgetLocation::Both),
        ] {
            let active = w.location == loc_val;
            let id_loc = w.id.clone();
            loc_seg = loc_seg.child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "wloc-{}-{loc_label}",
                        w.id
                    )))
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .cursor_pointer()
                    .text_xs()
                    .bg(if active {
                        accent.opacity(0.28)
                    } else {
                        gpui::transparent_black()
                    })
                    .hover(|s| s.bg(fg.opacity(0.12)))
                    .text_color(if active { fg } else { fg.opacity(0.68) })
                    .child(loc_label)
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.set_widget_location(&id_loc, loc_val, cx);
                    })),
            );
        }

        let toggle = div()
            .id(gpui::SharedString::from(format!("wtog-{}", w.id)))
            .w(px(34.0))
            .h(px(18.0))
            .p(px(2.0))
            .rounded_full()
            .cursor_pointer()
            .flex()
            .items_center()
            .when(w.enabled, |el| el.justify_end().bg(accent))
            .when(!w.enabled, |el| el.justify_start().bg(fg.opacity(0.22)))
            .child(
                div()
                    .w(px(14.0))
                    .h(px(14.0))
                    .rounded_full()
                    .bg(gpui::white()),
            )
            .on_click(cx.listener(move |ws, _, _, cx| {
                ws.toggle_widget(&id_toggle, cx);
            }));

        let can_up = idx > 0;
        let can_down = idx + 1 < total_widgets;
        let reorder_btns = div()
            .flex()
            .items_center()
            .gap_0p5()
            .child(
                div()
                    .id(gpui::SharedString::from(format!("wup-{}", w.id)))
                    .px_1()
                    .py_0p5()
                    .rounded_sm()
                    .when(can_up, |el| {
                        el.cursor_pointer()
                            .hover(|s| s.bg(fg.opacity(0.12)).text_color(fg))
                    })
                    .text_xs()
                    .text_color(if can_up { muted } else { fg.opacity(0.2) })
                    .child("↑")
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        if can_up {
                            ws.move_widget(&id_up, -1, cx);
                        }
                    })),
            )
            .child(
                div()
                    .id(gpui::SharedString::from(format!("wdn-{}", w.id)))
                    .px_1()
                    .py_0p5()
                    .rounded_sm()
                    .when(can_down, |el| {
                        el.cursor_pointer()
                            .hover(|s| s.bg(fg.opacity(0.12)).text_color(fg))
                    })
                    .text_xs()
                    .text_color(if can_down { muted } else { fg.opacity(0.2) })
                    .child("↓")
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        if can_down {
                            ws.move_widget(&id_down, 1, cx);
                        }
                    })),
            );

        let edit_btn = is_custom.then(|| {
            div()
                .id(gpui::SharedString::from(format!("wedit-{}", w.id)))
                .px_1p5()
                .py_0p5()
                .rounded_sm()
                .cursor_pointer()
                .text_xs()
                .text_color(accent)
                .hover(|s| s.bg(accent.opacity(0.18)))
                .child("✎")
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.start_edit_widget(&id_edit, window, cx);
                }))
        });

        let remove_btn = is_custom.then(|| {
            div()
                .id(gpui::SharedString::from(format!("wdel-{}", w.id)))
                .px_1p5()
                .py_0p5()
                .rounded_sm()
                .cursor_pointer()
                .text_xs()
                .text_color(fg.opacity(0.55))
                .hover(|s| s.bg(fg.opacity(0.14)).text_color(fg))
                .child("×")
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.remove_widget(&id_remove, cx);
                }))
        });

        rows.push(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w_0()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(fg)
                                .child(label_display),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(desc),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap_1p5()
                        .child(reorder_btns)
                        .child(loc_seg)
                        .child(toggle)
                        .children(edit_btn)
                        .children(remove_btn),
                )
                .into_any_element(),
        );
    }

    let template_btn = |id: &'static str,
                        title: &'static str,
                        sample: WidgetConfig,
                        cx: &mut Context<Workspace>| {
        div()
            .id(id)
            .px_2p5()
            .py_1()
            .rounded_md()
            .cursor_pointer()
            .bg(fg.opacity(0.07))
            .hover(|s| s.bg(accent.opacity(0.22)))
            .border_1()
            .border_color(border)
            .text_xs()
            .text_color(fg)
            .child(title)
            .on_click(cx.listener(move |ws, _, _, cx| {
                ws.add_sample_widget(sample.clone(), cx);
            }))
    };

    div()
        .flex()
        .flex_col()
        .gap_4()
        .when(widget_draft.is_none(), |el| {
            el.child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("Build custom statusbar widgets or live multi-line sidebar panels"),
                    )
                    .child(
                        div()
                            .id("open-widget-creator-btn")
                            .px_3()
                            .py_1p5()
                            .rounded_md()
                            .cursor_pointer()
                            .bg(accent.opacity(0.24))
                            .hover(|s| s.bg(accent.opacity(0.36)))
                            .border_1()
                            .border_color(accent)
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .child("+ New Widget / Panel")
                            .on_click(cx.listener(|ws, _, window, cx| {
                                ws.start_new_widget(window, cx);
                            })),
                    ),
            )
        })
        .children(creator_card)
        .child(setting_card(fg, rows))
        .child(setting_card(
            fg,
            vec![
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(fg)
                            .child("One-Click Widget & Panel Templates"),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_2()
                            .child(template_btn(
                                "tpl-battery",
                                "+ Battery",
                                WidgetConfig {
                                    id: "battery".into(),
                                    kind: WidgetKind::Command,
                                    label: "Battery".into(),
                                    icon: None,
                                    command: Some(
                                        "pmset -g batt | grep -o '[0-9]*%' | head -n1".into(),
                                    ),
                                    interval_secs: 30,
                                    location: WidgetLocation::Both,
                                    display_mode: WidgetDisplayMode::Progress,
                                    color: Some("#a6e3a1".into()),
                                    enabled: true,
                                },
                                cx,
                            ))
                            .child(template_btn(
                                "tpl-disk",
                                "+ Disk Free",
                                WidgetConfig {
                                    id: "disk".into(),
                                    kind: WidgetKind::Command,
                                    label: "SSD".into(),
                                    icon: None,
                                    command: Some(
                                        "df -h / | awk 'NR==2{print $4\" free (\"$5\")\"}'".into(),
                                    ),
                                    interval_secs: 60,
                                    location: WidgetLocation::Sidebar,
                                    display_mode: WidgetDisplayMode::Progress,
                                    color: Some("#89b4fa".into()),
                                    enabled: true,
                                },
                                cx,
                            ))
                            .child(template_btn(
                                "tpl-git-status",
                                "+ Git Status",
                                WidgetConfig {
                                    id: "git_status".into(),
                                    kind: WidgetKind::Command,
                                    label: "Git Status".into(),
                                    icon: None,
                                    command: Some("git status -sb 2>/dev/null || echo 'Not a git repo'".into()),
                                    interval_secs: 5,
                                    location: WidgetLocation::Sidebar,
                                    display_mode: WidgetDisplayMode::Log,
                                    color: Some("#cba6f7".into()),
                                    enabled: true,
                                },
                                cx,
                            ))
                            .child(template_btn(
                                "tpl-ports",
                                "+ Listening Ports",
                                WidgetConfig {
                                    id: "ports".into(),
                                    kind: WidgetKind::Command,
                                    label: "Ports".into(),
                                    icon: None,
                                    command: Some(
                                        "lsof -iTCP -sTCP:LISTEN -n -P 2>/dev/null | awk 'NR>1{print $1, $9}' | sort -u | head -n 8".into(),
                                    ),
                                    interval_secs: 15,
                                    location: WidgetLocation::Sidebar,
                                    display_mode: WidgetDisplayMode::Log,
                                    color: Some("#94e2d5".into()),
                                    enabled: true,
                                },
                                cx,
                            ))
                            .child(template_btn(
                                "tpl-docker",
                                "+ Docker",
                                WidgetConfig {
                                    id: "docker".into(),
                                    kind: WidgetKind::Command,
                                    label: "Docker".into(),
                                    icon: None,
                                    command: Some(
                                        "docker ps --format '{{.Names}} · {{.Status}}' 2>/dev/null | head -n 6".into(),
                                    ),
                                    interval_secs: 15,
                                    location: WidgetLocation::Sidebar,
                                    display_mode: WidgetDisplayMode::Log,
                                    color: Some("#89b4fa".into()),
                                    enabled: true,
                                },
                                cx,
                            ))
                            .child(template_btn(
                                "tpl-local-ip",
                                "+ Local IP",
                                WidgetConfig {
                                    id: "local_ip".into(),
                                    kind: WidgetKind::Command,
                                    label: "IP".into(),
                                    icon: None,
                                    command: Some("ipconfig getifaddr en0 || ipconfig getifaddr en1".into()),
                                    interval_secs: 60,
                                    location: WidgetLocation::Statusbar,
                                    display_mode: WidgetDisplayMode::Chip,
                                    color: Some("#f9e2af".into()),
                                    enabled: true,
                                },
                                cx,
                            )),
                    )
                    .into_any_element(),
            ],
        ))
        .into_any_element()
}

fn render_quick_terminal(
    cfg: &Config,
    fg: Hsla,
    accent: Hsla,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let qt_height = cfg.quick_terminal.height;

    setting_card(
        fg,
        vec![
            setting_row(
                "Global Hotkey",
                "System-wide shortcut to summon the drop-down terminal (live rebound)",
                fg,
                segmented_control(
                    "qt-hk",
                    &[
                        ("⌥D", "alt-d"),
                        ("⌥Space", "alt-space"),
                        ("⌃`", "ctrl-grave"),
                    ],
                    &cfg.quick_terminal.hotkey,
                    fg,
                    accent,
                    &["quick_terminal", "hotkey"],
                    cx,
                ),
            ),
            setting_row(
                "Panel Height",
                "Fraction of display height occupied by the quick terminal",
                fg,
                stepper(
                    "qt-h",
                    format!("{:.0}%", qt_height * 100.0),
                    fg,
                    move |ws, _, _, cx| {
                        let next = ((qt_height - 0.05).max(0.25) * 100.0).round() / 100.0;
                        ws.update_config_setting(
                            &["quick_terminal", "height"],
                            (next as f64).into(),
                            cx,
                        );
                    },
                    move |ws, _, _, cx| {
                        let next = ((qt_height + 0.05).min(0.8) * 100.0).round() / 100.0;
                        ws.update_config_setting(
                            &["quick_terminal", "height"],
                            (next as f64).into(),
                            cx,
                        );
                    },
                    cx,
                ),
            ),
            setting_row(
                "Test Quick Terminal",
                "Toggle the drop-down panel immediately",
                fg,
                div()
                    .id("test-qt-btn")
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(fg.opacity(0.08))
                    .hover(|s| s.bg(fg.opacity(0.16)))
                    .border_1()
                    .border_color(fg.opacity(0.16))
                    .text_xs()
                    .child("Toggle Now")
                    .on_click(cx.listener(|ws, _, _, cx| ws.trigger_quick_terminal(cx)))
                    .into_any_element(),
            ),
        ],
    )
}

fn render_shortcuts(
    cfg: &Config,
    recording_keybind: Option<&str>,
    fg: Hsla,
    accent: Hsla,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let border = fg.opacity(0.14);
    let muted = fg.opacity(0.58);
    let is_light = fg.l < 0.5;
    let warn_col = if is_light {
        delphin_term::hex(0xdf8e1d)
    } else {
        delphin_term::hex(0xfab387)
    };

    let mut counts: HashMap<String, usize> = HashMap::new();
    for spec in ACTION_SPECS {
        let (keys, _) = active_keys_for(spec.id, &cfg.keybind);
        let norm = normalize_keybind_spec(&keys);
        if !norm.is_empty() {
            *counts.entry(norm).or_insert(0) += 1;
        }
    }

    let mut rows: Vec<AnyElement> = ACTION_SPECS
        .iter()
        .map(|spec| {
            let (keys, is_custom) = active_keys_for(spec.id, &cfg.keybind);
            let norm = normalize_keybind_spec(&keys);
            let is_conflict = counts.get(&norm).copied().unwrap_or(0) > 1;
            let is_recording = recording_keybind == Some(spec.id);
            let id_rec = spec.id;
            let id_reset = spec.id;
            let disp = format_display_shortcut(&keys);
            let pill_label = if is_recording {
                "Press new shortcut… (Esc)".to_string()
            } else if disp.is_empty() {
                if keys.is_empty() {
                    "Unbound".to_string()
                } else {
                    keys.clone()
                }
            } else {
                disp
            };

            let key_pill = div()
                .id(gpui::SharedString::from(format!("kb-rec-{}", spec.id)))
                .px_2p5()
                .py_0p5()
                .rounded_sm()
                .cursor_pointer()
                .bg(if is_recording {
                    accent.opacity(0.32)
                } else if is_conflict {
                    warn_col.opacity(0.18)
                } else if is_custom {
                    accent.opacity(0.18)
                } else {
                    fg.opacity(0.08)
                })
                .border_1()
                .border_color(if is_conflict {
                    warn_col
                } else if is_recording || is_custom {
                    accent
                } else {
                    border
                })
                .hover(|s| s.bg(accent.opacity(0.24)))
                .text_color(if is_recording {
                    fg
                } else if is_conflict {
                    warn_col
                } else {
                    accent
                })
                .child(pill_label)
                .on_click(cx.listener(move |ws, _, window, cx| {
                    ws.start_keybind_record(id_rec, window, cx);
                }));

            let conflict_badge = is_conflict.then(|| {
                div()
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .bg(warn_col.opacity(0.18))
                    .text_color(warn_col)
                    .child("Conflict")
            });

            let reset_btn = is_custom.then(|| {
                div()
                    .id(gpui::SharedString::from(format!("kb-rst-{}", spec.id)))
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .cursor_pointer()
                    .bg(fg.opacity(0.06))
                    .hover(|s| s.bg(fg.opacity(0.14)))
                    .text_color(muted)
                    .child("Reset")
                    .on_click(cx.listener(move |ws, _, _, cx| {
                        ws.reset_keybind(id_reset, cx);
                    }))
            });

            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .text_xs()
                .child(div().text_color(fg.opacity(0.88)).child(spec.label))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .children(conflict_badge)
                        .child(key_pill)
                        .children(reset_btn),
                )
                .into_any_element()
        })
        .collect();

    rows.push(
        div()
            .flex()
            .items_center()
            .justify_between()
            .text_xs()
            .child(div().text_color(muted).child("Quick Terminal (Global)"))
            .child(
                div()
                    .px_2p5()
                    .py_0p5()
                    .rounded_sm()
                    .bg(fg.opacity(0.06))
                    .border_1()
                    .border_color(border)
                    .text_color(muted)
                    .child({
                        let disp = format_display_shortcut(&cfg.quick_terminal.hotkey);
                        if disp.is_empty() {
                            cfg.quick_terminal.hotkey.clone()
                        } else {
                            disp
                        }
                    }),
            )
            .into_any_element(),
    );

    setting_card(fg, rows)
}
