//! GPUI actions, default + custom `[[keybind]]` bindings, and native macOS menu bar.

use delphin_config::KeybindConfig;
use gpui::{App, KeyBinding, Keystroke, Menu, MenuItem, OperatingSystem, actions};

actions!(
    delphin,
    [
        NewTab,
        NewWindow,
        ClosePane,
        CloseWindow,
        DetachTabToNewWindow,
        MergeAllWindows,
        MinimizeWindow,
        ToggleFullscreen,
        NextTab,
        PrevTab,
        Tab1,
        Tab2,
        Tab3,
        Tab4,
        Tab5,
        Tab6,
        Tab7,
        Tab8,
        Tab9,
        SplitVertical,
        SplitHorizontal,
        FocusLeft,
        FocusRight,
        FocusUp,
        FocusDown,
        ResizePaneLeft,
        ResizePaneRight,
        ResizePaneUp,
        ResizePaneDown,
        EqualizeSplits,
        Copy,
        Paste,
        SelectAll,
        ToggleSidebar,
        TogglePalette,
        ToggleAgentLauncher,
        ResumeAgySession,
        JumpNextWaitingAgent,
        OpenSettings,
        InstallHooks,
        RemoveHooks,
        ToggleQuickTerminal,
        Find,
        ClearScrollback,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        ToggleBroadcast,
        ToggleZoomPane,
        CopyLastOutput,
        SendOutputToAgy,
        OpenSnippets,
        SaveSession,
        RestoreSession,
        ToggleReplay,
        RenameTab,
        SetMark,
        PrevMark,
        NextMark,
        PasteHistory,
        ReopenClosedTab,
        EmbedImage,
        OpenProjectSwitcher,
        OpenShellHistory,
        OpenLayouts,
        ToggleZenMode,
        Quit,
    ]
);

pub struct ActionSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub default_keys: &'static str,
}

