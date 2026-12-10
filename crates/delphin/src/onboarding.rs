//! First-launch Setup Wizard overlay: macOS permissions, theme, font, and agent harness connectors.

use std::path::PathBuf;

use delphin_agents::{all_known_targets, detect_installed_targets, install_selected};
use delphin_config::{
    AppearanceMode, Config, CursorStyle, THEME_FAMILIES, default_config_dir, default_config_path,
    load_theme, update_config_file,
};
use delphin_ipc::AgentKind;
use delphin_macos::{
    MacPrivacyPane, PermissionState, inspect_macos_permissions, open_macos_privacy_pane,
    register_finder_services_now, request_notification_permission,
};
use delphin_term::parse_hex_color;
use gpui::{AnyElement, Context, Hsla, div, prelude::*, px};

use crate::palette::{OnboardingState, OnboardingStep, OverlayMode};
use crate::workspace::Workspace;

const FONT_CHOICES: &[(&str, &str)] = &[
    ("Menlo", "Menlo"),
    ("SF Mono", "SF Mono"),
    ("JetBrains Mono", "JetBrains Mono"),
    ("Fira Code", "Fira Code"),
    ("IBM Plex Mono", "IBM Plex Mono"),
    ("Monaco", "Monaco"),
    ("Cascadia Code", "Cascadia Code"),
    ("MesloLGS NF", "MesloLGS NF"),
];

pub fn build_initial_onboarding_state() -> OnboardingState {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
    let detected: Vec<AgentKind> = detect_installed_targets(&home)
        .into_iter()
        .map(|t| t.agent)
        .collect();
    OnboardingState {
        step: OnboardingStep::Permissions,
        selected_harnesses: detected.clone(),
        detected_harnesses: detected,
        finder_registered: false,
        notifications_prompted: false,
    }
}

