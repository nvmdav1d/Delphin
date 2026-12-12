//! Saved Workspace Layouts & Profiles persisted in `~/.config/delphin/layouts.json`.

use std::path::{Path, PathBuf};

use delphin_config::default_config_dir;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SavedLayout {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub tabs: Vec<LayoutTab>,
    #[serde(default)]
    pub created_at_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LayoutTab {
    #[serde(default)]
    pub title: Option<String>,
    pub root: LayoutPaneNode,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LayoutPaneNode {
    Leaf {
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        command: Option<String>,
    },
    Split {
        vertical: bool,
        ratio: f32,
        first: Box<LayoutPaneNode>,
        second: Box<LayoutPaneNode>,
    },
}

impl LayoutPaneNode {
    pub fn pane_count(&self) -> usize {
        match self {
            Self::Leaf { .. } => 1,
            Self::Split { first, second, .. } => first.pane_count() + second.pane_count(),
        }
    }
}

impl SavedLayout {
    pub fn total_panes(&self) -> usize {
        self.tabs.iter().map(|t| t.root.pane_count()).sum()
    }

    pub fn summary(&self) -> String {
        let tabs = self.tabs.len();
        let panes = self.total_panes();
        let tab_word = if tabs == 1 { "tab" } else { "tabs" };
        let pane_word = if panes == 1 { "pane" } else { "panes" };
        if self.description.trim().is_empty() {
            format!("{tabs} {tab_word} · {panes} {pane_word}")
        } else {
            format!(
                "{} · {tabs} {tab_word}, {panes} {pane_word}",
                self.description.trim()
            )
        }
    }
}

pub fn layouts_file_path() -> PathBuf {
    default_config_dir().join("layouts.json")
}

pub fn load_layouts() -> Vec<SavedLayout> {
    load_layouts_from(&layouts_file_path())
}

pub fn load_layouts_from(path: &Path) -> Vec<SavedLayout> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<SavedLayout>>(&raw).unwrap_or_default()
}

pub fn save_layouts(layouts: &[SavedLayout]) -> Result<(), String> {
    save_layouts_to(&layouts_file_path(), layouts)
}

pub fn save_layouts_to(path: &Path, layouts: &[SavedLayout]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(layouts).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    Ok(())
}

/// Starter templates a user can launch directly or customize.
pub fn builtin_layout_templates(base_cwd: Option<String>) -> Vec<SavedLayout> {
    vec![
        SavedLayout {
            id: "template-dev-agent".to_string(),
            name: "Dev + Coding Agent".to_string(),
            description: "60/40 split: shell on left, agent workspace on right".to_string(),
            tabs: vec![LayoutTab {
                title: Some("Dev + Agent".to_string()),
                root: LayoutPaneNode::Split {
                    vertical: true,
                    ratio: 0.58,
                    first: Box::new(LayoutPaneNode::Leaf {
                        cwd: base_cwd.clone(),
                        command: None,
                    }),
                    second: Box::new(LayoutPaneNode::Leaf {
                        cwd: base_cwd.clone(),
                        command: None,
                    }),
                },
            }],
            created_at_unix: 0,
        },
        SavedLayout {
            id: "template-fullstack".to_string(),
            name: "3-Pane Fullstack".to_string(),
            description: "Main editor/shell left, server & tests stacked right".to_string(),
            tabs: vec![LayoutTab {
                title: Some("Fullstack".to_string()),
                root: LayoutPaneNode::Split {
                    vertical: true,
                    ratio: 0.55,
                    first: Box::new(LayoutPaneNode::Leaf {
                        cwd: base_cwd.clone(),
                        command: None,
                    }),
                    second: Box::new(LayoutPaneNode::Split {
                        vertical: false,
                        ratio: 0.5,
                        first: Box::new(LayoutPaneNode::Leaf {
                            cwd: base_cwd.clone(),
                            command: None,
                        }),
                        second: Box::new(LayoutPaneNode::Leaf {
                            cwd: base_cwd,
                            command: None,
                        }),
                    }),
                },
            }],
            created_at_unix: 0,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_saved_layouts_to_disk() {
        let dir = std::env::temp_dir().join(format!(
            "delphin-layouts-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = dir.join("layouts.json");
        let layouts = builtin_layout_templates(Some("/tmp".to_string()));
        save_layouts_to(&path, &layouts).unwrap();
        let loaded = load_layouts_from(&path);
        assert_eq!(loaded, layouts);
        assert_eq!(loaded[0].total_panes(), 2);
        assert_eq!(loaded[1].total_panes(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