pub const ACTION_SPECS: &[ActionSpec] = &[
    ActionSpec {
        id: "new_tab",
        label: "New Tab",
        default_keys: "cmd-t",
    },
    ActionSpec {
        id: "new_window",
        label: "New Window",
        default_keys: "cmd-n",
    },
    ActionSpec {
        id: "detach_tab",
        label: "Move Tab to New Window",
        default_keys: "cmd-shift-n",
    },
    ActionSpec {
        id: "merge_all_windows",
        label: "Merge All Windows",
        default_keys: "",
    },
    ActionSpec {
        id: "reopen_tab",
        label: "Reopen Closed Tab",
        default_keys: "cmd-shift-t",
    },
    ActionSpec {
        id: "close_pane",
        label: "Close Pane / Tab",
        default_keys: "cmd-w",
    },
    ActionSpec {
        id: "close_window",
        label: "Close Window",
        default_keys: "cmd-shift-w",
    },
    ActionSpec {
        id: "rename_tab",
        label: "Rename Tab",
        default_keys: "cmd-shift-r",
    },
    ActionSpec {
        id: "split_vertical",
        label: "Split Vertically (Right)",
        default_keys: "cmd-d",
    },
    ActionSpec {
        id: "split_horizontal",
        label: "Split Horizontally (Down)",
        default_keys: "cmd-shift-d",
    },
    ActionSpec {
        id: "toggle_zoom_pane",
        label: "Maximize / Restore Pane",
        default_keys: "cmd-shift-enter",
    },
    ActionSpec {
        id: "equalize_splits",
        label: "Equalize Split Sizes",
        default_keys: "cmd-shift-e",
    },
    ActionSpec {
        id: "focus_left",
        label: "Focus Pane Left",
        default_keys: "cmd-left",
    },
    ActionSpec {
        id: "focus_right",
        label: "Focus Pane Right",
        default_keys: "cmd-right",
    },
    ActionSpec {
        id: "focus_up",
        label: "Focus Pane Up",
        default_keys: "cmd-up",
    },
    ActionSpec {
        id: "focus_down",
        label: "Focus Pane Down",
        default_keys: "cmd-down",
    },
    ActionSpec {
        id: "resize_pane_left",
        label: "Resize Pane Left",
        default_keys: "ctrl-cmd-left",
    },
    ActionSpec {
        id: "resize_pane_right",
        label: "Resize Pane Right",
        default_keys: "ctrl-cmd-right",
    },
    ActionSpec {
        id: "resize_pane_up",
        label: "Resize Pane Up",
        default_keys: "ctrl-cmd-up",
    },
    ActionSpec {
        id: "resize_pane_down",
        label: "Resize Pane Down",
        default_keys: "ctrl-cmd-down",
    },
    ActionSpec {
        id: "next_tab",
        label: "Next Tab",
        default_keys: "cmd-}",
    },
    ActionSpec {
        id: "prev_tab",
        label: "Previous Tab",
        default_keys: "cmd-{",
    },
    ActionSpec {
        id: "copy",
        label: "Copy Selection",
        default_keys: "cmd-c",
    },
    ActionSpec {
        id: "paste",
        label: "Paste",
        default_keys: "cmd-v",
    },
    ActionSpec {
        id: "select_all",
        label: "Select All",
        default_keys: "cmd-a",
    },
    ActionSpec {
        id: "toggle_broadcast",
        label: "Broadcast Input to All Panes",
        default_keys: "cmd-alt-i",
    },
    ActionSpec {
        id: "find",
        label: "Find in Terminal",
        default_keys: "cmd-f",
    },
    ActionSpec {
        id: "copy_last_output",
        label: "Copy Last Command Output",
        default_keys: "cmd-alt-c",
    },
    ActionSpec {
        id: "send_output_to_agy",
        label: "Send Last Output to agy",
        default_keys: "cmd-alt-a",
    },
    ActionSpec {
        id: "open_snippets",
        label: "Command Snippets",
        default_keys: "cmd-shift-k",
    },
    ActionSpec {
        id: "open_project_switcher",
        label: "Project / Repo Switcher",
        default_keys: "cmd-shift-o",
    },
    ActionSpec {
        id: "open_shell_history",
        label: "Shell History Palette",
        default_keys: "ctrl-cmd-r",
    },
    ActionSpec {
        id: "open_layouts",
        label: "Workspace Layouts & Profiles",
        default_keys: "cmd-shift-l",
    },
    ActionSpec {
        id: "toggle_zen_mode",
        label: "Toggle Zen Focus Mode",
        default_keys: "cmd-shift-z",
    },
    ActionSpec {
        id: "toggle_replay",
        label: "Instant Replay",
        default_keys: "cmd-alt-r",
    },
    ActionSpec {
        id: "paste_history",
        label: "Paste History",
        default_keys: "cmd-shift-h",
    },
    ActionSpec {
        id: "set_mark",
        label: "Drop Mark",
        default_keys: "cmd-shift-m",
    },
    ActionSpec {
        id: "prev_mark",
        label: "Jump to Previous Prompt / Mark",
        default_keys: "cmd-shift-up",
    },
    ActionSpec {
        id: "next_mark",
        label: "Jump to Next Prompt / Mark",
        default_keys: "cmd-shift-down",
    },
    ActionSpec {
        id: "clear_scrollback",
        label: "Clear Scrollback",
        default_keys: "cmd-k",
    },
    ActionSpec {
        id: "zoom_in",
        label: "Zoom In",
        default_keys: "cmd-=",
    },
    ActionSpec {
        id: "zoom_out",
        label: "Zoom Out",
        default_keys: "cmd--",
    },
    ActionSpec {
        id: "zoom_reset",
        label: "Reset Font Zoom",
        default_keys: "cmd-0",
    },
    ActionSpec {
        id: "command_palette",
        label: "Command Palette",
        default_keys: "cmd-shift-p",
    },
    ActionSpec {
        id: "agent_launcher",
        label: "Agent Launcher",
        default_keys: "cmd-shift-a",
    },
    ActionSpec {
        id: "resume_agy",
        label: "Resume agy Session",
        default_keys: "cmd-shift-g",
    },
    ActionSpec {
        id: "jump_waiting_agent",
        label: "Jump to Next Waiting Agent",
        default_keys: "cmd-shift-j",
    },
    ActionSpec {
        id: "toggle_sidebar",
        label: "Toggle Agent & Widget Sidebar",
        default_keys: "cmd-shift-s",
    },
    ActionSpec {
        id: "toggle_quick_terminal",
        label: "Toggle Quick Terminal",
        default_keys: "",
    },
    ActionSpec {
        id: "embed_image",
        label: "Embed GIF / Image Inline",
        default_keys: "",
    },
    ActionSpec {
        id: "save_session",
        label: "Save Workspace Session",
        default_keys: "",
    },
    ActionSpec {
        id: "restore_session",
        label: "Restore Last Workspace Session",
        default_keys: "",
    },
    ActionSpec {
        id: "install_hooks",
        label: "Install Agent Hooks",
        default_keys: "",
    },
    ActionSpec {
        id: "remove_hooks",
        label: "Remove Agent Hooks",
        default_keys: "",
    },
    ActionSpec {
        id: "minimize_window",
        label: "Minimize Window",
        default_keys: "cmd-m",
    },
    ActionSpec {
        id: "toggle_fullscreen",
        label: "Toggle Fullscreen",
        default_keys: "ctrl-cmd-f",
    },
    ActionSpec {
        id: "open_settings",
        label: "Settings",
        default_keys: "cmd-,",
    },
    ActionSpec {
        id: "quit",
        label: "Quit Delphin",
        default_keys: "cmd-q",
    },
];

