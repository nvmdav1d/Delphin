//! Fuzzy Shell History parser supporting zsh, fish, and bash history files off the UI thread.

use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub command: String,
    pub timestamp: Option<u64>,
    pub count: u32,
}

fn parse_zsh_history(bytes: &[u8], out: &mut Vec<(String, Option<u64>)>) {
    let raw = String::from_utf8_lossy(bytes);
    let mut current_cmd = String::new();
    let mut current_ts: Option<u64> = None;

    for line in raw.lines() {
        if !current_cmd.is_empty() {
            current_cmd.push('\n');
            if let Some(stripped) = line.strip_suffix('\\') {
                current_cmd.push_str(stripped);
            } else {
                current_cmd.push_str(line);
                out.push((std::mem::take(&mut current_cmd), current_ts.take()));
            }
            continue;
        }

        let (ts, body) = if let Some(rest) = line.strip_prefix(": ") {
            if let Some((meta, cmd)) = rest.split_once(';') {
                let ts = meta
                    .split(':')
                    .next()
                    .and_then(|s| s.trim().parse::<u64>().ok());
                (ts, cmd)
            } else {
                (None, line)
            }
        } else {
            (None, line)
        };

        if let Some(stripped) = body.strip_suffix('\\') {
            current_ts = ts;
            current_cmd.push_str(stripped);
        } else if !body.trim().is_empty() {
            out.push((body.to_string(), ts));
        }
    }

    if !current_cmd.trim().is_empty() {
        out.push((current_cmd, current_ts));
    }
}

fn unescape_fish_cmd(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn parse_fish_history(bytes: &[u8], out: &mut Vec<(String, Option<u64>)>) {
    let raw = String::from_utf8_lossy(bytes);
    let mut pending_cmd: Option<String> = None;
    let mut pending_ts: Option<u64> = None;

    for line in raw.lines() {
        if let Some(cmd) = line.strip_prefix("- cmd: ") {
            if let Some(prev) = pending_cmd.take() {
                out.push((prev, pending_ts.take()));
            }
            pending_cmd = Some(unescape_fish_cmd(cmd));
            pending_ts = None;
        } else if let Some(when) = line.trim_start().strip_prefix("when: ") {
            pending_ts = when.trim().parse::<u64>().ok();
        }
    }
    if let Some(prev) = pending_cmd {
        out.push((prev, pending_ts));
    }
}

fn parse_bash_history(bytes: &[u8], out: &mut Vec<(String, Option<u64>)>) {
    let raw = String::from_utf8_lossy(bytes);
    let mut pending_ts: Option<u64> = None;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('#')
            && let Ok(ts) = rest.trim().parse::<u64>()
        {
            pending_ts = Some(ts);
            continue;
        }
        out.push((trimmed.to_string(), pending_ts.take()));
    }
}

/// Load, deduplicate, and rank shell history across fish, zsh, and bash.
pub fn load_shell_history(home: &Path, limit: usize) -> Vec<HistoryEntry> {
    let mut raw_entries: Vec<(String, Option<u64>)> = Vec::new();

    if let Ok(bytes) = std::fs::read(home.join(".local/share/fish/fish_history")) {
        parse_fish_history(&bytes, &mut raw_entries);
    }
    if let Ok(bytes) = std::fs::read(home.join(".zsh_history")) {
        parse_zsh_history(&bytes, &mut raw_entries);
    }
    if let Ok(bytes) = std::fs::read(home.join(".bash_history")) {
        parse_bash_history(&bytes, &mut raw_entries);
    }

    let mut dedup: HashMap<String, (usize, Option<u64>, u32)> = HashMap::new();
    for (idx, (cmd, ts)) in raw_entries.into_iter().enumerate() {
        let trimmed = cmd.trim();
        if trimmed.len() < 2 || trimmed.len() > 2_000 {
            continue;
        }
        let key = trimmed.to_string();
        dedup
            .entry(key)
            .and_modify(|(last_idx, last_ts, count)| {
                *last_idx = idx;
                *count = count.saturating_add(1);
                if let Some(t) = ts {
                    *last_ts = Some(last_ts.map_or(t, |prev| prev.max(t)));
                }
            })
            .or_insert((idx, ts, 1));
    }

    let mut entries: Vec<(usize, HistoryEntry)> = dedup
        .into_iter()
        .map(|(command, (last_idx, timestamp, count))| {
            (
                last_idx,
                HistoryEntry {
                    command,
                    timestamp,
                    count,
                },
            )
        })
        .collect();

    entries.sort_by(|(idx_a, a), (idx_b, b)| {
        b.timestamp
            .cmp(&a.timestamp)
            .then_with(|| idx_b.cmp(idx_a))
            .then_with(|| b.count.cmp(&a.count))
    });

    entries.into_iter().take(limit).map(|(_, e)| e).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_dedups_zsh_fish_and_bash_history() {
        let base = std::env::temp_dir().join(format!(
            "delphin-hist-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(base.join(".local/share/fish")).unwrap();
        std::fs::write(
            base.join(".zsh_history"),
            b": 1700000100:0;cargo test --workspace\n: 1700000200:0;git status\n",
        )
        .unwrap();
        std::fs::write(
            base.join(".local/share/fish/fish_history"),
            b"- cmd: git status\n  when: 1700000300\n- cmd: fastfetch\n  when: 1700000400\n",
        )
        .unwrap();
        std::fs::write(base.join(".bash_history"), b"#1700000050\nls -la\n").unwrap();

        let entries = load_shell_history(&base, 50);
        assert_eq!(entries[0].command, "fastfetch");
        assert_eq!(entries[1].command, "git status");
        assert_eq!(entries[1].count, 2);
        assert_eq!(entries[2].command, "cargo test --workspace");
        assert_eq!(entries[3].command, "ls -la");

        let _ = std::fs::remove_dir_all(&base);
    }
}