impl Workspace {
    pub fn open_setup_wizard(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.overlay = Some(OverlayMode::Onboarding(build_initial_onboarding_state()));
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    pub fn skip_onboarding(&mut self, cx: &mut Context<Self>) {
        let path = default_config_path();
        let _ = update_config_file(&path, &["setup_completed"], true.into());
        if self.config.agents.hooks_consent == delphin_config::HooksConsent::Ask {
            let _ = update_config_file(&path, &["agents", "hooks_consent"], "declined".into());
        }
        self.reload_config(cx);
        self.overlay = None;
        cx.notify();
    }

    pub fn finish_onboarding(&mut self, cx: &mut Context<Self>) {
        let selected = match &self.overlay {
            Some(OverlayMode::Onboarding(st)) => st.selected_harnesses.clone(),
            _ => Vec::new(),
        };
        let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
        let path = default_config_path();
        let _ = update_config_file(&path, &["setup_completed"], true.into());

        if selected.is_empty() {
            let _ = update_config_file(&path, &["agents", "hooks_consent"], "declined".into());
            self.reload_config(cx);
            self.overlay = None;
            self.show_toast("Delphin setup complete".into(), cx);
        } else {
            match install_selected(&home, &selected) {
                Ok(paths) => {
                    let _ =
                        update_config_file(&path, &["agents", "hooks_consent"], "accepted".into());
                    self.reload_config(cx);
                    self.overlay = None;
                    self.show_toast(
                        format!("Setup complete · {} harness hook(s) configured", paths.len()),
                        cx,
                    );
                }
                Err(e) => {
                    self.show_toast(format!("Hook setup failed: {e}"), cx);
                }
            }
        }
        cx.notify();
    }
}

pub fn render_onboarding_modal(
    state: &OnboardingState,
    cfg: &Config,
    effective_dark: bool,
    bg: Hsla,
    fg: Hsla,
    accent: Hsla,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let border = fg.opacity(0.12);
    let muted = fg.opacity(0.6);
    let card_bg = fg.opacity(0.045);

    let mut stepper = div().flex().items_center().gap_1p5();
    for (idx, step) in OnboardingStep::ALL.iter().enumerate() {
        let active = state.step == *step;
        let target_step = *step;
        stepper = stepper.child(
            div()
                .id(gpui::SharedString::from(format!("onb-step-{idx}")))
                .px_2p5()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .text_xs()
                .bg(if active { accent.opacity(0.2) } else { card_bg })
                .border_1()
                .border_color(if active { accent.opacity(0.65) } else { border })
                .text_color(if active { accent } else { muted })
                .font_weight(if active {
                    gpui::FontWeight::SEMIBOLD
                } else {
                    gpui::FontWeight::NORMAL
                })
                .child(format!("{}. {}", idx + 1, step.title()))
                .on_click(cx.listener(move |ws, _, _, cx| {
                    if let Some(OverlayMode::Onboarding(st)) = &mut ws.overlay {
                        st.step = target_step;
                        cx.notify();
                    }
                })),
        );
    }

    let body = match state.step {
        OnboardingStep::Permissions => render_permissions_step(state, fg, accent, card_bg, border, muted, cx),
        OnboardingStep::Theme => render_theme_step(cfg, effective_dark, bg, fg, accent, card_bg, border, muted, cx),
        OnboardingStep::Font => render_font_step(cfg, bg, fg, accent, card_bg, border, muted, cx),
        OnboardingStep::Harnesses => render_harnesses_step(state, fg, accent, card_bg, border, muted, cx),
    };

    let prev_step = state.step.prev();
    let next_step = state.step.next();

    div()
        .w(px(620.0))
        .max_w(px(620.0))
        .bg(bg.opacity(0.98))
        .border_1()
        .border_color(border)
        .rounded_xl()
        .shadow_lg()
        .p_5()
        .flex()
        .flex_col()
        .gap_4()
        .text_color(fg)
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_base()
                        .font_weight(gpui::FontWeight::BOLD)
                        .child("Welcome to Delphin"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("Configure macOS permissions, theme, font, and coding agent connectors."),
                ),
        )
        .child(stepper)
        .child(body)
        .child(
            div()
                .pt_2()
                .border_t_1()
                .border_color(border)
                .flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .id("onb-skip")
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .cursor_pointer()
                        .text_xs()
                        .text_color(muted)
                        .hover(|s| s.bg(card_bg).text_color(fg))
                        .child("Skip Setup")
                        .on_click(cx.listener(|ws, _, _, cx| ws.skip_onboarding(cx))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when_some(prev_step, |el, prev| {
                            el.child(
                                div()
                                    .id("onb-back")
                                    .px_3()
                                    .py_1p5()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .bg(card_bg)
                                    .border_1()
                                    .border_color(border)
                                    .hover(|s| s.bg(fg.opacity(0.1)))
                                    .text_xs()
                                    .child("Back")
                                    .on_click(cx.listener(move |ws, _, _, cx| {
                                        if let Some(OverlayMode::Onboarding(st)) = &mut ws.overlay {
                                            st.step = prev;
                                            cx.notify();
                                        }
                                    })),
                            )
                        })
                        .child(if let Some(next) = next_step {
                            div()
                                .id("onb-next")
                                .px_4()
                                .py_1p5()
                                .rounded_md()
                                .cursor_pointer()
                                .bg(accent.opacity(0.28))
                                .border_1()
                                .border_color(accent)
                                .hover(|s| s.bg(accent.opacity(0.4)))
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child("Continue")
                                .on_click(cx.listener(move |ws, _, _, cx| {
                                    if let Some(OverlayMode::Onboarding(st)) = &mut ws.overlay {
                                        st.step = next;
                                        cx.notify();
                                    }
                                }))
                                .into_any_element()
                        } else {
                            let cnt = state.selected_harnesses.len();
                            let finish_lbl = if cnt > 0 {
                                format!("Finish & Install ({cnt})")
                            } else {
                                "Finish Setup".to_string()
                            };
                            div()
                                .id("onb-finish")
                                .px_4()
                                .py_1p5()
                                .rounded_md()
                                .cursor_pointer()
                                .bg(accent.opacity(0.32))
                                .border_1()
                                .border_color(accent)
                                .hover(|s| s.bg(accent.opacity(0.45)))
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(finish_lbl)
                                .on_click(cx.listener(|ws, _, _, cx| ws.finish_onboarding(cx)))
                                .into_any_element()
                        }),
                ),
        )
        .into_any_element()
}