pub fn canonical_action_id(raw: &str) -> &str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "toggle_palette" => "command_palette",
        "toggle_agent_launcher" => "agent_launcher",
        "resume_agy_session" => "resume_agy",
        "detach_tab_to_new_window" => "detach_tab",
        "jump_next_waiting_agent" => "jump_waiting_agent",
        "settings" => "open_settings",
        "quick_terminal" => "toggle_quick_terminal",
        "search" => "find",
        "clear" => "clear_scrollback",
        "broadcast" => "toggle_broadcast",
        other => {
            for spec in ACTION_SPECS {
                if spec.id == other {
                    return spec.id;
                }
            }
            ""
        }
    }
}

pub fn active_keys_for(action_id: &str, custom: &[KeybindConfig]) -> (String, bool) {
    if let Some(kb) = custom
        .iter()
        .rev()
        .find(|k| canonical_action_id(&k.action) == action_id)
    {
        return (normalize_keybind_spec(&kb.keys), true);
    }
    let def = ACTION_SPECS
        .iter()
        .find(|s| s.id == action_id)
        .map(|s| s.default_keys)
        .unwrap_or("");
    (def.to_string(), false)
}

/// Normalize a keybind spec for macOS GPUI matching (e.g. `cmd-shift-]` -> `cmd-}`).
pub fn normalize_keybind_spec(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed == "-" {
        return "-".to_string();
    }

    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut cmd = false;
    let mut func = false;
    let mut key: Option<String> = None;

    let (mod_str, parts_vec): (&str, Vec<&str>) = if let Some(prefix) = trimmed.strip_suffix("--") {
        key = Some("-".to_string());
        (
            prefix,
            prefix.split('-').filter(|p| !p.is_empty()).collect(),
        )
    } else {
        (trimmed, trimmed.split('-').collect())
    };
    let _ = mod_str;

    for (idx, part) in parts_vec.iter().enumerate() {
        let is_last = key.is_none() && idx + 1 == parts_vec.len();
        let lower = part.trim().to_ascii_lowercase();
        if lower.is_empty() {
            continue;
        }
        if !is_last {
            match lower.as_str() {
                "ctrl" | "control" => {
                    ctrl = true;
                    continue;
                }
                "alt" | "opt" | "option" => {
                    alt = true;
                    continue;
                }
                "shift" => {
                    shift = true;
                    continue;
                }
                "cmd" | "command" | "super" | "win" | "platform" | "secondary" => {
                    cmd = true;
                    continue;
                }
                "fn" => {
                    func = true;
                    continue;
                }
                _ => {}
            }
        }
        key = Some(
            if part.len() == 1 && part.as_bytes()[0].is_ascii_uppercase() {
                shift = true;
                part.to_ascii_lowercase()
            } else {
                lower
            },
        );
    }

    let Some(mut k) = key else {
        return String::new();
    };

    // macOS GPUI collapses `shift` + punctuation into the shifted glyph.
    if shift {
        let shifted = match k.as_str() {
            "[" => Some("{"),
            "]" => Some("}"),
            "=" => Some("+"),
            "-" => Some("_"),
            ";" => Some(":"),
            "'" => Some("\""),
            "," => Some("<"),
            "." => Some(">"),
            "/" => Some("?"),
            "`" => Some("~"),
            "\\" => Some("|"),
            _ => None,
        };
        if let Some(s) = shifted {
            shift = false;
            k = s.to_string();
        }
    }

    let mut out = Vec::new();
    if ctrl {
        out.push("ctrl".to_string());
    }
    if alt {
        out.push("alt".to_string());
    }
    if shift {
        out.push("shift".to_string());
    }
    if cmd {
        out.push("cmd".to_string());
    }
    if func {
        out.push("fn".to_string());
    }
    out.push(k);
    out.join("-")
}

