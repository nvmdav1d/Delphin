//! Comment-preserving TOML config editing via `toml_edit`.

use std::path::Path;

use anyhow::{Context, Result};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, Value, value};

use crate::schema::{KeybindConfig, WidgetConfig};

/// Update a dotted key path (e.g. `["font", "size"]` or `["theme"]`) inside a TOML string
/// while preserving existing comments and formatting.
pub fn set_toml_value(raw: &str, path: &[&str], new_val: Value) -> Result<String> {
    let mut doc: DocumentMut = raw
        .parse()
        .context("failed to parse existing config.toml with toml_edit")?;

    let Some((last, parents)) = path.split_last() else {
        return Ok(doc.to_string());
    };

    let mut table = doc.as_table_mut();
    for &key in parents {
        if !table.contains_key(key) {
            table.insert(key, Item::Table(Table::new()));
        }
        // Handle inline tables like `font = { family = "...", size = 14 }`.
        if let Some(inline) = table.get_mut(key).and_then(|item| item.as_inline_table_mut()) {
            inline.insert(*last, new_val);
            return Ok(doc.to_string());
        }
        table = table
            .get_mut(key)
            .and_then(Item::as_table_mut)
            .context(format!("key '{key}' is not a table"))?;
    }

    if let Some(existing) = table.get_mut(last) {
        if let Some(val) = existing.as_value_mut() {
            let decor = val.decor().clone();
            let mut replacement = new_val;
            *replacement.decor_mut() = decor;
            *val = replacement;
            return Ok(doc.to_string());
        }
        *existing = value(new_val);
    } else {
        table.insert(last, value(new_val));
    }
    Ok(doc.to_string())
}

/// Remove a dotted key path (e.g. `["window", "background_image"]`) while preserving comments.
pub fn remove_toml_value(raw: &str, path: &[&str]) -> Result<String> {
    let mut doc: DocumentMut = raw
        .parse()
        .context("failed to parse existing config.toml with toml_edit")?;

    let Some((last, parents)) = path.split_last() else {
        return Ok(doc.to_string());
    };

    let mut table = doc.as_table_mut();
    for &key in parents {
        if let Some(inline) = table.get_mut(key).and_then(|item| item.as_inline_table_mut()) {
            inline.remove(last);
            return Ok(doc.to_string());
        }
        let Some(next) = table.get_mut(key).and_then(Item::as_table_mut) else {
            return Ok(doc.to_string());
        };
        table = next;
    }
    table.remove(last);
    Ok(doc.to_string())
}

/// Remove a dotted key path from `config_path` if present.
pub fn remove_config_key(config_path: &Path, path: &[&str]) -> Result<()> {
    let raw = match std::fs::read_to_string(config_path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e).context("reading config.toml"),
    };
    let updated = remove_toml_value(&raw, path)?;
    std::fs::write(config_path, updated).context("writing config.toml")?;
    Ok(())
}

/// Read `config_path` (creating parent dirs if needed), apply `path = new_val`, and write back.
pub fn update_config_file(config_path: &Path, path: &[&str], new_val: Value) -> Result<()> {
    let raw = match std::fs::read_to_string(config_path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).context("reading config.toml"),
    };
    let updated = set_toml_value(&raw, path, new_val)?;
    if let Some(parent) = config_path.parent() {
        std::fs::create_dir_all(parent).context("creating config directory")?;
    }
    std::fs::write(config_path, updated).context("writing config.toml")?;
    Ok(())
}

/// Replace the `[[widget]]` array in `config.toml` while preserving all other keys & comments.
pub fn save_widgets_to_config(config_path: &Path, widgets: &[WidgetConfig]) -> Result<()> {
    let raw = match std::fs::read_to_string(config_path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).context("reading config.toml"),
    };
    let mut doc: DocumentMut = raw
        .parse()
        .context("failed to parse existing config.toml with toml_edit")?;

    let mut arr = ArrayOfTables::new();
    for w in widgets {
        let mut t = Table::new();
        t.insert("id", value(w.id.as_str()));
        t.insert("kind", value(w.kind.as_str()));
        t.insert("label", value(w.label.as_str()));
        if let Some(ref icon) = w.icon
            && !icon.is_empty()
        {
            t.insert("icon", value(icon.as_str()));
        }
        if let Some(ref cmd) = w.command {
            t.insert("command", value(cmd.as_str()));
        }
        t.insert("interval_secs", value(w.interval_secs as i64));
        t.insert("location", value(w.location.as_str()));
        if w.display_mode != crate::schema::WidgetDisplayMode::Card {
            t.insert("display_mode", value(w.display_mode.as_str()));
        }
        if let Some(ref color) = w.color {
            t.insert("color", value(color.as_str()));
        }
        t.insert("enabled", value(w.enabled));
        arr.push(t);
    }
    doc.insert("widget", Item::ArrayOfTables(arr));

    if let Some(parent) = config_path.parent() {
        std::fs::create_dir_all(parent).context("creating config directory")?;
    }
    std::fs::write(config_path, doc.to_string()).context("writing config.toml")?;
    Ok(())
}

/// Replace the `[[keybind]]` array in `config.toml` while preserving all other keys & comments.
pub fn save_keybinds_to_config(config_path: &Path, keybinds: &[KeybindConfig]) -> Result<()> {
    let raw = match std::fs::read_to_string(config_path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).context("reading config.toml"),
    };
    let mut doc: DocumentMut = raw
        .parse()
        .context("failed to parse existing config.toml with toml_edit")?;

    let mut arr = ArrayOfTables::new();
    for kb in keybinds {
        let mut t = Table::new();
        t.insert("keys", value(kb.keys.as_str()));
        t.insert("action", value(kb.action.as_str()));
        arr.push(t);
    }
    doc.insert("keybind", Item::ArrayOfTables(arr));

    if let Some(parent) = config_path.parent() {
        std::fs::create_dir_all(parent).context("creating config directory")?;
    }
    std::fs::write(config_path, doc.to_string()).context("writing config.toml")?;
    Ok(())
}