fn render_permissions_step(
    state: &OnboardingState,
    fg: Hsla,
    accent: Hsla,
    card_bg: Hsla,
    border: Hsla,
    muted: Hsla,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let perms = inspect_macos_permissions();
    let fda_label = match perms.full_disk_access {
        PermissionState::Granted => "✓ Granted",
        PermissionState::NotGranted => "Not Granted",
        PermissionState::Unknown => "Optional",
    };

    let perm_row = |title: &'static str,
                    desc: &'static str,
                    badge: &str,
                    action: Option<AnyElement>| {
        div()
            .p_3()
            .rounded_lg()
            .bg(card_bg)
            .border_1()
            .border_color(border)
            .flex()
            .justify_between()
            .items_center()
            .gap_3()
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
                            .gap_2()
                            .child(div().text_xs().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(fg.opacity(0.08))
                                    .text_xs()
                                    .text_color(muted)
                                    .child(badge.to_string()),
                            ),
                    )
                    .child(div().text_xs().text_color(muted).child(desc)),
            )
            .children(action)
    };

    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(perm_row(
            "Notifications",
            "Receive macOS alerts when coding agents need approval or finish.",
            if state.notifications_prompted {
                "✓ Prompted"
            } else if perms.bundled_app {
                "Recommended"
            } else {
                "Needs .app bundle"
            },
            Some(
                div()
                    .flex()
                    .gap_1p5()
                    .child(
                        div()
                            .id("perm-notif-req")
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .bg(accent.opacity(0.2))
                            .hover(|s| s.bg(accent.opacity(0.32)))
                            .text_xs()
                            .text_color(accent)
                            .child("Allow")
                            .on_click(cx.listener(|ws, _, _, cx| {
                                request_notification_permission();
                                if let Some(OverlayMode::Onboarding(st)) = &mut ws.overlay {
                                    st.notifications_prompted = true;
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("perm-notif-sys")
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .cursor_pointer()
                            .bg(fg.opacity(0.08))
                            .hover(|s| s.bg(fg.opacity(0.16)))
                            .text_xs()
                            .child("Settings")
                            .on_click(cx.listener(|_, _, _, _| {
                                open_macos_privacy_pane(MacPrivacyPane::Notifications);
                            })),
                    )
                    .into_any_element(),
            ),
        ))
        .child(perm_row(
            "Full Disk Access",
            "Optional: allows terminal shells to read protected folders without extra TCC prompts.",
            fda_label,
            Some(
                div()
                    .id("perm-fda-open")
                    .px_2p5()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(fg.opacity(0.08))
                    .hover(|s| s.bg(fg.opacity(0.16)))
                    .text_xs()
                    .child("Open Privacy Settings")
                    .on_click(cx.listener(|_, _, _, _| {
                        open_macos_privacy_pane(MacPrivacyPane::FullDiskAccess);
                    }))
                    .into_any_element(),
            ),
        ))
        .child(perm_row(
            "Finder Right-Click Services",
            "Adds \"Open in Delphin\" & \"New Delphin Window Here\" to Finder context menus.",
            if state.finder_registered {
                "✓ Registered"
            } else {
                "Optional"
            },
            Some(
                div()
                    .id("perm-finder-reg")
                    .px_2p5()
                    .py_1()
                    .rounded_md()
                    .cursor_pointer()
                    .bg(accent.opacity(0.18))
                    .hover(|s| s.bg(accent.opacity(0.3)))
                    .text_xs()
                    .text_color(accent)
                    .child("Register Now")
                    .on_click(cx.listener(|ws, _, _, cx| {
                        let ok = register_finder_services_now();
                        if let Some(OverlayMode::Onboarding(st)) = &mut ws.overlay {
                            st.finder_registered = ok;
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            ),
        ))
        .child(perm_row(
            "Global Quick Terminal (⌥D)",
            "Uses native Carbon hotkeys — no Accessibility permission required.",
            "✓ Ready",
            None,
        ))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_theme_step(
    cfg: &Config,
    effective_dark: bool,
    _bg: Hsla,
    fg: Hsla,
    accent: Hsla,
    card_bg: Hsla,
    border: Hsla,
    muted: Hsla,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let mut app_row = div().flex().gap_2();
    for (mode, label) in [
        (AppearanceMode::Auto, "Auto (macOS)"),
        (AppearanceMode::Dark, "Dark"),
        (AppearanceMode::Light, "Light"),
    ] {
        let active = cfg.window.appearance == mode;
        let val_str = match mode {
            AppearanceMode::Auto => "auto",
            AppearanceMode::Dark => "dark",
            AppearanceMode::Light => "light",
        };
        app_row = app_row.child(
            div()
                .id(gpui::SharedString::from(format!("onb-app-{val_str}")))
                .px_3()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .bg(if active { accent.opacity(0.22) } else { card_bg })
                .border_1()
                .border_color(if active { accent } else { border })
                .text_xs()
                .text_color(if active { accent } else { fg })
                .child(label)
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.update_config_setting(&["window", "appearance"], val_str.into(), cx);
                })),
        );
    }

    let config_dir = default_config_dir();
    let mut grid = div().flex().flex_wrap().gap_2();
    for &(family_name, dark_id, light_id) in THEME_FAMILIES {
        let selected = cfg.theme == dark_id;
        let preview_id = if effective_dark { dark_id } else { light_id };
        let t = load_theme(preview_id, &config_dir).unwrap_or_default();
        let sw_bg = parse_hex_color(&t.background).unwrap_or(gpui::black());
        let sw_ac = parse_hex_color(&t.ansi[4]).unwrap_or(accent);
        let sw_gr = parse_hex_color(&t.ansi[2]).unwrap_or(accent);
        let sw_yl = parse_hex_color(&t.ansi[3]).unwrap_or(accent);

        grid = grid.child(
            div()
                .id(gpui::SharedString::from(format!("onb-theme-{dark_id}")))
                .w(px(136.0))
                .p_2p5()
                .rounded_lg()
                .cursor_pointer()
                .bg(if selected { accent.opacity(0.18) } else { card_bg })
                .border_1()
                .border_color(if selected { accent } else { border })
                .hover(|s| s.bg(fg.opacity(0.09)))
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_xs().font_weight(gpui::FontWeight::SEMIBOLD).child(family_name))
                        .when(selected, |el| el.child(div().text_xs().text_color(accent).child("✓"))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(div().w(px(16.0)).h(px(12.0)).rounded_sm().bg(sw_bg).border_1().border_color(border))
                        .child(div().w(px(12.0)).h(px(12.0)).rounded_full().bg(sw_ac))
                        .child(div().w(px(12.0)).h(px(12.0)).rounded_full().bg(sw_gr))
                        .child(div().w(px(12.0)).h(px(12.0)).rounded_full().bg(sw_yl)),
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.set_theme_family(dark_id, light_id, cx);
                })),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(div().text_xs().text_color(muted).child("Appearance Mode"))
                .child(app_row),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(div().text_xs().text_color(muted).child("Color Theme (live preview)"))
                .child(grid),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_font_step(
    cfg: &Config,
    bg: Hsla,
    fg: Hsla,
    accent: Hsla,
    card_bg: Hsla,
    border: Hsla,
    muted: Hsla,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let font_size = cfg.font.size;
    let mut font_grid = div().flex().flex_wrap().gap_1p5();
    for &(label, fam) in FONT_CHOICES {
        let active = cfg.font.family.eq_ignore_ascii_case(fam);
        font_grid = font_grid.child(
            div()
                .id(gpui::SharedString::from(format!("onb-font-{fam}")))
                .px_2p5()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .bg(if active { accent.opacity(0.22) } else { card_bg })
                .border_1()
                .border_color(if active { accent } else { border })
                .hover(|s| s.bg(fg.opacity(0.09)))
                .font_family(fam)
                .text_xs()
                .text_color(if active { accent } else { fg })
                .child(label)
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.update_config_setting(&["font", "family"], fam.into(), cx);
                })),
        );
    }

    let mut cursor_row = div().flex().gap_1p5();
    for (style, label, val_str) in [
        (CursorStyle::Beam, "Beam", "beam"),
        (CursorStyle::Block, "Block", "block"),
        (CursorStyle::Underline, "Underline", "underline"),
    ] {
        let active = cfg.cursor.style == style;
        cursor_row = cursor_row.child(
            div()
                .id(gpui::SharedString::from(format!("onb-cur-{val_str}")))
                .px_2p5()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .bg(if active { accent.opacity(0.22) } else { card_bg })
                .border_1()
                .border_color(if active { accent } else { border })
                .text_xs()
                .text_color(if active { accent } else { fg })
                .child(label)
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.update_config_setting(&["cursor", "style"], val_str.into(), cx);
                })),
        );
    }

    let ligatures = cfg.font.ligatures;
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .p_3()
                .rounded_lg()
                .bg(bg)
                .border_1()
                .border_color(border)
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(format!("{} · {:.0}px", cfg.font.family, font_size)),
                )
                .child(
                    div()
                        .font_family(cfg.font.family.clone())
                        .text_size(px(font_size))
                        .child("~/proj ❯ cargo build --release => OK"),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(div().text_xs().text_color(muted).child("Monospace Font"))
                .child(font_grid),
        )
        .child(
            div()
                .flex()
                .justify_between()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(div().text_xs().text_color(muted).child("Size"))
                        .child(
                            div()
                                .id("onb-fs-dec")
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .bg(card_bg)
                                .border_1()
                                .border_color(border)
                                .text_xs()
                                .child("−")
                                .on_click(cx.listener(move |ws, _, _, cx| {
                                    let next = (font_size - 1.0).max(10.0) as i64;
                                    ws.update_config_setting(&["font", "size"], next.into(), cx);
                                })),
                        )
                        .child(div().text_xs().child(format!("{:.0}px", font_size)))
                        .child(
                            div()
                                .id("onb-fs-inc")
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .bg(card_bg)
                                .border_1()
                                .border_color(border)
                                .text_xs()
                                .child("+")
                                .on_click(cx.listener(move |ws, _, _, cx| {
                                    let next = (font_size + 1.0).min(24.0) as i64;
                                    ws.update_config_setting(&["font", "size"], next.into(), cx);
                                })),
                        ),
                )
                .child(
                    div()
                        .id("onb-ligatures")
                        .px_2p5()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(if ligatures { accent.opacity(0.2) } else { card_bg })
                        .border_1()
                        .border_color(if ligatures { accent } else { border })
                        .text_xs()
                        .text_color(if ligatures { accent } else { fg })
                        .child(if ligatures { "Ligatures: On" } else { "Ligatures: Off" })
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.update_config_setting(&["font", "ligatures"], (!ligatures).into(), cx);
                        })),
                )
                .child(cursor_row),
        )
        .into_any_element()
}