/// Format a normalized keybind spec with macOS glyphs for UI display (e.g. `"cmd-}"` -> `"⌘⇧]"`).
pub fn format_display_shortcut(spec: &str) -> String {
    let norm = normalize_keybind_spec(spec);
    if norm.is_empty() {
        return String::new();
    }
    let trailing_dash = norm.ends_with('-');
    let mut parts: Vec<&str> = norm.split('-').collect();
    if trailing_dash && parts.last().is_some_and(|p| p.is_empty()) {
        parts.pop();
    }
    let key = if trailing_dash {
        "-"
    } else {
        parts.pop().unwrap_or("")
    };

    let mut out = String::new();
    for m in parts {
        match m {
            "ctrl" => out.push('⌃'),
            "alt" => out.push('⌥'),
            "shift" => out.push('⇧'),
            "cmd" => out.push('⌘'),
            _ => {}
        }
    }
    match key {
        "{" => out.push_str("⇧["),
        "}" => out.push_str("⇧]"),
        "_" => out.push_str("⇧-"),
        "grave" => out.push('`'),
        "plus" => out.push('+'),
        "enter" => out.push('↩'),
        "tab" => out.push('⇥'),
        "escape" => out.push('⎋'),
        "backspace" => out.push('⌫'),
        "left" => out.push('←'),
        "right" => out.push('→'),
        "up" => out.push('↑'),
        "down" => out.push('↓'),
        "space" => out.push_str("Space"),
        other if other.len() == 1 => out.push_str(&other.to_ascii_uppercase()),
        other => out.push_str(other),
    }
    out
}

/// Format a GPUI `Keystroke` into a config keybind string like `"cmd-shift-t"`.
/// Returns `None` if the keystroke is just a bare modifier key.
pub fn format_keystroke_spec(ks: &Keystroke) -> Option<String> {
    let k = ks.key.to_ascii_lowercase();
    if matches!(
        k.as_str(),
        "shift" | "control" | "ctrl" | "alt" | "option" | "platform" | "cmd" | "super" | "capslock"
    ) {
        return None;
    }
    let mut parts = Vec::new();
    if ks.modifiers.control {
        parts.push("ctrl".to_string());
    }
    if ks.modifiers.alt {
        parts.push("alt".to_string());
    }
    if ks.modifiers.shift {
        parts.push("shift".to_string());
    }
    if ks.modifiers.platform {
        parts.push("cmd".to_string());
    }
    parts.push(k);
    Some(normalize_keybind_spec(&parts.join("-")))
}

const KEY_CTX: Option<&str> = Some("!RecordingKeybind");

pub fn register_keybindings(custom: &[KeybindConfig], cx: &mut App) {
    cx.clear_key_bindings();

    let mut bindings = vec![
        KeyBinding::new("cmd-1", Tab1, KEY_CTX),
        KeyBinding::new("cmd-2", Tab2, KEY_CTX),
        KeyBinding::new("cmd-3", Tab3, KEY_CTX),
        KeyBinding::new("cmd-4", Tab4, KEY_CTX),
        KeyBinding::new("cmd-5", Tab5, KEY_CTX),
        KeyBinding::new("cmd-6", Tab6, KEY_CTX),
        KeyBinding::new("cmd-7", Tab7, KEY_CTX),
        KeyBinding::new("cmd-8", Tab8, KEY_CTX),
        KeyBinding::new("cmd-9", Tab9, KEY_CTX),
        KeyBinding::new("cmd-+", ZoomIn, KEY_CTX),
        KeyBinding::new("ctrl-tab", NextTab, KEY_CTX),
        KeyBinding::new("ctrl-shift-tab", PrevTab, KEY_CTX),
    ];

    for spec in ACTION_SPECS {
        let (keys, _) = active_keys_for(spec.id, custom);
        if !keys.is_empty()
            && let Some(binding) = build_binding(&keys, spec.id)
        {
            bindings.push(binding);
        }
    }

    for kb in custom {
        let canon = canonical_action_id(&kb.action);
        if canon.is_empty()
            && let Some(binding) = build_binding(&kb.keys, &kb.action)
        {
            bindings.push(binding);
        }
    }

    cx.bind_keys(bindings);
}

