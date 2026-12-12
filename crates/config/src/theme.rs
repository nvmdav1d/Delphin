//! Bundled and user-defined TOML color themes.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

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

/// Semantic UI palette colors derived from a theme's ANSI slots (`ansi[1..=5]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeSemanticColors {
    pub success: String,
    pub warning: String,
    pub danger: String,
    pub info: String,
    pub accent: String,
}

impl Theme {
    /// Returns `true` when the theme background has a light relative luminance (`> 0.5`).
    pub fn is_light(&self) -> bool {
        parse_rgb_hex(&self.background)
            .map(|(r, g, b)| {
                let lum = (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0;
                lum > 0.5
            })
            .unwrap_or(false)
    }

    /// Derive semantic status colors (`success`, `warning`, `danger`, `info`, `accent`)
    /// from the theme's ANSI palette slots so UI chrome adapts across light and dark themes.
    pub fn semantic_colors(&self) -> ThemeSemanticColors {
        ThemeSemanticColors {
            success: self.ansi[2].clone(),
            warning: self.ansi[3].clone(),
            danger: self.ansi[1].clone(),
            info: self.ansi[4].clone(),
            accent: self.ansi[5].clone(),
        }
    }
}

fn parse_rgb_hex(s: &str) -> Option<(u8, u8, u8)> {
    let hex = s.trim().strip_prefix('#').unwrap_or(s.trim());
    if hex.len() >= 6 && hex.is_ascii() {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        Some((r, g, b))
    } else {
        None
    }
}

impl Default for Theme {
    fn default() -> Self {
        toml::from_str(CATPPUCCIN_MOCHA).expect("bundled catppuccin-mocha theme must be valid TOML")
    }
}

static BUNDLED_CACHE: OnceLock<HashMap<&'static str, Theme>> = OnceLock::new();

fn bundled_theme_map() -> &'static HashMap<&'static str, Theme> {
    BUNDLED_CACHE.get_or_init(|| {
        let mut map = HashMap::with_capacity(BUNDLED_THEMES.len());
        for &(id, raw) in BUNDLED_THEMES {
            if let Ok(theme) = toml::from_str::<Theme>(raw) {
                map.insert(id, theme);
            }
        }
        map
    })
}

/// Resolve a theme by bundled name, `~/.config/delphin/themes/<name>.toml`, or explicit path.
pub fn load_theme(name_or_path: &str, config_dir: &Path) -> Result<Theme, String> {
    if let Some(theme) = bundled_theme_map().get(name_or_path) {
        return Ok(theme.clone());
    }

    let candidate = if name_or_path.contains('/') || name_or_path.ends_with(".toml") {
        expand_tilde(name_or_path)
    } else {
        config_dir
            .join("themes")
            .join(format!("{name_or_path}.toml"))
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

/// Create a starter custom theme in `~/.config/delphin/themes/<name>.toml`.
/// Uses collision-safe naming (`<name>.toml`, `<name>-2.toml`, `<name>-3.toml`, ...) if the
/// target file already exists.
pub fn create_starter_custom_theme(config_dir: &Path, name: &str) -> Result<PathBuf, String> {
    use std::io::{ErrorKind, Write};

    let clean = name.trim().strip_suffix(".toml").unwrap_or(name.trim());
    if clean.is_empty()
        || clean == "."
        || clean == ".."
        || clean.contains(['/', '\\', '\0'])
        || clean.contains("..")
    {
        return Err(format!("invalid theme name: {name}"));
    }
    let themes_dir = config_dir.join("themes");
    std::fs::create_dir_all(&themes_dir).map_err(|e| format!("create themes dir: {e}"))?;

    for idx in 1..=1000u32 {
        let stem = if idx == 1 {
            clean.to_string()
        } else {
            format!("{clean}-{idx}")
        };
        let path = themes_dir.join(format!("{stem}.toml"));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                let t = Theme {
                    name: format!("Custom ({stem})"),
                    ..Theme::default()
                };
                let toml_str =
                    toml::to_string_pretty(&t).map_err(|e| format!("serialize theme: {e}"))?;
                file.write_all(toml_str.as_bytes())
                    .map_err(|e| format!("write theme: {e}"))?;
                return Ok(path);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("create theme: {e}")),
        }
    }
    Err("too many custom theme files".to_string())
}

pub fn available_theme_names(config_dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = BUNDLED_THEMES
        .iter()
        .map(|(k, _)| (*k).to_string())
        .collect();
    for custom in custom_theme_names(config_dir) {
        if !names.iter().any(|n| n == &custom) {
            names.push(custom);
        }
    }
    names
}

fn expand_tilde(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/")
        && let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(path)
}