fn render_harnesses_step(
    state: &OnboardingState,
    fg: Hsla,
    accent: Hsla,
    card_bg: Hsla,
    border: Hsla,
    muted: Hsla,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
    let targets = all_known_targets(&home);
    let mut rows = div().flex().flex_col().gap_1p5();

    for t in targets {
        let kind = t.agent;
        let checked = state.selected_harnesses.contains(&kind);
        let detected = state.detected_harnesses.contains(&kind);
        let subtitle = match kind {
            AgentKind::Agy => "Hooks, live tool badges, 5h quota & session resume",
            AgentKind::Claude => "Hooks, live tool badges, transcript cost & resume",
            AgentKind::Opencode => "OpenCode v2 plugin hook, model tracking & resume",
            AgentKind::Codex => "Codex notify hook & waiting-agent notifications",
            AgentKind::Gemini => "Gemini CLI hooks & waiting-agent notifications",
        };

        rows = rows.child(
            div()
                .id(gpui::SharedString::from(format!("onb-har-{}", kind.display_name())))
                .px_3()
                .py_2()
                .rounded_lg()
                .cursor_pointer()
                .bg(if checked { accent.opacity(0.14) } else { card_bg })
                .border_1()
                .border_color(if checked { accent.opacity(0.7) } else { border })
                .hover(|s| s.bg(fg.opacity(0.08)))
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .child(
                            div()
                                .w(px(16.0))
                                .h(px(16.0))
                                .rounded_sm()
                                .border_1()
                                .border_color(if checked { accent } else { border })
                                .bg(if checked { accent } else { gpui::transparent_black() })
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .text_color(gpui::black())
                                .child(if checked { "✓" } else { "" }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .child(kind.display_name()),
                                        )
                                        .when(detected, |el| {
                                            el.child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(delphin_term::hex_alpha(0xa6e3a1, 0.2))
                                                    .text_xs()
                                                    .text_color(delphin_term::hex(0xa6e3a1))
                                                    .child("Detected"),
                                            )
                                        }),
                                )
                                .child(div().text_xs().text_color(muted).child(subtitle)),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child(
                            t.config_path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("")
                                .to_string(),
                        ),
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    if let Some(OverlayMode::Onboarding(st)) = &mut ws.overlay {
                        if let Some(pos) = st.selected_harnesses.iter().position(|&k| k == kind) {
                            st.selected_harnesses.remove(pos);
                        } else {
                            st.selected_harnesses.push(kind);
                        }
                        cx.notify();
                    }
                })),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .text_xs()
                .text_color(muted)
                .child("Select which coding agent harnesses to connect (existing configs are backed up as *.delphin-bak)."),
        )
        .child(rows)
        .into_any_element()
}