fn intern_keybind(s: String) -> &'static str {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};

    static CACHE: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let set = CACHE.get_or_init(|| Mutex::new(HashSet::new()));
    if let Ok(mut guard) = set.lock() {
        if let Some(&existing) = guard.get(s.as_str()) {
            return existing;
        }
        let leaked: &'static str = Box::leak(s.into_boxed_str());
        guard.insert(leaked);
        return leaked;
    }
    Box::leak(s.into_boxed_str())
}

fn build_binding(keys: &str, action: &str) -> Option<KeyBinding> {
    let norm = normalize_keybind_spec(keys);
    if norm.is_empty() || Keystroke::parse_with_os(&norm, OperatingSystem::Mac).is_err() {
        return None;
    }
    let leaked: &'static str = intern_keybind(norm);
    Some(match action.trim().to_ascii_lowercase().as_str() {
        "new_tab" => KeyBinding::new(leaked, NewTab, KEY_CTX),
        "new_window" => KeyBinding::new(leaked, NewWindow, KEY_CTX),
        "detach_tab" | "detach_tab_to_new_window" => {
            KeyBinding::new(leaked, DetachTabToNewWindow, KEY_CTX)
        }
        "merge_all_windows" => KeyBinding::new(leaked, MergeAllWindows, KEY_CTX),
        "minimize_window" => KeyBinding::new(leaked, MinimizeWindow, KEY_CTX),
        "toggle_fullscreen" => KeyBinding::new(leaked, ToggleFullscreen, KEY_CTX),
        "reopen_tab" => KeyBinding::new(leaked, ReopenClosedTab, KEY_CTX),
        "close_pane" => KeyBinding::new(leaked, ClosePane, KEY_CTX),
        "close_window" => KeyBinding::new(leaked, CloseWindow, KEY_CTX),
        "next_tab" => KeyBinding::new(leaked, NextTab, KEY_CTX),
        "prev_tab" => KeyBinding::new(leaked, PrevTab, KEY_CTX),
        "split_vertical" => KeyBinding::new(leaked, SplitVertical, KEY_CTX),
        "split_horizontal" => KeyBinding::new(leaked, SplitHorizontal, KEY_CTX),
        "toggle_zoom_pane" => KeyBinding::new(leaked, ToggleZoomPane, KEY_CTX),
        "equalize_splits" => KeyBinding::new(leaked, EqualizeSplits, KEY_CTX),
        "focus_left" => KeyBinding::new(leaked, FocusLeft, KEY_CTX),
        "focus_right" => KeyBinding::new(leaked, FocusRight, KEY_CTX),
        "focus_up" => KeyBinding::new(leaked, FocusUp, KEY_CTX),
        "focus_down" => KeyBinding::new(leaked, FocusDown, KEY_CTX),
        "resize_pane_left" => KeyBinding::new(leaked, ResizePaneLeft, KEY_CTX),
        "resize_pane_right" => KeyBinding::new(leaked, ResizePaneRight, KEY_CTX),
        "resize_pane_up" => KeyBinding::new(leaked, ResizePaneUp, KEY_CTX),
        "resize_pane_down" => KeyBinding::new(leaked, ResizePaneDown, KEY_CTX),
        "copy" => KeyBinding::new(leaked, Copy, KEY_CTX),
        "paste" => KeyBinding::new(leaked, Paste, KEY_CTX),
        "select_all" => KeyBinding::new(leaked, SelectAll, KEY_CTX),
        "toggle_sidebar" => KeyBinding::new(leaked, ToggleSidebar, KEY_CTX),
        "command_palette" | "toggle_palette" => KeyBinding::new(leaked, TogglePalette, KEY_CTX),
        "agent_launcher" | "toggle_agent_launcher" => {
            KeyBinding::new(leaked, ToggleAgentLauncher, KEY_CTX)
        }
        "resume_agy" | "resume_agy_session" => KeyBinding::new(leaked, ResumeAgySession, KEY_CTX),
        "jump_waiting_agent" | "jump_next_waiting_agent" => {
            KeyBinding::new(leaked, JumpNextWaitingAgent, KEY_CTX)
        }
        "open_settings" | "settings" => KeyBinding::new(leaked, OpenSettings, KEY_CTX),
        "install_hooks" => KeyBinding::new(leaked, InstallHooks, KEY_CTX),
        "remove_hooks" => KeyBinding::new(leaked, RemoveHooks, KEY_CTX),
        "toggle_quick_terminal" | "quick_terminal" => {
            KeyBinding::new(leaked, ToggleQuickTerminal, KEY_CTX)
        }
        "find" | "search" => KeyBinding::new(leaked, Find, KEY_CTX),
        "copy_last_output" => KeyBinding::new(leaked, CopyLastOutput, KEY_CTX),
        "send_output_to_agy" => KeyBinding::new(leaked, SendOutputToAgy, KEY_CTX),
        "open_snippets" => KeyBinding::new(leaked, OpenSnippets, KEY_CTX),
        "open_project_switcher" | "projects" => {
            KeyBinding::new(leaked, OpenProjectSwitcher, KEY_CTX)
        }
        "open_shell_history" | "shell_history" => {
            KeyBinding::new(leaked, OpenShellHistory, KEY_CTX)
        }
        "open_layouts" | "layouts" => KeyBinding::new(leaked, OpenLayouts, KEY_CTX),
        "toggle_zen_mode" | "zen_mode" => KeyBinding::new(leaked, ToggleZenMode, KEY_CTX),
        "save_session" => KeyBinding::new(leaked, SaveSession, KEY_CTX),
        "restore_session" => KeyBinding::new(leaked, RestoreSession, KEY_CTX),
        "toggle_replay" => KeyBinding::new(leaked, ToggleReplay, KEY_CTX),
        "paste_history" => KeyBinding::new(leaked, PasteHistory, KEY_CTX),
        "set_mark" => KeyBinding::new(leaked, SetMark, KEY_CTX),
        "prev_mark" => KeyBinding::new(leaked, PrevMark, KEY_CTX),
        "next_mark" => KeyBinding::new(leaked, NextMark, KEY_CTX),
        "clear_scrollback" | "clear" => KeyBinding::new(leaked, ClearScrollback, KEY_CTX),
        "zoom_in" => KeyBinding::new(leaked, ZoomIn, KEY_CTX),
        "zoom_out" => KeyBinding::new(leaked, ZoomOut, KEY_CTX),
        "zoom_reset" => KeyBinding::new(leaked, ZoomReset, KEY_CTX),
        "toggle_broadcast" | "broadcast" => KeyBinding::new(leaked, ToggleBroadcast, KEY_CTX),
        "rename_tab" => KeyBinding::new(leaked, RenameTab, KEY_CTX),
        "embed_image" => KeyBinding::new(leaked, EmbedImage, KEY_CTX),
        "quit" => KeyBinding::new(leaked, Quit, KEY_CTX),
        _ => return None,
    })
}

