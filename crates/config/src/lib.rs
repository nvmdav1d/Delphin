pub mod edit;
pub mod schema;
pub mod theme;
pub mod watch;

pub use edit::{
    remove_config_key, remove_toml_value, save_keybinds_to_config, save_widgets_to_config,
    set_toml_value, update_config_file,
};
pub use toml_edit::Value as TomlValue;
pub use schema::{
    AgentsConfig, AppearanceMode, BadgeMode, BarPosition, Config, CursorConfig, CursorStyle,
    FontConfig, HooksConsent, KeybindConfig, OptionAsMetaConfig, QuickTerminalConfig,
    SidebarPosition, SnippetConfig, TabBarStyle, TriggerConfig, WidgetConfig, WidgetDisplayMode,
    WidgetKind, WidgetLocation, WindowConfig, default_config_dir, default_config_path,
    default_widgets, load_config, parse_config_str,
};
pub use theme::{
    BUNDLED_THEMES, THEME_FAMILIES, Theme, available_theme_names, create_starter_custom_theme,
    custom_theme_names, load_theme,
};
pub use watch::ConfigWatcher;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_defaults_and_falls_back_on_invalid_toml() {
        let (cfg, err) = parse_config_str("");
        assert!(err.is_none());
        assert_eq!(cfg.theme, "catppuccin-mocha");
        assert_eq!(cfg.scrollback, 4_000);

        let (cfg, err) = parse_config_str("not = [valid toml");
        assert!(err.is_some());
        assert_eq!(cfg.theme, "catppuccin-mocha");
    }

    #[test]
    fn toml_edit_preserves_comments_and_inline_tables() {
        let raw = "# My Delphin config\ntheme = \"catppuccin-mocha\" # dark\nfont = { family = \"JetBrains Mono\", size = 14 }\n";
        let updated = set_toml_value(raw, &["theme"], "tokyo-night".into()).unwrap();
        let updated = set_toml_value(&updated, &["font", "size"], 16i64.into()).unwrap();
        assert!(updated.contains("# My Delphin config"));
        assert!(updated.contains("tokyo-night"));
        assert!(updated.contains("16"));
        let (cfg, err) = parse_config_str(&updated);
        assert!(err.is_none(), "{err:?}");
        assert_eq!(cfg.theme, "tokyo-night");
        assert_eq!(cfg.font.size, 16.0);
    }

    #[test]
    fn bundled_themes_all_parse() {
        let dir = std::path::Path::new("/nonexistent");
        for (name, _) in BUNDLED_THEMES {
            let t = load_theme(name, dir).expect("bundled theme should parse");
            assert_eq!(t.ansi.len(), 16);
        }
    }
}
