//! Overlay modals: Command Palette (Cmd+Shift+P), Agent Launcher (Cmd+Shift+A), and Setup Wizard.

use delphin_config::{LayoutPreset, WidgetConfig, WidgetDisplayMode, WidgetLocation};
use delphin_ipc::AgentKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupDraftField {
    AppOpen,
    NewWindow,
    NewTab,
}

#[derive(Debug, Clone)]
pub struct StartupDraft {
    pub field: StartupDraftField,
    pub value: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WidgetDraftField {
    Label,
    Command,
}

#[derive(Debug, Clone)]
pub struct WidgetDraft {
    pub editing_id: Option<String>,
    pub label: String,
    pub command: String,
    pub icon: Option<String>,
    pub location: WidgetLocation,
    pub display_mode: WidgetDisplayMode,
    pub interval_secs: u64,
    pub color: Option<String>,
    pub focused_field: WidgetDraftField,
    pub test_output: Option<Result<String, String>>,
    pub test_running: bool,
}

impl WidgetDraft {
    pub fn new_empty() -> Self {
        Self {
            editing_id: None,
            label: String::new(),
            command: String::new(),
            icon: None,
            location: WidgetLocation::Both,
            display_mode: WidgetDisplayMode::Card,
            interval_secs: 10,
            color: None,
            focused_field: WidgetDraftField::Label,
            test_output: None,
            test_running: false,
        }
    }