pub fn register_menus(cx: &mut App) {
    cx.set_menus(vec![
        Menu {
            name: "Delphin".into(),
            items: vec![
                MenuItem::action("Settings...", OpenSettings),
                MenuItem::separator(),
                MenuItem::action("Install Agent Hooks", InstallHooks),
                MenuItem::action("Remove Agent Hooks", RemoveHooks),
                MenuItem::separator(),
                MenuItem::action("Quit Delphin", Quit),
            ],
            disabled: false,
        },
        Menu {
            name: "Shell".into(),
            items: vec![
                MenuItem::action("New Tab", NewTab),
                MenuItem::action("New Window", NewWindow),
                MenuItem::action("Move Tab to New Window", DetachTabToNewWindow),
                MenuItem::action("Reopen Closed Tab", ReopenClosedTab),
                MenuItem::separator(),
                MenuItem::action("Split Vertically", SplitVertical),
                MenuItem::action("Split Horizontally", SplitHorizontal),
                MenuItem::action("Maximize / Restore Pane", ToggleZoomPane),
                MenuItem::action("Equalize Split Sizes", EqualizeSplits),
                MenuItem::separator(),
                MenuItem::action("Broadcast Input to All Panes", ToggleBroadcast),
                MenuItem::action("Rename Tab...", RenameTab),
                MenuItem::action("Clear Scrollback", ClearScrollback),
                MenuItem::separator(),
                MenuItem::action("Close Pane", ClosePane),
                MenuItem::action("Close Window", CloseWindow),
            ],
            disabled: false,
        },
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::action("Copy", Copy),
                MenuItem::action("Paste", Paste),
                MenuItem::action("Select All", SelectAll),
                MenuItem::separator(),
                MenuItem::action("Find...", Find),
                MenuItem::action("Copy Last Command Output", CopyLastOutput),
                MenuItem::action("Send Last Output to agy", SendOutputToAgy),
                MenuItem::action("Command Snippets...", OpenSnippets),
                MenuItem::action("Embed GIF / Image Inline...", EmbedImage),
                MenuItem::action("Instant Replay", ToggleReplay),
                MenuItem::action("Paste History...", PasteHistory),
                MenuItem::separator(),
                MenuItem::action("Drop Mark", SetMark),
                MenuItem::action("Previous Prompt / Mark", PrevMark),
                MenuItem::action("Next Prompt / Mark", NextMark),
                MenuItem::separator(),
                MenuItem::action("Clear Scrollback", ClearScrollback),
            ],
            disabled: false,
        },
        Menu {
            name: "View".into(),
            items: vec![
                MenuItem::action("Command Palette", TogglePalette),
                MenuItem::action("Agent Launcher", ToggleAgentLauncher),
                MenuItem::action("Resume agy Session...", ResumeAgySession),
                MenuItem::action("Jump to Next Waiting Agent", JumpNextWaitingAgent),
                MenuItem::action("Toggle Agent Sidebar", ToggleSidebar),
                MenuItem::action("Toggle Quick Terminal", ToggleQuickTerminal),
                MenuItem::separator(),
                MenuItem::action("Zoom In", ZoomIn),
                MenuItem::action("Zoom Out", ZoomOut),
                MenuItem::action("Actual Size", ZoomReset),
                MenuItem::separator(),
                MenuItem::action("Next Tab", NextTab),
                MenuItem::action("Previous Tab", PrevTab),
            ],
            disabled: false,
        },
        Menu {
            name: "Window".into(),
            items: vec![
                MenuItem::action("Minimize", MinimizeWindow),
                MenuItem::action("Toggle Fullscreen", ToggleFullscreen),
                MenuItem::separator(),
                MenuItem::action("Move Tab to New Window", DetachTabToNewWindow),
                MenuItem::action("Merge All Windows", MergeAllWindows),
                MenuItem::separator(),
                MenuItem::action("Save Workspace Session", SaveSession),
                MenuItem::action("Restore Last Workspace Session", RestoreSession),
                MenuItem::separator(),
                MenuItem::action("Next Tab", NextTab),
                MenuItem::action("Previous Tab", PrevTab),
            ],
            disabled: false,
        },
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_shifted_punct_and_validates_all_default_bindings() {
        assert_eq!(normalize_keybind_spec("cmd-shift-]"), "cmd-}");
        assert_eq!(normalize_keybind_spec("shift-cmd-["), "cmd-{");
        assert_eq!(normalize_keybind_spec("cmd-shift-="), "cmd-+");
        assert_eq!(normalize_keybind_spec("cmd--"), "cmd--");
        assert_eq!(format_display_shortcut("cmd-}"), "⌘⇧]");
        assert_eq!(format_display_shortcut("ctrl-cmd-left"), "⌃⌘←");

        for spec in ACTION_SPECS {
            if !spec.default_keys.is_empty() {
                assert!(
                    build_binding(spec.default_keys, spec.id).is_some(),
                    "failed to build default binding for {} ({})",
                    spec.id,
                    spec.default_keys
                );
            }
            assert!(
                build_binding("cmd-p", spec.id).is_some(),
                "action {} is missing from build_binding",
                spec.id
            );
        }
    }

    #[test]
    fn key_context_predicate_requires_non_empty_workspace_context() {
        let pred = gpui::KeyBindingContextPredicate::parse(KEY_CTX.unwrap()).unwrap();
        let workspace_ctx = gpui::KeyContext::parse("Workspace").unwrap();
        let recording_ctx = gpui::KeyContext::parse("RecordingKeybind").unwrap();

        assert!(pred.eval(&[workspace_ctx]));
        assert!(!pred.eval(&[recording_ctx]));
        assert!(!pred.eval(&[]));
    }
}
