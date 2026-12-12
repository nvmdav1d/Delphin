//! Full-window First-Launch Setup experience: macOS permissions, appearance, typography, and coding agents.

use std::path::PathBuf;
use std::time::Duration;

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
use gpui::{
    Animation, AnimationExt, AnyElement, Context, Hsla, MouseButton, div, ease_out_quint,
    prelude::*, px,
};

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
    ("Courier New", "Courier New"),
    ("Georgia (Serif)", "Georgia"),
];

pub fn build_initial_onboarding_state() -> OnboardingState {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
    let detected: Vec<AgentKind> = detect_installed_targets(&home)
        .into_iter()
        .map(|t| t.agent)
        .collect();
    let known_harnesses = all_known_targets(&home)
        .into_iter()
        .map(|t| {
            let fname = t
                .config_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            (t.agent, fname)
        })
        .collect();
    let perms = inspect_macos_permissions();
    OnboardingState {
        step: OnboardingStep::Permissions,
        selected_harnesses: detected.clone(),
        detected_harnesses: detected,
        known_harnesses,
        bundled_app: perms.bundled_app,
        fda_state: perms.full_disk_access,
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

    pub fn skip_onboarding(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let path = default_config_path();
        let _ = update_config_file(&path, &["setup_completed"], true.into());
        if self.config.agents.hooks_consent == delphin_config::HooksConsent::Ask {
            let _ = update_config_file(&path, &["agents", "hooks_consent"], "declined".into());
        }
        self.reload_config(cx);
        self.overlay = None;
        self.focus_active_pane(window, cx);
        cx.notify();
    }

    pub fn finish_onboarding(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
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
            self.focus_active_pane(window, cx);
            self.show_toast("Delphin setup complete".into(), cx);
        } else {
            match install_selected(&home, &selected) {
                Ok(paths) => {
                    let _ =
                        update_config_file(&path, &["agents", "hooks_consent"], "accepted".into());
                    self.reload_config(cx);
                    self.overlay = None;
                    self.focus_active_pane(window, cx);
                    self.show_toast(
                        format!(
                            "Setup complete · {} harness hook(s) configured",
                            paths.len()
                        ),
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

/// Full-window onboarding view shown on first start until setup is completed or skipped.
pub fn render_onboarding_screen(
    state: &OnboardingState,
    cfg: &Config,
    effective_dark: bool,
    bg: Hsla,
    fg: Hsla,
    accent: Hsla,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let border = fg.opacity(0.11);
    let muted = fg.opacity(0.60);
    let subtle = fg.opacity(0.42);
    let surface = fg.opacity(0.035);
    let rail_bg = fg.opacity(0.025);

    let (step_heading, step_desc) = match state.step {
        OnboardingStep::Permissions => (
            "Set up macOS permissions",
            "Optional system integrations for agent alerts, Finder right-click actions, and protected folders.",
        ),
        OnboardingStep::Theme => (
            "Choose your appearance",
            "Pick an appearance mode and color theme. Everything updates live — change anytime with ⌘,.",
        ),
        OnboardingStep::Font => (
            "Dial in typography & cursor",
            "Select a monospace font, comfortable reading size, and cursor style for your terminal.",
        ),
        OnboardingStep::Harnesses => (
            "Connect coding agents",
            "Install non-destructive hooks for live tool badges, Dock counts, and Jump to Waiting (⌘⇧J).",
        ),
    };

    // Left step rail
    let mut rail_steps = div().flex().flex_col().gap_1p5();
    let current_idx = state.step.index();
    for (idx, step) in OnboardingStep::ALL.iter().enumerate() {
        let active = state.step == *step;
        let completed = idx < current_idx;
        let target_step = *step;

        let badge = div()
            .w(px(22.0))
            .h(px(22.0))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .text_xs()
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .bg(if active {
                accent
            } else if completed {
                accent.opacity(0.20)
            } else {
                fg.opacity(0.08)
            })
            .text_color(if active {
                if accent.l > 0.55 {
                    gpui::black()
                } else {
                    gpui::white()
                }
            } else if completed {
                accent
            } else {
                muted
            })
            .child(if completed {
                "✓".to_string()
            } else {
                format!("{}", idx + 1)
            });

        rail_steps = rail_steps.child(
            div()
                .id(gpui::SharedString::from(format!("onb-step-{idx}")))
                .px_3()
                .py_2p5()
                .rounded_xl()
                .cursor_pointer()
                .border_1()
                .border_color(if active {
                    accent.opacity(0.32)
                } else {
                    gpui::transparent_black()
                })
                .bg(if active {
                    accent.opacity(0.12)
                } else {
                    gpui::transparent_black()
                })
                .hover(|s| {
                    s.bg(if active {
                        accent.opacity(0.16)
                    } else {
                        fg.opacity(0.05)
                    })
                })
                .flex()
                .items_center()
                .gap_3()
                .child(badge)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_0p5()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(if active {
                                    gpui::FontWeight::SEMIBOLD
                                } else {
                                    gpui::FontWeight::MEDIUM
                                })
                                .text_color(if active { fg } else { fg.opacity(0.82) })
                                .child(step.title()),
                        )
                        .child(div().text_xs().text_color(subtle).child(step.subtitle())),
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    if let Some(OverlayMode::Onboarding(st)) = &mut ws.overlay {
                        st.step = target_step;
                        cx.notify();
                    }
                })),
        );
    }

    let progress_frac = (current_idx + 1) as f32 / OnboardingStep::ALL.len() as f32;
    let left_rail = div()
        .w(px(240.0))
        .flex_shrink_0()
        .h_full()
        .bg(rail_bg)
        .border_r_1()
        .border_color(border)
        .px_4()
        .py_6()
        .flex()
        .flex_col()
        .justify_between()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_5()
                .child(
                    div()
                        .px_2()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(accent)
                                .child("DELPHIN"),
                        )
                        .child(
                            div()
                                .text_base()
                                .font_weight(gpui::FontWeight::BOLD)
                                .text_color(fg)
                                .child("Quick Setup"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(muted)
                                .child("About 30 seconds · change anytime"),
                        )
                        .child(
                            div()
                                .mt_1()
                                .w_full()
                                .h(px(4.0))
                                .rounded_full()
                                .bg(fg.opacity(0.08))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(progress_frac))
                                        .rounded_full()
                                        .bg(accent),
                                ),
                        ),
                )
                .child(rail_steps),
        )
        .child(
            div()
                .px_2()
                .pt_3()
                .border_t_1()
                .border_color(border)
                .text_xs()
                .text_color(subtle)
                .child("Re-open anytime from Settings (⌘,) or Command Palette (⌘⇧P)."),
        );

    let body = match state.step {
        OnboardingStep::Permissions => {
            render_permissions_step(state, fg, accent, surface, border, muted, cx)
        }
        OnboardingStep::Theme => {
            render_theme_step(cfg, effective_dark, fg, accent, surface, border, muted, cx)
        }
        OnboardingStep::Font => render_font_step(cfg, bg, fg, accent, surface, border, muted, cx),
        OnboardingStep::Harnesses => {
            render_harnesses_step(state, fg, accent, surface, border, muted, cx)
        }
    };

    let prev_step = state.step.prev();
    let next_step = state.step.next();
    let primary_fg = if accent.l > 0.55 {
        gpui::black()
    } else {
        gpui::white()
    };

    let right_stage = div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .flex()
        .flex_col()
        .px_8()
        .py_6()
        .gap_5()
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_lg()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(fg)
                        .child(step_heading),
                )
                .child(div().text_xs().text_color(muted).child(step_desc)),
        )
        .child(
            div()
                .id("onb-body")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .pr_1()
                .child(
                    div()
                        .id(gpui::SharedString::from(format!(
                            "onb-step-anim-{current_idx}"
                        )))
                        .child(body)
                        .with_animation(
                            gpui::SharedString::from(format!("onb-enter-{current_idx}")),
                            Animation::new(Duration::from_millis(140))
                                .with_easing(ease_out_quint()),
                            |el, delta| el.opacity(0.3 + 0.7 * delta).mt(px(6.0 * (1.0 - delta))),
                        ),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .pt_4()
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
                        .hover(|s| s.bg(surface).text_color(fg))
                        .child("Skip for now")
                        .on_click(cx.listener(|ws, _, window, cx| {
                            ws.skip_onboarding(window, cx);
                        })),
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
                                    .px_3p5()
                                    .py_1p5()
                                    .rounded_md()
                                    .cursor_pointer()
                                    .bg(surface)
                                    .border_1()
                                    .border_color(border)
                                    .hover(|s| s.bg(fg.opacity(0.09)))
                                    .text_xs()
                                    .text_color(fg)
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
                                .bg(accent)
                                .hover(|s| s.opacity(0.9))
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(primary_fg)
                                .child("Continue →")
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
                                format!("Finish & Connect ({cnt}) →")
                            } else {
                                "Finish & Launch Delphin →".to_string()
                            };
                            div()
                                .id("onb-finish")
                                .px_4()
                                .py_1p5()
                                .rounded_md()
                                .cursor_pointer()
                                .bg(accent)
                                .hover(|s| s.opacity(0.9))
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(primary_fg)
                                .child(finish_lbl)
                                .on_click(cx.listener(|ws, _, window, cx| {
                                    ws.finish_onboarding(window, cx);
                                }))
                                .into_any_element()
                        }),
                ),
        );

    // Draggable titlebar strip (leaves room for macOS traffic lights on the left)
    let titlebar = div()
        .id("onb-titlebar")
        .flex_shrink_0()
        .w_full()
        .h(px(38.0))
        .pl(px(82.0))
        .pr_5()
        .border_b_1()
        .border_color(border)
        .flex()
        .items_center()
        .justify_between()
        .on_mouse_down(MouseButton::Left, |_, window, _| {
            window.start_window_move();
        })
        .child(
            div()
                .text_xs()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(muted)
                .child("Delphin Setup"),
        )
        .child(div().text_xs().text_color(subtle).child(format!(
            "Step {} of {}",
            current_idx + 1,
            OnboardingStep::ALL.len()
        )));

    // Main centered setup container inside full-window canvas
    div()
        .size_full()
        .flex()
        .flex_col()
        .bg(bg.opacity(0.98))
        .text_color(fg)
        .child(titlebar)
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .p_6()
                .child(
                    div()
                        .w_full()
                        .max_w(px(840.0))
                        .h_full()
                        .max_h(px(560.0))
                        .rounded_xl()
                        .border_1()
                        .border_color(border)
                        .bg(bg)
                        .shadow_lg()
                        .overflow_hidden()
                        .flex()
                        .flex_row()
                        .child(left_rail)
                        .child(right_stage),
                ),
        )
        .into_any_element()
}