    pub fn from_config(w: &WidgetConfig) -> Self {
        Self {
            editing_id: Some(w.id.clone()),
            label: w.label.clone(),
            command: w.command.clone().unwrap_or_default(),
            icon: w.icon.clone(),
            location: w.location,
            display_mode: w.display_mode,
            interval_secs: w.interval_secs.max(1),
            color: w.color.clone(),
            focused_field: WidgetDraftField::Command,
            test_output: None,
            test_running: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LaunchTarget {
    #[default]
    NewTab,
    SplitRight,
    SplitDown,
}

impl LaunchTarget {
    pub fn next(self) -> Self {
        match self {
            Self::NewTab => Self::SplitRight,
            Self::SplitRight => Self::SplitDown,
            Self::SplitDown => Self::NewTab,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::NewTab => "new tab",
            Self::SplitRight => "split right",
            Self::SplitDown => "split down",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteCommand {
    NewTab,
    NewWindow,
    DetachTabToNewWindow,
    MergeAllWindows,
    SplitVertical,
    SplitHorizontal,
    EqualizeSplits,
    ClosePane,
    ToggleSidebar,
    OpenSettings,
    CreateWidget,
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
    OpenProjectSwitcher,
    OpenShellHistory,
    OpenLayouts,
    SaveCurrentLayout,
    ToggleZenMode,
    ApplyLayoutPreset(LayoutPreset),
    SaveSession,
    RestoreSession,
    ToggleReplay,
    RenameTab,
    ReopenClosedTab,
    PasteHistory,
    SetMark,
    PrevMark,
    NextMark,
    EmbedImage,
    ResumeAgyPicker,
    ContinueAgyLatest,
    JumpNextWaitingAgent,
    InstallHooks,
    RemoveHooks,
    RunSetupWizard,
    LaunchAgent(AgentKind),
    LaunchAgentContinue(AgentKind),
}

#[derive(Debug, Clone)]
pub struct PaletteItem {
    pub title: &'static str,
    pub action_id: Option<&'static str>,
    pub fallback_shortcut: &'static str,
    pub command: PaletteCommand,
}

pub const COMMAND_ITEMS: &[PaletteItem] = &[
    PaletteItem {
        title: "New Tab",
        action_id: Some("new_tab"),
        fallback_shortcut: "⌘T",
        command: PaletteCommand::NewTab,
    },
    PaletteItem {
        title: "New Window",
        action_id: Some("new_window"),
        fallback_shortcut: "⌘N",
        command: PaletteCommand::NewWindow,
    },
    PaletteItem {
        title: "Move Tab to New Window",
        action_id: Some("detach_tab"),
        fallback_shortcut: "⌘⇧N",
        command: PaletteCommand::DetachTabToNewWindow,
    },
    PaletteItem {
        title: "Merge All Windows",
        action_id: Some("merge_all_windows"),
        fallback_shortcut: "",
        command: PaletteCommand::MergeAllWindows,
    },
    PaletteItem {
        title: "Reopen Closed Tab",
        action_id: Some("reopen_tab"),
        fallback_shortcut: "⌘⇧T",
        command: PaletteCommand::ReopenClosedTab,
    },
    PaletteItem {
        title: "Split Vertically",
        action_id: Some("split_vertical"),
        fallback_shortcut: "⌘D",
        command: PaletteCommand::SplitVertical,
    },
    PaletteItem {
        title: "Split Horizontally",
        action_id: Some("split_horizontal"),
        fallback_shortcut: "⌘⇧D",
        command: PaletteCommand::SplitHorizontal,
    },
    PaletteItem {
        title: "Maximize / Restore Pane",
        action_id: Some("toggle_zoom_pane"),
        fallback_shortcut: "⌘⇧↩",
        command: PaletteCommand::ToggleZoomPane,
    },
    PaletteItem {
        title: "Equalize Split Sizes",
        action_id: Some("equalize_splits"),
        fallback_shortcut: "⌘⇧E",
        command: PaletteCommand::EqualizeSplits,
    },
    PaletteItem {
        title: "Close Pane",
        action_id: Some("close_pane"),
        fallback_shortcut: "⌘W",
        command: PaletteCommand::ClosePane,
    },
    PaletteItem {
        title: "Toggle Agent Sidebar",
        action_id: Some("toggle_sidebar"),
        fallback_shortcut: "⌘⇧S",
        command: PaletteCommand::ToggleSidebar,
    },
    PaletteItem {
        title: "Jump to Next Waiting Agent",
        action_id: Some("jump_waiting_agent"),
        fallback_shortcut: "⌘⇧J",
        command: PaletteCommand::JumpNextWaitingAgent,
    },
    PaletteItem {
        title: "Open Settings",
        action_id: Some("open_settings"),
        fallback_shortcut: "⌘,",
        command: PaletteCommand::OpenSettings,
    },
    PaletteItem {
        title: "Create Custom Widget / Panel…",
        action_id: None,
        fallback_shortcut: "",
        command: PaletteCommand::CreateWidget,
    },
    PaletteItem {
        title: "Toggle Quick Terminal",
        action_id: Some("toggle_quick_terminal"),
        fallback_shortcut: "⌥D",
        command: PaletteCommand::ToggleQuickTerminal,
    },
    PaletteItem {
        title: "Find in Terminal",
        action_id: Some("find"),
        fallback_shortcut: "⌘F",
        command: PaletteCommand::Find,
    },
    PaletteItem {
        title: "Embed GIF / Image Inline…",
        action_id: Some("embed_image"),
        fallback_shortcut: "",
        command: PaletteCommand::EmbedImage,
    },
    PaletteItem {
        title: "Copy Last Command Output",
        action_id: Some("copy_last_output"),
        fallback_shortcut: "⌘⌥C",
        command: PaletteCommand::CopyLastOutput,
    },
    PaletteItem {
        title: "Send Last Output to agy",
        action_id: Some("send_output_to_agy"),
        fallback_shortcut: "⌘⌥A",
        command: PaletteCommand::SendOutputToAgy,
    },
    PaletteItem {
        title: "Command Snippets…",
        action_id: Some("open_snippets"),
        fallback_shortcut: "⌘⇧K",
        command: PaletteCommand::OpenSnippets,
    },
    PaletteItem {
        title: "Project / Git Repo Switcher…",
        action_id: Some("open_project_switcher"),
        fallback_shortcut: "⌘⇧O",
        command: PaletteCommand::OpenProjectSwitcher,
    },
    PaletteItem {
        title: "Fuzzy Shell History…",
        action_id: Some("open_shell_history"),
        fallback_shortcut: "⌃⌘R",
        command: PaletteCommand::OpenShellHistory,
    },
    PaletteItem {
        title: "Workspace Layouts & Profiles…",
        action_id: Some("open_layouts"),
        fallback_shortcut: "⌘⇧L",
        command: PaletteCommand::OpenLayouts,
    },
    PaletteItem {
        title: "Save Current Window as Layout…",
        action_id: None,
        fallback_shortcut: "",
        command: PaletteCommand::SaveCurrentLayout,
    },
    PaletteItem {
        title: "Toggle Zen Focus Mode",
        action_id: Some("toggle_zen_mode"),
        fallback_shortcut: "⌘⇧Z",
        command: PaletteCommand::ToggleZenMode,
    },
    PaletteItem {
        title: "Layout Preset: Balanced",
        action_id: None,
        fallback_shortcut: "",
        command: PaletteCommand::ApplyLayoutPreset(LayoutPreset::Balanced),
    },
    PaletteItem {
        title: "Layout Preset: Minimal",
        action_id: None,
        fallback_shortcut: "",
        command: PaletteCommand::ApplyLayoutPreset(LayoutPreset::Minimal),
    },
    PaletteItem {
        title: "Layout Preset: Agent Command Center",
        action_id: None,
        fallback_shortcut: "",
        command: PaletteCommand::ApplyLayoutPreset(LayoutPreset::AgentCenter),
    },
    PaletteItem {
        title: "Layout Preset: Zen Focus",
        action_id: None,
        fallback_shortcut: "",
        command: PaletteCommand::ApplyLayoutPreset(LayoutPreset::Zen),
    },
    PaletteItem {
        title: "Instant Replay (Scrub Screen)",
        action_id: Some("toggle_replay"),
        fallback_shortcut: "⌘⌥R",
        command: PaletteCommand::ToggleReplay,
    },
    PaletteItem {
        title: "Save Workspace Session",
        action_id: Some("save_session"),
        fallback_shortcut: "",
        command: PaletteCommand::SaveSession,
    },
    PaletteItem {
        title: "Restore Last Workspace Session",
        action_id: Some("restore_session"),
        fallback_shortcut: "",
        command: PaletteCommand::RestoreSession,
    },
    PaletteItem {
        title: "Paste History",
        action_id: Some("paste_history"),
        fallback_shortcut: "⌘⇧H",
        command: PaletteCommand::PasteHistory,
    },
    PaletteItem {
        title: "Drop Scrollback Mark",
        action_id: Some("set_mark"),
        fallback_shortcut: "⌘⇧M",
        command: PaletteCommand::SetMark,
    },
    PaletteItem {
        title: "Jump to Previous Prompt / Mark",
        action_id: Some("prev_mark"),
        fallback_shortcut: "⌘⇧↑",
        command: PaletteCommand::PrevMark,
    },
    PaletteItem {
        title: "Jump to Next Prompt / Mark",
        action_id: Some("next_mark"),
        fallback_shortcut: "⌘⇧↓",
        command: PaletteCommand::NextMark,
    },
    PaletteItem {
        title: "Clear Scrollback",
        action_id: Some("clear_scrollback"),
        fallback_shortcut: "⌘K",
        command: PaletteCommand::ClearScrollback,
    },
    PaletteItem {
        title: "Toggle Broadcast Input (All Panes)",
        action_id: Some("toggle_broadcast"),
        fallback_shortcut: "⌘⌥I",
        command: PaletteCommand::ToggleBroadcast,
    },
    PaletteItem {
        title: "Rename Current Tab",
        action_id: Some("rename_tab"),
        fallback_shortcut: "⌘⇧R",
        command: PaletteCommand::RenameTab,
    },
    PaletteItem {
        title: "Zoom In Font",
        action_id: Some("zoom_in"),
        fallback_shortcut: "⌘+",
        command: PaletteCommand::ZoomIn,
    },
    PaletteItem {
        title: "Zoom Out Font",
        action_id: Some("zoom_out"),
        fallback_shortcut: "⌘-",
        command: PaletteCommand::ZoomOut,
    },
    PaletteItem {
        title: "Reset Font Zoom",
        action_id: Some("zoom_reset"),
        fallback_shortcut: "⌘0",
        command: PaletteCommand::ZoomReset,
    },
    PaletteItem {
        title: "Install Agent Hooks",
        action_id: Some("install_hooks"),
        fallback_shortcut: "",
        command: PaletteCommand::InstallHooks,
    },
    PaletteItem {
        title: "Remove Agent Hooks",
        action_id: Some("remove_hooks"),
        fallback_shortcut: "",
        command: PaletteCommand::RemoveHooks,
    },
    PaletteItem {
        title: "Run Initial Setup Wizard…",
        action_id: None,
        fallback_shortcut: "",
        command: PaletteCommand::RunSetupWizard,
    },
    PaletteItem {
        title: "Launch Claude Code",
        action_id: None,
        fallback_shortcut: "",
        command: PaletteCommand::LaunchAgent(AgentKind::Claude),
    },
    PaletteItem {
        title: "Launch Codex",
        action_id: None,
        fallback_shortcut: "",
        command: PaletteCommand::LaunchAgent(AgentKind::Codex),
    },
    PaletteItem {
        title: "Launch OpenCode",
        action_id: None,
        fallback_shortcut: "",
        command: PaletteCommand::LaunchAgent(AgentKind::Opencode),
    },
    PaletteItem {
        title: "Launch Gemini CLI",
        action_id: None,
        fallback_shortcut: "",
        command: PaletteCommand::LaunchAgent(AgentKind::Gemini),
    },
    PaletteItem {
        title: "Launch agy",
        action_id: None,
        fallback_shortcut: "",
        command: PaletteCommand::LaunchAgent(AgentKind::Agy),
    },
    PaletteItem {
        title: "Resume Agent Session…",
        action_id: Some("resume_agy"),
        fallback_shortcut: "⌘⇧G",
        command: PaletteCommand::ResumeAgyPicker,
    },
    PaletteItem {
        title: "Continue Most Recent agy Session",
        action_id: None,
        fallback_shortcut: "",
        command: PaletteCommand::ContinueAgyLatest,
    },
];

pub struct AgentLauncherItem {
    pub title: &'static str,
    pub agent: AgentKind,
    pub badge: &'static str,
    pub command: PaletteCommand,
}

pub const AGENT_ITEMS: &[AgentLauncherItem] = &[
    AgentLauncherItem {
        title: "agy (New Session)",
        agent: AgentKind::Agy,
        badge: "agy",
        command: PaletteCommand::LaunchAgent(AgentKind::Agy),
    },
    AgentLauncherItem {
        title: "agy (Continue Latest)",
        agent: AgentKind::Agy,
        badge: "agy --continue",
        command: PaletteCommand::ContinueAgyLatest,
    },
    AgentLauncherItem {
        title: "agy (Resume Session…)",
        agent: AgentKind::Agy,
        badge: "resume",
        command: PaletteCommand::ResumeAgyPicker,
    },
    AgentLauncherItem {
        title: "Claude Code",
        agent: AgentKind::Claude,
        badge: "claude",
        command: PaletteCommand::LaunchAgent(AgentKind::Claude),
    },
    AgentLauncherItem {
        title: "Claude Code (Continue)",
        agent: AgentKind::Claude,
        badge: "claude -c",
        command: PaletteCommand::LaunchAgentContinue(AgentKind::Claude),
    },
    AgentLauncherItem {
        title: "Codex",
        agent: AgentKind::Codex,
        badge: "codex",
        command: PaletteCommand::LaunchAgent(AgentKind::Codex),
    },
    AgentLauncherItem {
        title: "OpenCode",
        agent: AgentKind::Opencode,
        badge: "opencode",
        command: PaletteCommand::LaunchAgent(AgentKind::Opencode),
    },
    AgentLauncherItem {
        title: "Gemini CLI",
        agent: AgentKind::Gemini,
        badge: "gemini",
        command: PaletteCommand::LaunchAgent(AgentKind::Gemini),
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Appearance,
    Layout,
    FontCursor,
    Startup,
    ShellInput,
    Agents,
    Widgets,
    QuickTerminal,
    Shortcuts,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OnboardingStep {
    #[default]
    Permissions,
    Theme,
    Font,
    Harnesses,
}

impl OnboardingStep {
    pub const ALL: [OnboardingStep; 4] =
        [Self::Permissions, Self::Theme, Self::Font, Self::Harnesses];

    pub fn title(self) -> &'static str {
        match self {
            Self::Permissions => "Permissions",
            Self::Theme => "Appearance",
            Self::Font => "Typography",
            Self::Harnesses => "Coding Agents",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::Permissions => "Notifications & Finder",
            Self::Theme => "Mode & color theme",
            Self::Font => "Font, size & cursor",
            Self::Harnesses => "Connect agent hooks",
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Permissions => 0,
            Self::Theme => 1,
            Self::Font => 2,
            Self::Harnesses => 3,
        }
    }

    pub fn next(self) -> Option<Self> {
        match self {
            Self::Permissions => Some(Self::Theme),
            Self::Theme => Some(Self::Font),
            Self::Font => Some(Self::Harnesses),
            Self::Harnesses => None,
        }
    }

    pub fn prev(self) -> Option<Self> {
        match self {
            Self::Permissions => None,
            Self::Theme => Some(Self::Permissions),
            Self::Font => Some(Self::Theme),
            Self::Harnesses => Some(Self::Font),
        }
    }
}

#[derive(Debug, Clone)]
pub struct OnboardingState {
    pub step: OnboardingStep,
    pub selected_harnesses: Vec<AgentKind>,
    pub detected_harnesses: Vec<AgentKind>,
    pub known_harnesses: Vec<(AgentKind, String)>,
    pub bundled_app: bool,
    pub fda_state: delphin_macos::PermissionState,
    pub finder_registered: bool,
    pub notifications_prompted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseTarget {
    Tab(usize),
    ActivePane,
    Window,
}

#[derive(Debug, Clone)]
pub enum OverlayMode {
    CommandPalette {
        query: String,
        selected: usize,
    },
    AgentLauncher {
        target: LaunchTarget,
        selected: usize,
    },
    AgyResume {
        query: String,
        split: bool,
        selected: usize,
    },
    PasteHistory {
        query: String,
        selected: usize,
    },
    Snippets {
        query: String,
        selected: usize,
    },
    ProjectSwitcher {
        query: String,
        projects: Vec<crate::projects::ProjectEntry>,
        loading: bool,
        selected: usize,
    },
    ShellHistory {
        query: String,
        entries: Vec<crate::shell_history::HistoryEntry>,
        loading: bool,
        selected: usize,
    },
    Layouts {
        query: String,
        layouts: Vec<crate::layouts::SavedLayout>,
        selected: usize,
        saving_name: Option<String>,
    },
    InstantReplay {
        frames: Vec<Vec<String>>,
        index: usize,
    },
    RenameTab {
        input: String,
    },
    EmbedImage {
        input: String,
    },
    ConfirmClose {
        target: CloseTarget,
        running_procs: Vec<String>,
    },
    Settings(SettingsTab),
    Onboarding(OnboardingState),
}

/// Score a case-insensitive query against a candidate (lower = better match).
/// Ranks: prefix (0) > word-boundary substring (100) > substring (200) > subsequence (300 + span).
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<u32> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return Some(0);
    }
    let cand = candidate.to_ascii_lowercase();
    if cand.starts_with(&q) {
        return Some(0);
    }
    if let Some(pos) = cand.find(&q) {
        let at_boundary = pos == 0
            || cand[..pos]
                .chars()
                .next_back()
                .is_some_and(|ch| !ch.is_alphanumeric());
        return Some(if at_boundary {
            100 + pos as u32
        } else {
            200 + pos as u32
        });
    }
    let mut chars = cand.char_indices();
    let mut first_idx = None;
    let mut last_idx = 0usize;
    for qc in q.chars() {
        let mut found = None;
        for (idx, cc) in chars.by_ref() {
            if cc == qc {
                found = Some(idx);
                break;
            }
        }
        let idx = found?;
        if first_idx.is_none() {
            first_idx = Some(idx);
        }
        last_idx = idx;
    }
    let span = last_idx.saturating_sub(first_idx.unwrap_or(0)) as u32;
    Some(300 + span)
}

/// Simple case-insensitive fuzzy/subsequence match for command palette filtering.
pub fn fuzzy_matches(query: &str, candidate: &str) -> bool {
    fuzzy_score(query, candidate).is_some()
}

pub fn filter_commands(query: &str) -> Vec<&'static PaletteItem> {
    if query.trim().is_empty() {
        return COMMAND_ITEMS.iter().collect();
    }
    let mut scored: Vec<(u32, usize, &'static PaletteItem)> = COMMAND_ITEMS
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| fuzzy_score(query, item.title).map(|s| (s, idx, item)))
        .collect();
    scored.sort_by_key(|(s, idx, _)| (*s, *idx));
    scored.into_iter().map(|(_, _, item)| item).collect()
}
