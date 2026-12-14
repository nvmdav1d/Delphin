//! Delphin TOML configuration schema and defaults.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub setup_completed: bool,
    pub shell: String,
    pub theme: String,
    pub theme_light: String,
    pub font: FontConfig,
    pub cursor: CursorConfig,
    pub window: WindowConfig,
    pub scrollback: usize,
    pub option_as_meta: OptionAsMetaConfig,
    pub quick_terminal: QuickTerminalConfig,
    pub agents: AgentsConfig,
    pub startup: StartupConfig,
    #[serde(default = "default_widgets")]
    pub widget: Vec<WidgetConfig>,
    #[serde(default)]
    pub trigger: Vec<TriggerConfig>,
    #[serde(default)]
    pub keybind: Vec<KeybindConfig>,
    #[serde(default = "default_snippets")]
    pub snippet: Vec<SnippetConfig>,
    #[serde(default = "default_danger_patterns")]
    pub danger_patterns: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        let shell = if Path::new("/opt/homebrew/bin/fish").exists() {
            "/opt/homebrew/bin/fish".to_string()
        } else {
            std::env::var("SHELL")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "/bin/zsh".to_string())
        };
        Self {
            setup_completed: false,
            shell,
            theme: "catppuccin-mocha".to_string(),
            theme_light: "catppuccin-latte".to_string(),
            font: FontConfig::default(),
            cursor: CursorConfig::default(),
            window: WindowConfig::default(),
            scrollback: 4_000,
            option_as_meta: OptionAsMetaConfig::Left,
            quick_terminal: QuickTerminalConfig::default(),
            agents: AgentsConfig::default(),
            startup: StartupConfig::default(),
            widget: default_widgets(),
            trigger: Vec::new(),
            keybind: Vec::new(),
            snippet: default_snippets(),
            danger_patterns: default_danger_patterns(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FontConfig {
    pub family: String,
    pub size: f32,
    pub line_height: f32,
    pub ligatures: bool,
}

impl Default for FontConfig {
    fn default() -> Self {
        Self {
            family: "Menlo".to_string(),
            size: 14.0,
            line_height: 1.25,
            ligatures: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CursorStyle {
    Block,
    #[default]
    Beam,
    Underline,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct CursorConfig {
    pub style: CursorStyle,
    pub blink: bool,
}

impl Default for CursorConfig {
    fn default() -> Self {
        Self {
            style: CursorStyle::Beam,
            blink: true,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AppearanceMode {
    #[default]
    Auto,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum BadgeMode {
    #[default]
    Off,
    Folder,
    App,
    Custom,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum TabBarStyle {
    #[default]
    Pills,
    Underline,
    Minimal,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum BarPosition {
    #[default]
    Bottom,
    Top,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum SidebarPosition {
    #[default]
    Right,
    Left,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum LayoutPreset {
    #[default]
    Balanced,
    Minimal,
    AgentCenter,
    Zen,
    Custom,
}

impl LayoutPreset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Balanced => "balanced",
            Self::Minimal => "minimal",
            Self::AgentCenter => "agent_center",
            Self::Zen => "zen",
            Self::Custom => "custom",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Balanced => "Balanced",
            Self::Minimal => "Minimal",
            Self::AgentCenter => "Agent Command Center",
            Self::Zen => "Zen Focus",
            Self::Custom => "Custom",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum TabCloseMode {
    #[default]
    Hover,
    Always,
    Active,
}

impl TabCloseMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hover => "hover",
            Self::Always => "always",
            Self::Active => "active",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct StartupConfig {
    /// Master switch for startup scripts/commands.
    pub enabled: bool,
    /// Command or script path to run once when Delphin first opens.
    pub on_app_open: Option<String>,
    /// Command or script path to run in the first tab of each new window.
    pub on_new_window: Option<String>,
    /// Command or script path to run in each new tab.
    pub on_new_tab: Option<String>,
    /// Also run `on_new_tab` when splitting a new pane.
    pub run_on_split: bool,
    /// Short delay (ms) before writing the command to the interactive shell PTY.
    pub delay_ms: u64,
}

impl Default for StartupConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            on_app_open: None,
            on_new_window: None,
            on_new_tab: None,
            run_on_split: false,
            delay_ms: 140,
        }
    }
}

/// Convert a configured startup command or script file path into a shell command string.
/// If `raw` points to an existing file (supporting `~/` expansion), it is safely quoted and invoked.
pub fn resolve_startup_command(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let expanded = if let Some(rest) = trimmed.strip_prefix("~/") {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .map(|h| h.join(rest))
    } else if trimmed.starts_with('/') {
        Some(PathBuf::from(trimmed))
    } else {
        None
    };
    if let Some(path) = expanded
        && path.is_file()
    {
        let escaped = path.to_string_lossy().replace('\'', "'\\''");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let is_exec = std::fs::metadata(&path)
                .map(|m| (m.permissions().mode() & 0o111) != 0)
                .unwrap_or(false);
            if is_exec {
                return Some(format!("'{escaped}'"));
            }
        }
        return Some(format!("sh '{escaped}'"));
    }
    Some(trimmed.to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct WindowConfig {
    pub appearance: AppearanceMode,
    pub opacity: f32,
    pub blur: bool,
    pub padding: f32,
    pub titlebar: String,
    pub badge: BadgeMode,
    pub badge_text: String,
    pub restore_session: bool,
    pub inline_images: bool,
    pub background_image: Option<String>,
    pub background_image_opacity: f32,
    pub accent_color: Option<String>,
    pub layout_preset: LayoutPreset,
    pub tab_bar_style: TabBarStyle,
    pub tab_bar_height: f32,
    pub hide_tab_bar_when_single: bool,
    pub tab_show_index: bool,
    pub tab_show_agent_badge: bool,
    pub tab_show_close_button: TabCloseMode,
    pub show_statusbar: bool,
    pub statusbar_position: BarPosition,
    pub statusbar_show_cwd: bool,
    pub statusbar_show_pane_count: bool,
    pub sidebar_position: SidebarPosition,
    pub sidebar_width: f32,
    pub show_pane_headers: bool,
    pub inactive_pane_dim: f32,
    pub pane_gap: f32,
    pub pane_corner_radius: f32,
    pub compact_chrome: bool,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            appearance: AppearanceMode::Auto,
            opacity: 0.92,
            blur: true,
            padding: 10.0,
            titlebar: "transparent".to_string(),
            badge: BadgeMode::Off,
            badge_text: String::new(),
            restore_session: true,
            inline_images: true,
            background_image: None,
            background_image_opacity: 0.22,
            accent_color: None,
            layout_preset: LayoutPreset::Balanced,
            tab_bar_style: TabBarStyle::Pills,
            tab_bar_height: 38.0,
            hide_tab_bar_when_single: false,
            tab_show_index: true,
            tab_show_agent_badge: true,
            tab_show_close_button: TabCloseMode::Hover,
            show_statusbar: true,
            statusbar_position: BarPosition::Bottom,
            statusbar_show_cwd: true,
            statusbar_show_pane_count: true,
            sidebar_position: SidebarPosition::Right,
            sidebar_width: 268.0,
            show_pane_headers: true,
            inactive_pane_dim: 0.0,
            pane_gap: 0.0,
            pane_corner_radius: 0.0,
            compact_chrome: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum OptionAsMetaConfig {
    #[default]
    Left,
    Both,
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct QuickTerminalConfig {
    pub hotkey: String,
    pub position: String,
    pub height: f32,
}

impl Default for QuickTerminalConfig {
    fn default() -> Self {
        Self {
            hotkey: "alt-d".to_string(),
            position: "top".to_string(),
            height: 0.4,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HooksConsent {
    Ask,
    Accepted,
    Declined,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AgentsConfig {
    pub notify_on: Vec<String>,
    pub notify_only_when_unfocused: bool,
    pub long_command_seconds: u64,
    pub hooks_consent: HooksConsent,
    /// Launch Claude Code with `--dangerously-skip-permissions`. Insecure; off by default.
    pub claude_skip_permissions: bool,
}

impl Default for AgentsConfig {
    fn default() -> Self {
        Self {
            notify_on: vec!["needs_input".to_string(), "done".to_string()],
            notify_only_when_unfocused: true,
            long_command_seconds: 15,
            hooks_consent: HooksConsent::Ask,
            claude_skip_permissions: false,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum WidgetKind {
    #[default]
    AgyTokens,
    Cpu,
    Memory,
    Git,
    Clock,
    Command,
}

impl WidgetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AgyTokens => "agy_tokens",
            Self::Cpu => "cpu",
            Self::Memory => "memory",
            Self::Git => "git",
            Self::Clock => "clock",
            Self::Command => "command",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum WidgetLocation {
    #[default]
    Statusbar,
    Sidebar,
    Both,
}

impl WidgetLocation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Statusbar => "statusbar",
            Self::Sidebar => "sidebar",
            Self::Both => "both",
        }
    }

    pub fn in_statusbar(self) -> bool {
        matches!(self, Self::Statusbar | Self::Both)
    }

    pub fn in_sidebar(self) -> bool {
        matches!(self, Self::Sidebar | Self::Both)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum WidgetDisplayMode {
    Chip,
    #[default]
    Card,
    Progress,
    Log,
}

impl WidgetDisplayMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Chip => "chip",
            Self::Card => "card",
            Self::Progress => "progress",
            Self::Log => "log",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct WidgetConfig {
    pub id: String,
    pub kind: WidgetKind,
    pub label: String,
    pub icon: Option<String>,
    pub command: Option<String>,
    pub interval_secs: u64,
    pub location: WidgetLocation,
    pub display_mode: WidgetDisplayMode,
    pub color: Option<String>,
    pub enabled: bool,
}

impl Default for WidgetConfig {
    fn default() -> Self {
        Self {
            id: "custom".to_string(),
            kind: WidgetKind::Command,
            label: "Custom".to_string(),
            icon: None,
            command: None,
            interval_secs: 10,
            location: WidgetLocation::Statusbar,
            display_mode: WidgetDisplayMode::Card,
            color: None,
            enabled: true,
        }
    }
}

pub fn default_widgets() -> Vec<WidgetConfig> {
    vec![
        WidgetConfig {
            id: "agy_tokens".into(),
            kind: WidgetKind::AgyTokens,
            label: "agy Tokens".into(),
            icon: None,
            command: None,
            interval_secs: 1,
            location: WidgetLocation::Both,
            display_mode: WidgetDisplayMode::Card,
            color: None,
            enabled: true,
        },
        WidgetConfig {
            id: "cpu".into(),
            kind: WidgetKind::Cpu,
            label: "CPU".into(),
            icon: None,
            command: None,
            interval_secs: 2,
            location: WidgetLocation::Both,
            display_mode: WidgetDisplayMode::Progress,
            color: None,
            enabled: true,
        },
        WidgetConfig {
            id: "memory".into(),
            kind: WidgetKind::Memory,
            label: "Memory".into(),
            icon: None,
            command: None,
            interval_secs: 2,
            location: WidgetLocation::Both,
            display_mode: WidgetDisplayMode::Progress,
            color: None,
            enabled: true,
        },
        WidgetConfig {
            id: "git".into(),
            kind: WidgetKind::Git,
            label: "Git Branch".into(),
            icon: None,
            command: None,
            interval_secs: 2,
            location: WidgetLocation::Statusbar,
            display_mode: WidgetDisplayMode::Chip,
            color: None,
            enabled: true,
        },
        WidgetConfig {
            id: "clock".into(),
            kind: WidgetKind::Clock,
            label: "Clock".into(),
            icon: None,
            command: None,
            interval_secs: 5,
            location: WidgetLocation::Statusbar,
            display_mode: WidgetDisplayMode::Chip,
            color: None,
            enabled: false,
        },
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TriggerConfig {
    pub pattern: String,
    pub title: String,
    pub enabled: bool,
}

impl Default for TriggerConfig {
    fn default() -> Self {
        Self {
            pattern: String::new(),
            title: "Trigger matched".to_string(),
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct KeybindConfig {
    pub keys: String,
    pub action: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SnippetConfig {
    pub name: String,
    pub command: String,
    pub description: String,
}

fn default_snippets() -> Vec<SnippetConfig> {
    vec![
        SnippetConfig {
            name: "Git Status & Short Log".to_string(),
            command: "git status -sb && git log -n 5 --oneline".to_string(),
            description: "Quick repo state overview".to_string(),
        },
        SnippetConfig {
            name: "Listening Ports".to_string(),
            command: "lsof -iTCP -sTCP:LISTEN -n -P".to_string(),
            description: "Show local TCP servers".to_string(),
        },
        SnippetConfig {
            name: "agy Review Changes".to_string(),
            command: "agy \"Review my uncommitted git diff and flag any bugs\"".to_string(),
            description: "Ask agy to review git diff".to_string(),
        },
    ]
}

fn default_danger_patterns() -> Vec<String> {
    vec![
        "root@".to_string(),
        "prod".to_string(),
        "production".to_string(),
    ]
}

static CONFIG_DIR_OVERRIDE: OnceLock<PathBuf> = OnceLock::new();

/// Override the configuration directory for this process (e.g., via `--config-dir`).
pub fn set_config_dir_override(dir: PathBuf) {
    let _ = CONFIG_DIR_OVERRIDE.set(dir);
}

pub fn default_config_dir() -> PathBuf {
    if let Some(dir) = CONFIG_DIR_OVERRIDE.get() {
        return dir.clone();
    }
    if let Ok(dir) = std::env::var("DELPHIN_CONFIG_DIR")
        && !dir.is_empty()
    {
        return PathBuf::from(dir);
    }
    if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
        && !xdg.is_empty()
    {
        return PathBuf::from(xdg).join("delphin");
    }
    let home = std::env::var("HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| ".".to_string());
    PathBuf::from(home).join(".config").join("delphin")
}

pub fn default_config_path() -> PathBuf {
    default_config_dir().join("config.toml")
}

fn sanitize_f32(val: f32, default: f32, min: f32, max: f32) -> f32 {
    if val.is_finite() {
        val.clamp(min, max)
    } else {
        default
    }
}

impl Config {
    /// Clamp numeric settings to safe finite bounds without rejecting user configs.
    pub fn sanitize(&mut self) {
        self.font.size = sanitize_f32(self.font.size, 14.0, 6.0, 96.0);
        self.font.line_height = sanitize_f32(self.font.line_height, 1.25, 0.8, 3.0);
        self.window.opacity = sanitize_f32(self.window.opacity, 0.92, 0.1, 1.0);
        self.window.background_image_opacity =
            sanitize_f32(self.window.background_image_opacity, 0.22, 0.0, 1.0);
        self.window.padding = sanitize_f32(self.window.padding, 10.0, 0.0, 64.0);
        self.window.tab_bar_height = sanitize_f32(self.window.tab_bar_height, 38.0, 24.0, 64.0);
        self.window.sidebar_width = sanitize_f32(self.window.sidebar_width, 268.0, 180.0, 600.0);
        self.window.inactive_pane_dim = sanitize_f32(self.window.inactive_pane_dim, 0.0, 0.0, 0.85);
        self.window.pane_gap = sanitize_f32(self.window.pane_gap, 0.0, 0.0, 20.0);
        self.window.pane_corner_radius =
            sanitize_f32(self.window.pane_corner_radius, 0.0, 0.0, 16.0);
        self.startup.delay_ms = self.startup.delay_ms.clamp(20, 3_000);
        self.quick_terminal.height = sanitize_f32(self.quick_terminal.height, 0.4, 0.15, 0.95);
        self.scrollback = self.scrollback.min(500_000);
        if self.shell.trim().is_empty() {
            self.shell = Config::default().shell;
        }
    }
}

/// Load config from `path`. On parse error, returns `(Config::default(), Some(error))` so Delphin
/// never crashes on a typo in `config.toml` and can show an error toast instead.
pub fn load_config(path: &Path) -> (Config, Option<String>) {
    let raw = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Config::default(), None),
        Err(e) => {
            return (
                Config::default(),
                Some(format!("Failed to read config: {e}")),
            );
        }
    };
    parse_config_str(&raw)
}

pub fn parse_config_str(raw: &str) -> (Config, Option<String>) {
    match toml::from_str::<Config>(raw) {
        Ok(mut cfg) => {
            cfg.sanitize();
            (cfg, None)
        }
        Err(e) => (Config::default(), Some(format!("Invalid config.toml: {e}"))),
    }
}