fn render_permissions_step(
    state: &OnboardingState,
    fg: Hsla,
    accent: Hsla,
    surface: Hsla,
    border: Hsla,
    muted: Hsla,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let is_light = fg.l < 0.5;
    let ok_color = if is_light {
        delphin_term::hex(0x40a02b)
    } else {
        delphin_term::hex(0xa6e3a1)
    };

    let (fda_label, fda_ok) = match state.fda_state {
        PermissionState::Granted => ("✓ Granted", true),
        PermissionState::NotGranted => ("Not Granted", false),
        PermissionState::Unknown => ("Optional", false),
    };

    let perm_row = |title: &'static str,
                    desc: &'static str,
                    badge: &str,
                    badge_ok: bool,
                    action: AnyElement| {
        div()
            .p_4()
            .rounded_xl()
            .bg(surface)
            .border_1()
            .border_color(if badge_ok {
                ok_color.opacity(0.32)
            } else {
                border
            })
            .flex()
            .justify_between()
            .items_center()
            .gap_4()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(if badge_ok {
                                        ok_color.opacity(0.16)
                                    } else {
                                        fg.opacity(0.08)
                                    })
                                    .text_xs()
                                    .text_color(if badge_ok { ok_color } else { muted })
                                    .child(badge.to_string()),
                            ),
                    )
                    .child(div().text_xs().text_color(muted).child(desc)),
            )
            .child(action)
    };

    let notif_action = if state.bundled_app {
        div()
            .id("perm-notif-req")
            .px_3()
            .py_1p5()
            .rounded_md()
            .cursor_pointer()
            .bg(accent.opacity(0.18))
            .border_1()
            .border_color(accent.opacity(0.45))
            .hover(|s| s.bg(accent.opacity(0.28)))
            .text_xs()
            .text_color(accent)
            .child(if state.notifications_prompted {
                "Open Settings"
            } else {
                "Allow Alerts"
            })
            .on_click(cx.listener(|ws, _, _, cx| {
                let prompted = matches!(
                    &ws.overlay,
                    Some(OverlayMode::Onboarding(st)) if st.notifications_prompted
                );
                if prompted {
                    open_macos_privacy_pane(MacPrivacyPane::Notifications);
                } else {
                    request_notification_permission();
                    if let Some(OverlayMode::Onboarding(st)) = &mut ws.overlay {
                        st.notifications_prompted = true;
                    }
                    cx.notify();
                }
            }))
            .into_any_element()
    } else {
        div()
            .id("perm-notif-sys")
            .px_3()
            .py_1p5()
            .rounded_md()
            .cursor_pointer()
            .bg(fg.opacity(0.07))
            .border_1()
            .border_color(border)
            .hover(|s| s.bg(fg.opacity(0.13)))
            .text_xs()
            .child("Open Settings")
            .on_click(cx.listener(|_, _, _, _| {
                open_macos_privacy_pane(MacPrivacyPane::Notifications);
            }))
            .into_any_element()
    };

    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(perm_row(
            "Agent Notifications",
            if state.bundled_app {
                "Get native macOS alerts when coding agents need approval or finish a task."
            } else {
                "Alerts when coding agents need approval or finish (prompts require Delphin.app bundle)."
            },
            if state.notifications_prompted {
                "✓ Requested"
            } else if state.bundled_app {
                "Recommended"
            } else {
                "Dev build"
            },
            state.notifications_prompted,
            notif_action,
        ))
        .child(perm_row(
            "Finder Right-Click Services",
            "Adds \"Open in Delphin\" and \"New Delphin Window Here\" to Finder context menus.",
            if state.finder_registered {
                "✓ Registered"
            } else {
                "Recommended"
            },
            state.finder_registered,
            div()
                .id("perm-finder-reg")
                .px_3()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .bg(accent.opacity(0.18))
                .border_1()
                .border_color(accent.opacity(0.45))
                .hover(|s| s.bg(accent.opacity(0.28)))
                .text_xs()
                .text_color(accent)
                .child(if state.finder_registered {
                    "Re-register"
                } else {
                    "Register Now"
                })
                .on_click(cx.listener(|ws, _, _, cx| {
                    let ok = register_finder_services_now();
                    if let Some(OverlayMode::Onboarding(st)) = &mut ws.overlay {
                        st.finder_registered = ok;
                    }
                    cx.notify();
                }))
                .into_any_element(),
        ))
        .child(perm_row(
            "Full Disk Access",
            "Optional: lets terminal shells read Desktop, Documents, and protected folders without extra prompts.",
            fda_label,
            fda_ok,
            div()
                .id("perm-fda-open")
                .px_3()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .bg(fg.opacity(0.07))
                .border_1()
                .border_color(border)
                .hover(|s| s.bg(fg.opacity(0.13)))
                .text_xs()
                .child("Open Privacy Settings")
                .on_click(cx.listener(|_, _, _, _| {
                    open_macos_privacy_pane(MacPrivacyPane::FullDiskAccess);
                }))
                .into_any_element(),
        ))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .pt_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("You can grant or change any of these later in System Settings."),
                )
                .child(
                    div()
                        .id("perm-refresh")
                        .px_2p5()
                        .py_1()
                        .rounded_md()
                        .cursor_pointer()
                        .bg(surface)
                        .border_1()
                        .border_color(border)
                        .hover(|s| s.bg(fg.opacity(0.08)))
                        .text_xs()
                        .text_color(muted)
                        .child("Refresh Status")
                        .on_click(cx.listener(|ws, _, _, cx| {
                            let perms = inspect_macos_permissions();
                            if let Some(OverlayMode::Onboarding(st)) = &mut ws.overlay {
                                st.bundled_app = perms.bundled_app;
                                st.fda_state = perms.full_disk_access;
                            }
                            cx.notify();
                        })),
                ),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_theme_step(
    cfg: &Config,
    effective_dark: bool,
    fg: Hsla,
    accent: Hsla,
    surface: Hsla,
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
                .bg(if active {
                    accent.opacity(0.20)
                } else {
                    surface
                })
                .border_1()
                .border_color(if active { accent } else { border })
                .hover(|s| s.bg(fg.opacity(0.08)))
                .text_xs()
                .font_weight(if active {
                    gpui::FontWeight::SEMIBOLD
                } else {
                    gpui::FontWeight::NORMAL
                })
                .text_color(if active { accent } else { fg })
                .child(label)
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.update_config_setting(&["window", "appearance"], val_str.into(), cx);
                })),
        );
    }

    let config_dir = default_config_dir();
    let active_theme_id = if effective_dark {
        &cfg.theme
    } else {
        &cfg.theme_light
    };
    let preview_theme = load_theme(active_theme_id, &config_dir).unwrap_or_default();
    let pv_bg = parse_hex_color(&preview_theme.background).unwrap_or(gpui::black());
    let pv_fg = parse_hex_color(&preview_theme.foreground).unwrap_or(gpui::white());
    let pv_green = parse_hex_color(&preview_theme.ansi[2]).unwrap_or(accent);
    let pv_yellow = parse_hex_color(&preview_theme.ansi[3]).unwrap_or(accent);
    let pv_blue = parse_hex_color(&preview_theme.ansi[4]).unwrap_or(accent);
    let pv_cyan = parse_hex_color(&preview_theme.ansi[6]).unwrap_or(accent);

    let live_preview = div()
        .p_3()
        .rounded_lg()
        .bg(pv_bg)
        .border_1()
        .border_color(border)
        .font_family(cfg.font.family.clone())
        .text_xs()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_1p5()
                .child(div().text_color(pv_cyan).child("~/dev/delphin"))
                .child(div().text_color(pv_yellow).child("main"))
                .child(div().text_color(pv_blue).child("❯"))
                .child(div().text_color(pv_fg).child("cargo test --workspace")),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().text_color(pv_green).child("✓"))
                .child(
                    div()
                        .text_color(pv_fg.opacity(0.85))
                        .child("12 passed · 0 failed"),
                )
                .child(
                    div()
                        .px_1p5()
                        .py_0p5()
                        .rounded_sm()
                        .bg(pv_blue.opacity(0.18))
                        .text_color(pv_blue)
                        .child("Claude · idle"),
                ),
        );

    let mut grid = div().flex().flex_wrap().gap_2();
    for &(family_name, dark_id, light_id) in THEME_FAMILIES {
        let selected = if effective_dark {
            cfg.theme == dark_id
        } else {
            cfg.theme_light == light_id
        };
        let preview_id = if effective_dark { dark_id } else { light_id };
        let t = load_theme(preview_id, &config_dir).unwrap_or_default();
        let sw_bg = parse_hex_color(&t.background).unwrap_or(gpui::black());
        let sw_fg = parse_hex_color(&t.foreground).unwrap_or(gpui::white());
        let sw_ac = parse_hex_color(&t.ansi[4]).unwrap_or(accent);
        let sw_gr = parse_hex_color(&t.ansi[2]).unwrap_or(accent);
        let sw_yl = parse_hex_color(&t.ansi[3]).unwrap_or(accent);
        let sw_mg = parse_hex_color(&t.ansi[5]).unwrap_or(accent);

        grid = grid.child(
            div()
                .id(gpui::SharedString::from(format!("onb-theme-{dark_id}")))
                .w(px(124.0))
                .p_2p5()
                .rounded_lg()
                .cursor_pointer()
                .bg(sw_bg)
                .border_1()
                .border_color(if selected { accent } else { border })
                .hover(|s| s.border_color(accent.opacity(0.75)))
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(sw_fg)
                                .child(family_name),
                        )
                        .when(selected, |el| {
                            el.child(div().text_xs().text_color(accent).child("✓"))
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(div().w(px(10.0)).h(px(10.0)).rounded_full().bg(sw_ac))
                        .child(div().w(px(10.0)).h(px(10.0)).rounded_full().bg(sw_gr))
                        .child(div().w(px(10.0)).h(px(10.0)).rounded_full().bg(sw_yl))
                        .child(div().w(px(10.0)).h(px(10.0)).rounded_full().bg(sw_mg)),
                )
                .on_click(cx.listener(move |ws, _, _, cx| {
                    ws.set_theme_family(dark_id, light_id, cx);
                })),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(div().text_xs().text_color(muted).child("Appearance Mode"))
                .child(app_row),
        )
        .child(live_preview)
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(div().text_xs().text_color(muted).child("Theme Family"))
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
    surface: Hsla,
    border: Hsla,
    muted: Hsla,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let installed = crate::settings_ui::cached_installed_fonts(cx);

    let font_size = cfg.font.size;
    let mut font_grid = div().flex().flex_wrap().gap_2();
    for &(label, fam) in FONT_CHOICES {
        let active = cfg.font.family.eq_ignore_ascii_case(fam);
        let is_installed = installed.contains(&fam.to_ascii_lowercase());
        font_grid = font_grid.child(
            div()
                .id(gpui::SharedString::from(format!("onb-font-{fam}")))
                .px_3()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .bg(if active {
                    accent.opacity(0.20)
                } else {
                    surface
                })
                .border_1()
                .border_color(if active { accent } else { border })
                .hover(|s| s.bg(fg.opacity(0.08)))
                .when(is_installed, |el| el.font_family(fam))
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
        (CursorStyle::Beam, "Beam ▏", "beam"),
        (CursorStyle::Block, "Block █", "block"),
        (CursorStyle::Underline, "Underline _", "underline"),
    ] {
        let active = cfg.cursor.style == style;
        cursor_row = cursor_row.child(
            div()
                .id(gpui::SharedString::from(format!("onb-cur-{val_str}")))
                .px_2p5()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .bg(if active {
                    accent.opacity(0.20)
                } else {
                    surface
                })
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
    let cursor_glyph = match cfg.cursor.style {
        CursorStyle::Beam => "▏",
        CursorStyle::Block => "█",
        CursorStyle::Underline => "_",
    };
    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            div()
                .p_3p5()
                .rounded_lg()
                .bg(bg.opacity(0.75))
                .border_1()
                .border_color(border)
                .flex()
                .flex_col()
                .gap_1p5()
                .child(div().text_xs().text_color(muted).child(format!(
                    "{} · {:.0}px · ligatures {}",
                    cfg.font.family,
                    font_size,
                    if ligatures { "on" } else { "off" }
                )))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .font_family(cfg.font.family.clone())
                        .text_size(px(font_size))
                        .child("~/proj ❯ fn main() -> Result<()> !== () ")
                        .child(div().text_color(accent).child(cursor_glyph)),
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
                .flex_wrap()
                .justify_between()
                .items_center()
                .gap_3()
                .pt_1()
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
                                .bg(surface)
                                .border_1()
                                .border_color(border)
                                .hover(|s| s.bg(fg.opacity(0.08)))
                                .text_xs()
                                .child("−")
                                .on_click(cx.listener(move |ws, _, _, cx| {
                                    let next = (font_size - 1.0).max(10.0) as i64;
                                    ws.update_config_setting(&["font", "size"], next.into(), cx);
                                })),
                        )
                        .child(
                            div()
                                .text_xs()
                                .w(px(34.0))
                                .text_center()
                                .child(format!("{:.0}px", font_size)),
                        )
                        .child(
                            div()
                                .id("onb-fs-inc")
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .bg(surface)
                                .border_1()
                                .border_color(border)
                                .hover(|s| s.bg(fg.opacity(0.08)))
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
                        .bg(if ligatures {
                            accent.opacity(0.20)
                        } else {
                            surface
                        })
                        .border_1()
                        .border_color(if ligatures { accent } else { border })
                        .text_xs()
                        .text_color(if ligatures { accent } else { fg })
                        .child(if ligatures {
                            "Ligatures: On"
                        } else {
                            "Ligatures: Off"
                        })
                        .on_click(cx.listener(move |ws, _, _, cx| {
                            ws.update_config_setting(
                                &["font", "ligatures"],
                                (!ligatures).into(),
                                cx,
                            );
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
    surface: Hsla,
    border: Hsla,
    muted: Hsla,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let is_light = fg.l < 0.5;
    let check_fg = if accent.l > 0.55 {
        gpui::black()
    } else {
        gpui::white()
    };
    let ok_color = if is_light {
        delphin_term::hex(0x40a02b)
    } else {
        delphin_term::hex(0xa6e3a1)
    };
    let mut rows = div().flex().flex_col().gap_2();

    for &(kind, ref fname) in &state.known_harnesses {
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
                .id(gpui::SharedString::from(format!(
                    "onb-har-{}",
                    kind.display_name()
                )))
                .px_3p5()
                .py_2p5()
                .rounded_lg()
                .cursor_pointer()
                .bg(if checked {
                    accent.opacity(0.12)
                } else {
                    surface
                })
                .border_1()
                .border_color(if checked {
                    accent.opacity(0.65)
                } else {
                    border
                })
                .hover(|s| s.bg(fg.opacity(0.07)))
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .w(px(16.0))
                                .h(px(16.0))
                                .rounded_sm()
                                .border_1()
                                .border_color(if checked { accent } else { border })
                                .bg(if checked {
                                    accent
                                } else {
                                    gpui::transparent_black()
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .text_color(check_fg)
                                .child(if checked { "✓" } else { "" }),
                        )
                        .child(
                            div()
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
                                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                                .child(kind.display_name()),
                                        )
                                        .when(detected, |el| {
                                            el.child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded_sm()
                                                    .bg(ok_color.opacity(0.16))
                                                    .text_xs()
                                                    .text_color(ok_color)
                                                    .child("Detected on Mac"),
                                            )
                                        }),
                                )
                                .child(div().text_xs().text_color(muted).child(subtitle)),
                        ),
                )
                .child(div().text_xs().text_color(muted).child(fname.clone()))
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

    let shortcut_chip = |keys: &'static str, label: &'static str| {
        div()
            .flex()
            .items_center()
            .gap_1p5()
            .child(
                div()
                    .px_1p5()
                    .py_0p5()
                    .rounded_sm()
                    .bg(fg.opacity(0.08))
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(keys),
            )
            .child(div().text_xs().text_color(muted).child(label))
    };

    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div().text_xs().text_color(muted).child(
                        "Existing agent configs are backed up as *.delphin-bak before editing.",
                    ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id("onb-har-all")
                                .cursor_pointer()
                                .text_xs()
                                .text_color(accent)
                                .hover(|s| s.underline())
                                .child("Select All")
                                .on_click(cx.listener(|ws, _, _, cx| {
                                    if let Some(OverlayMode::Onboarding(st)) = &mut ws.overlay {
                                        st.selected_harnesses =
                                            st.known_harnesses.iter().map(|(k, _)| *k).collect();
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(div().text_xs().text_color(muted).child("·"))
                        .child(
                            div()
                                .id("onb-har-none")
                                .cursor_pointer()
                                .text_xs()
                                .text_color(muted)
                                .hover(|s| s.text_color(fg).underline())
                                .child("Clear")
                                .on_click(cx.listener(|ws, _, _, cx| {
                                    if let Some(OverlayMode::Onboarding(st)) = &mut ws.overlay {
                                        st.selected_harnesses.clear();
                                        cx.notify();
                                    }
                                })),
                        ),
                ),
        )
        .child(rows)
        .child(
            div()
                .mt_1()
                .px_3()
                .py_2()
                .rounded_lg()
                .bg(surface)
                .border_1()
                .border_color(border)
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap_3()
                .child(shortcut_chip("⌘⇧P", "Command Palette"))
                .child(shortcut_chip("⌥D", "Quick Terminal"))
                .child(shortcut_chip("⌘⇧J", "Jump to Agent"))
                .child(shortcut_chip("⌘,", "Settings")),
        )
        .into_any_element()
}
