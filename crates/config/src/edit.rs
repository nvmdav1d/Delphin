//! Comment-preserving TOML config editing via `toml_edit`.

use std::io::ErrorKind;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result};
use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Table, Value, value};

use crate::schema::{KeybindConfig, WidgetConfig, WidgetDisplayMode};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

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
    for (idx, &key) in parents.iter().enumerate() {
        if !table.contains_key(key) {
            table.insert(key, Item::Table(Table::new()));
        }
        // Handle inline tables like `font = { family = "...", size = 14 }`, including nested paths.
        if let Some(inline) = table.get_mut(key).and_then(Item::as_inline_table_mut) {
            set_inline_value(inline, &parents[idx + 1..], last, new_val)?;
            return Ok(doc.to_string());
        }
        table = table
            .get_mut(key)
            .and_then(Item::as_table_mut)
            .with_context(|| format!("key '{key}' is not a table"))?;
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

fn set_inline_value(
    mut inline: &mut InlineTable,
    rest_parents: &[&str],
    last: &str,
    new_val: Value,
) -> Result<()> {
    for &key in rest_parents {
        if !inline.contains_key(key) {
            inline.insert(key, Value::InlineTable(InlineTable::new()));
        }
        inline = inline
            .get_mut(key)
            .and_then(Value::as_inline_table_mut)
            .with_context(|| format!("key '{key}' is not an inline table"))?;
    }
    if let Some(existing) = inline.get_mut(last) {
        let decor = existing.decor().clone();
        let mut replacement = new_val;
        *replacement.decor_mut() = decor;
        *existing = replacement;
    } else {
        inline.insert(last, new_val);
    }
    Ok(())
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
    for (idx, &key) in parents.iter().enumerate() {
        if let Some(inline) = table.get_mut(key).and_then(Item::as_inline_table_mut) {
            remove_inline_value(inline, &parents[idx + 1..], last);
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

fn remove_inline_value(mut inline: &mut InlineTable, rest_parents: &[&str], last: &str) {
    for &key in rest_parents {
        let Some(next) = inline.get_mut(key).and_then(Value::as_inline_table_mut) else {
            return;
        };
        inline = next;
    }
    inline.remove(last);
}

fn read_config_or_empty(config_path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(config_path) {
        Ok(s) => Ok(Some(s)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).context("reading config.toml"),
    }
}

fn write_config_atomic(config_path: &Path, content: &str) -> Result<()> {
    let parent = config_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).context("creating config directory")?;

    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = config_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.toml");
    let tmp_path = parent.join(format!(".{file_name}.tmp.{}.{seq}", std::process::id()));

    if let Err(e) = std::fs::write(&tmp_path, content) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e).context("writing temporary config.toml");
    }
    if let Err(e) = std::fs::rename(&tmp_path, config_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e).context("replacing config.toml");
    }
    Ok(())
}

/// Remove a dotted key path from `config_path` if present.
pub fn remove_config_key(config_path: &Path, path: &[&str]) -> Result<()> {
    let Some(raw) = read_config_or_empty(config_path)? else {
        return Ok(());
    };
    let updated = remove_toml_value(&raw, path)?;
    if updated != raw {
        write_config_atomic(config_path, &updated)?;
    }
    Ok(())
}

/// Read `config_path` (creating parent dirs if needed), apply `path = new_val`, and write back.
pub fn update_config_file(config_path: &Path, path: &[&str], new_val: Value) -> Result<()> {
    let raw = read_config_or_empty(config_path)?.unwrap_or_default();
    let updated = set_toml_value(&raw, path, new_val)?;
    write_config_atomic(config_path, &updated)
}

/// Replace the `[[widget]]` array in `config.toml` while preserving all other keys & comments.
pub fn save_widgets_to_config(config_path: &Path, widgets: &[WidgetConfig]) -> Result<()> {
    let raw = read_config_or_empty(config_path)?.unwrap_or_default();
    let mut doc: DocumentMut = raw
        .parse()
        .context("failed to parse existing config.toml with toml_edit")?;

    if widgets.is_empty() {
        // Explicit empty array overrides `#[serde(default = "default_widgets")]` on reload.
        doc.insert("widget", Item::Value(Value::Array(Array::new())));
    } else {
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
            let interval = w.interval_secs.min(i64::MAX as u64) as i64;
            t.insert("interval_secs", value(interval));
            t.insert("location", value(w.location.as_str()));
            if w.display_mode != WidgetDisplayMode::Card {
                t.insert("display_mode", value(w.display_mode.as_str()));
            }
            if let Some(ref color) = w.color {
                t.insert("color", value(color.as_str()));
            }
            t.insert("enabled", value(w.enabled));
            arr.push(t);
        }
        doc.insert("widget", Item::ArrayOfTables(arr));
    }

    write_config_atomic(config_path, &doc.to_string())
}

/// Replace the `[[keybind]]` array in `config.toml` while preserving all other keys & comments.
pub fn save_keybinds_to_config(config_path: &Path, keybinds: &[KeybindConfig]) -> Result<()> {
    let raw = read_config_or_empty(config_path)?.unwrap_or_default();
    let mut doc: DocumentMut = raw
        .parse()
        .context("failed to parse existing config.toml with toml_edit")?;

    if keybinds.is_empty() {
        doc.remove("keybind");
    } else {
        let mut arr = ArrayOfTables::new();
        for kb in keybinds {
            let mut t = Table::new();
            t.insert("keys", value(kb.keys.as_str()));
            t.insert("action", value(kb.action.as_str()));
            arr.push(t);
        }
        doc.insert("keybind", Item::ArrayOfTables(arr));
    }

    write_config_atomic(config_path, &doc.to_string())
}
