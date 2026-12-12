pub mod edit;
pub mod schema;
pub mod theme;
pub mod watch;

pub use edit::{
    remove_config_key, remove_toml_value, save_keybinds_to_config, save_widgets_to_config,
    set_toml_value, update_config_file,
};
pub use schema::{
    AgentsConfig, AppearanceMode, BadgeMode, BarPosition, Config, CursorConfig, CursorStyle,
    FontConfig, HooksConsent, KeybindConfig, LayoutPreset, OptionAsMetaConfig, QuickTerminalConfig,
    SidebarPosition, SnippetConfig, StartupConfig, TabBarStyle, TabCloseMode, TriggerConfig,
    WidgetConfig, WidgetDisplayMode, WidgetKind, WidgetLocation, WindowConfig, default_config_dir,
    default_config_path, default_widgets, load_config, parse_config_str, resolve_startup_command,
    set_config_dir_override,
};
pub use theme::{
    BUNDLED_THEMES, THEME_FAMILIES, Theme, ThemeSemanticColors, available_theme_names,
    create_starter_custom_theme, custom_theme_names, load_theme,
};
pub use toml_edit::Value as TomlValue;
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

    #[test]
    fn nested_inline_tables_and_empty_widgets_persist() {
        let raw = "outer = { inner = { val = 1, drop_me = 2 } }\n";
        let updated = set_toml_value(raw, &["outer", "inner", "val"], 42i64.into()).unwrap();
        let updated = remove_toml_value(&updated, &["outer", "inner", "drop_me"]).unwrap();
        assert!(updated.contains("val = 42"));
        assert!(!updated.contains("drop_me"));

        let tmp = std::env::temp_dir().join(format!(
            "delphin-cfg-test-{}.toml",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        save_widgets_to_config(&tmp, &[]).unwrap();
        let (cfg, err) = load_config(&tmp);
        assert!(err.is_none(), "{err:?}");
        assert!(cfg.widget.is_empty());
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn sanitizes_nan_and_extreme_config_values() {
        let (cfg, err) = parse_config_str(
            "scrollback = 99999999\n[font]\nsize = nan\nline_height = 0.0\n[window]\nopacity = -5.0\n",
        );
        assert!(err.is_none(), "{err:?}");
        assert_eq!(cfg.scrollback, 500_000);
        assert_eq!(cfg.font.size, 14.0);
        assert_eq!(cfg.font.line_height, 0.8);
        assert_eq!(cfg.window.opacity, 0.1);
    }

    #[test]
    fn theme_light_detection_semantics_and_collision_safe_custom_creation() {
        let dir = std::env::temp_dir().join(format!(
            "delphin-theme-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mocha = load_theme("catppuccin-mocha", &dir).unwrap();
        let latte = load_theme("catppuccin-latte", &dir).unwrap();
        assert!(!mocha.is_light());
        assert!(latte.is_light());
        let sem = mocha.semantic_colors();
        assert_eq!(sem.danger, mocha.ansi[1]);
        assert_eq!(sem.success, mocha.ansi[2]);

        let p1 = create_starter_custom_theme(&dir, "custom").unwrap();
        let p2 = create_starter_custom_theme(&dir, "custom").unwrap();
        assert_eq!(p1.file_name().unwrap(), "custom.toml");
        assert_eq!(p2.file_name().unwrap(), "custom-2.toml");
        assert!(create_starter_custom_theme(&dir, "../escape").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_dir_override_updates_default_config_paths() {
        let custom = std::path::PathBuf::from("/tmp/delphin-dev-override-test");
        set_config_dir_override(custom.clone());
        assert_eq!(default_config_dir(), custom);
        assert_eq!(default_config_path(), custom.join("config.toml"));
    }

    #[test]
    fn parses_startup_and_layout_customization_config() {
        let raw = r#"
[startup]
enabled = true
on_app_open = "fastfetch"
on_new_window = "clear && fastfetch"
on_new_tab = "git status -sb"
run_on_split = true
delay_ms = 200

[window]
layout_preset = "minimal"
hide_tab_bar_when_single = true
tab_show_index = false
tab_show_close_button = "active"
pane_gap = 8.0
pane_corner_radius = 10.0
compact_chrome = true
"#;
        let (cfg, err) = parse_config_str(raw);
        assert!(err.is_none(), "{err:?}");
        assert!(cfg.startup.enabled);
        assert_eq!(cfg.startup.on_app_open.as_deref(), Some("fastfetch"));
        assert_eq!(
            cfg.startup.on_new_window.as_deref(),
            Some("clear && fastfetch")
        );
        assert_eq!(cfg.startup.on_new_tab.as_deref(), Some("git status -sb"));
        assert!(cfg.startup.run_on_split);
        assert_eq!(cfg.startup.delay_ms, 200);
        assert_eq!(cfg.window.layout_preset, LayoutPreset::Minimal);
        assert!(cfg.window.hide_tab_bar_when_single);
        assert!(!cfg.window.tab_show_index);
        assert_eq!(cfg.window.tab_show_close_button, TabCloseMode::Active);
        assert_eq!(cfg.window.pane_gap, 8.0);
        assert_eq!(cfg.window.pane_corner_radius, 10.0);
        assert!(cfg.window.compact_chrome);
        assert_eq!(
            resolve_startup_command("  fastfetch  ").as_deref(),
            Some("fastfetch")
        );
        assert_eq!(resolve_startup_command("   "), None);
    }
}
