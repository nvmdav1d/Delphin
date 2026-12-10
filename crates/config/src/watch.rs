//! Hot-reload file watcher for `~/.config/delphin/config.toml`.

use std::path::PathBuf;

use anyhow::Result;
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};

pub struct ConfigWatcher {
    _watcher: RecommendedWatcher,
    pub rx: smol::channel::Receiver<()>,
}

impl ConfigWatcher {
    pub fn watch(config_dir: PathBuf) -> Result<Self> {
        let _ = std::fs::create_dir_all(&config_dir);
        let (tx, rx) = smol::channel::bounded(4);
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            if let Ok(ev) = res
                && (ev.kind.is_modify() || ev.kind.is_create() || ev.kind.is_remove())
                && ev.paths.iter().any(|p| {
                    p.file_name().and_then(|n| n.to_str()) == Some("config.toml")
                        || (p.components().any(|c| c.as_os_str() == "themes")
                            && p.extension().and_then(|e| e.to_str()) == Some("toml"))
                })
            {
                let _ = tx.try_send(());
            }
        })?;
        watcher.watch(&config_dir, RecursiveMode::Recursive)?;
        Ok(Self {
            _watcher: watcher,
            rx,
        })
    }
}
