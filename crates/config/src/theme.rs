//! Bundled and user-defined TOML color themes.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const CATPPUCCIN_MOCHA: &str = include_str!("../../../assets/themes/catppuccin-mocha.toml");
const CATPPUCCIN_LATTE: &str = include_str!("../../../assets/themes/catppuccin-latte.toml");
const TOKYO_NIGHT: &str = include_str!("../../../assets/themes/tokyo-night.toml");
const TOKYO_NIGHT_DAY: &str = include_str!("../../../assets/themes/tokyo-night-day.toml");
const GRUVBOX_DARK: &str = include_str!("../../../assets/themes/gruvbox-dark.toml");
const GRUVBOX_LIGHT: &str = include_str!("../../../assets/themes/gruvbox-light.toml");
const ROSE_PINE: &str = include_str!("../../../assets/themes/rose-pine.toml");
const ROSE_PINE_DAWN: &str = include_str!("../../../assets/themes/rose-pine-dawn.toml");
const SOLARIZED_DARK: &str = include_str!("../../../assets/themes/solarized-dark.toml");
const SOLARIZED_LIGHT: &str = include_str!("../../../assets/themes/solarized-light.toml");
const ONE_DARK: &str = include_str!("../../../assets/themes/one-dark.toml");
const ONE_LIGHT: &str = include_str!("../../../assets/themes/one-light.toml");
const NORD: &str = include_str!("../../../assets/themes/nord.toml");
const NORD_LIGHT: &str = include_str!("../../../assets/themes/nord-light.toml");
const DRACULA: &str = include_str!("../../../assets/themes/dracula.toml");
const DRACULA_LIGHT: &str = include_str!("../../../assets/themes/dracula-light.toml");

pub const BUNDLED_THEMES: &[(&str, &str)] = &[
    ("catppuccin-mocha", CATPPUCCIN_MOCHA),
    ("catppuccin-latte", CATPPUCCIN_LATTE),
    ("tokyo-night", TOKYO_NIGHT),
    ("tokyo-night-day", TOKYO_NIGHT_DAY),
    ("gruvbox-dark", GRUVBOX_DARK),
    ("gruvbox-light", GRUVBOX_LIGHT),
    ("rose-pine", ROSE_PINE),
    ("rose-pine-dawn", ROSE_PINE_DAWN),
    ("solarized-dark", SOLARIZED_DARK),
    ("solarized-light", SOLARIZED_LIGHT),
    ("one-dark", ONE_DARK),
    ("one-light", ONE_LIGHT),
    ("nord", NORD),
    ("nord-light", NORD_LIGHT),
    ("dracula", DRACULA),
    ("dracula-light", DRACULA_LIGHT),
];

/// Paired `(display_name, dark_id, light_id)` for bundled theme families.
pub const THEME_FAMILIES: &[(&str, &str, &str)] = &[
    ("Catppuccin", "catppuccin-mocha", "catppuccin-latte"),
    ("Tokyo Night", "tokyo-night", "tokyo-night-day"),
    ("Gruvbox", "gruvbox-dark", "gruvbox-light"),
    ("Rosé Pine", "rose-pine", "rose-pine-dawn"),
    ("Solarized", "solarized-dark", "solarized-light"),
    ("One", "one-dark", "one-light"),
    ("Nord", "nord", "nord-light"),
    ("Dracula", "dracula", "dracula-light"),
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Theme {
    pub name: String,
    pub foreground: String,
    pub background: String,
    pub cursor: String,
    pub selection: String,
    pub ansi: [String; 16],
}

impl Default for Theme {
    fn default() -> Self {
        toml::from_str(CATPPUCCIN_MOCHA).expect("bundled catppuccin-mocha theme must be valid TOML")
    }
}

/// Resolve a theme by bundled name, `~/.config/delphin/themes/<name>.toml`, or explicit path.
pub fn load_theme(name_or_path: &str, config_dir: &Path) -> Result<Theme, String> {
    if let Some((_, raw)) = BUNDLED_THEMES.iter().find(|(k, _)| *k == name_or_path) {
        return toml::from_str(raw).map_err(|e| format!("invalid bundled theme {name_or_path}: {e}"));
    }

    let candidate = if name_or_path.contains('/') || name_or_path.ends_with(".toml") {
        expand_tilde(name_or_path)
    } else {
        config_dir.join("themes").join(format!("{name_or_path}.toml"))
    };

    let raw = std::fs::read_to_string(&candidate)
        .map_err(|e| format!("could not read theme {}: {e}", candidate.display()))?;
    toml::from_str(&raw).map_err(|e| format!("invalid theme {}: {e}", candidate.display()))
}

pub fn custom_theme_names(config_dir: &Path) -> Vec<String> {
    let mut names = Vec::new();
    if let Ok(entries) = std::fs::read_dir(config_dir.join("themes")) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|s| s.to_str()) == Some("toml")
                && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
            {
                names.push(stem.to_string());
            }
        }
    }
    names.sort();
    names
}

/// Create a starter custom theme in `~/.config/delphin/themes/<name>.toml` if it doesn't exist yet.
pub fn create_starter_custom_theme(config_dir: &Path, name: &str) -> Result<PathBuf, String> {
    let themes_dir = config_dir.join("themes");
    std::fs::create_dir_all(&themes_dir).map_err(|e| format!("create themes dir: {e}"))?;
    let path = themes_dir.join(format!("{name}.toml"));
    if !path.exists() {
        let t = Theme {
            name: format!("Custom ({name})"),
            ..Theme::default()
        };
        let toml_str = toml::to_string_pretty(&t).map_err(|e| format!("serialize theme: {e}"))?;
        std::fs::write(&path, toml_str).map_err(|e| format!("write theme: {e}"))?;
    }
    Ok(path)
}

pub fn available_theme_names(config_dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = BUNDLED_THEMES.iter().map(|(k, _)| (*k).to_string()).collect();
    if let Ok(entries) = std::fs::read_dir(config_dir.join("themes")) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|s| s.to_str()) == Some("toml")
                && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
                && !names.iter().any(|n| n == stem)
            {
                names.push(stem.to_string());
            }
        }
    }
    names
}

fn expand_tilde(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/")
        && let Ok(home) = std::env::var("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(path)
}
