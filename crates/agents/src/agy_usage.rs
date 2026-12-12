//! Live token usage, context-window fill, cache hit rate, and rolling burn tracker
//! for Antigravity CLI (`agy`) by reading local `transcript.jsonl` logs incrementally.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use delphin_ipc::AgentKind;
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq)]
pub struct QuotaBucket {
    pub id: String,
    pub group_name: String,
    pub name: String,
    /// `"5h"` or `"weekly"`.
    pub window: String,
    /// Fraction of quota remaining (`0.0..=1.0`).
    pub remaining_fraction: f32,
    /// Unix timestamp (seconds) when this quota window resets, if active.
    pub reset_unix_secs: Option<u64>,
    pub description: Option<String>,
}

impl QuotaBucket {
    pub fn remaining_percent(&self) -> u32 {
        (self.remaining_fraction.clamp(0.0, 1.0) * 100.0).round() as u32
    }

    pub fn time_until_reset(&self, now_secs: u64) -> Option<String> {
        let reset = self.reset_unix_secs?;
        Some(format_reset_countdown(reset.saturating_sub(now_secs)))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuotaGroup {
    pub name: String,
    pub five_hour: Option<QuotaBucket>,
    pub weekly: Option<QuotaBucket>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgyQuotaSnapshot {
    pub groups: Vec<QuotaGroup>,
    pub fetched_unix_secs: u64,
    pub error: Option<String>,
}

impl AgyQuotaSnapshot {
    /// Pick the 5-hour quota bucket matching `model` (e.g. Claude/GPT vs Gemini),
    /// falling back to the group with the lowest remaining 5-hour quota.
    pub fn five_hour_for_model(&self, model: Option<&str>) -> Option<&QuotaBucket> {
        if let Some(m) = model {
            let lower = m.to_ascii_lowercase();
            let wants_3p = lower.contains("claude")
                || lower.contains("opus")
                || lower.contains("sonnet")
                || lower.contains("haiku")
                || lower.contains("gpt")
                || lower.contains("o3")
                || lower.contains("o4");
            let wants_gemini = lower.contains("gemini") || lower.contains("orchestrator");
            if wants_3p {
                if let Some(b) = self
                    .groups
                    .iter()
                    .find(|g| {
                        let n = g.name.to_ascii_lowercase();
                        n.contains("claude") || n.contains("gpt")
                    })
                    .and_then(|g| g.five_hour.as_ref())
                {
                    return Some(b);
                }
            } else if wants_gemini
                && let Some(b) = self
                    .groups
                    .iter()
                    .find(|g| g.name.to_ascii_lowercase().contains("gemini"))
                    .and_then(|g| g.five_hour.as_ref())
            {
                return Some(b);
            }
        }
        self.lowest_five_hour()
    }

    /// Return the 5-hour bucket with the smallest `remaining_fraction`.
    pub fn lowest_five_hour(&self) -> Option<&QuotaBucket> {
        self.groups
            .iter()
            .filter_map(|g| g.five_hour.as_ref())
            .min_by(|a, b| a.remaining_fraction.total_cmp(&b.remaining_fraction))
    }
}

/// Format remaining seconds until quota reset compactly (e.g. `5m`, `2h 14m`, `6d 19h`).
pub fn format_reset_countdown(secs: u64) -> String {
    if secs < 60 {
        return "<1m".to_string();
    }
    let total_mins = secs / 60;
    let days = total_mins / (24 * 60);
    let hours = (total_mins % (24 * 60)) / 60;
    let mins = total_mins % 60;
    if days > 0 {
        if hours > 0 {
            format!("{days}d {hours}h")
        } else {
            format!("{days}d")
        }
    } else if hours > 0 {
        if mins > 0 {
            format!("{hours}h {mins}m")
        } else {
            format!("{hours}h")
        }
    } else {
        format!("{mins}m")
    }
}

#[derive(Deserialize)]
struct AgyUsageEnvelope {
    #[serde(default)]
    command: Option<AgyUsageCommand>,
}

#[derive(Deserialize)]
struct AgyUsageCommand {
    #[serde(default)]
    data: Option<AgyUsageData>,
}

#[derive(Deserialize)]
struct AgyUsageData {
    #[serde(default)]
    groups: Vec<AgyUsageGroupRaw>,
}

#[derive(Deserialize)]
struct AgyUsageGroupRaw {
    #[serde(default)]
    name: String,
    #[serde(default)]
    buckets: Vec<AgyUsageBucketRaw>,
}

#[derive(Deserialize)]
struct AgyUsageBucketRaw {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    window: String,
    #[serde(default)]
    remaining_fraction: f32,
    #[serde(default)]
    reset_time: Option<String>,
}

/// Parse the JSON output from `agy usage --json`.
pub fn parse_agy_usage_json(raw: &str, now_secs: u64) -> Result<AgyQuotaSnapshot, String> {
    let trimmed = raw.trim();
    let env: AgyUsageEnvelope = if let Ok(parsed) =
        serde_json::from_str::<AgyUsageEnvelope>(trimmed)
        && parsed.command.is_some()
    {
        parsed
    } else if let Some(parsed) = trimmed
        .lines()
        .rev()
        .filter(|line| line.trim_start().starts_with('{'))
        .find_map(|line| {
            serde_json::from_str::<AgyUsageEnvelope>(line)
                .ok()
                .filter(|env| env.command.is_some())
        })
    {
        parsed
    } else if let Some(idx) = trimmed.find('{') {
        serde_json::from_str::<AgyUsageEnvelope>(&trimmed[idx..])
            .map_err(|e| format!("invalid agy usage JSON: {e}"))?
    } else {
        return Err("no JSON payload in agy usage output".to_string());
    };
    let raw_groups = env
        .command
        .and_then(|c| c.data)
        .map(|d| d.groups)
        .ok_or_else(|| "missing command.data.groups in agy usage JSON".to_string())?;

    let mut groups = Vec::with_capacity(raw_groups.len());
    for g in raw_groups {
        let mut five_hour = None;
        let mut weekly = None;
        for b in g.buckets {
            let bucket = QuotaBucket {
                id: b.id,
                group_name: g.name.clone(),
                name: b.name,
                window: b.window.clone(),
                remaining_fraction: b.remaining_fraction.clamp(0.0, 1.0),
                reset_unix_secs: b.reset_time.as_deref().and_then(parse_rfc3339_unix),
                description: b.description,
            };
            if b.window.eq_ignore_ascii_case("5h") {
                five_hour = Some(bucket);
            } else if b.window.eq_ignore_ascii_case("weekly") {
                weekly = Some(bucket);
            }
        }
        if five_hour.is_some() || weekly.is_some() {
            groups.push(QuotaGroup {
                name: g.name,
                five_hour,
                weekly,
            });
        }
    }

    Ok(AgyQuotaSnapshot {
        groups,
        fetched_unix_secs: now_secs,
        error: None,
    })
}

/// Locate the `agy` binary even when Delphin is launched from Finder/Dock with a minimal PATH.
pub fn find_agy_binary() -> Option<PathBuf> {
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join("agy");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let home = std::env::var("HOME").ok().map(PathBuf::from);
    let mut fallbacks: Vec<PathBuf> = vec![
        PathBuf::from("/opt/homebrew/bin/agy"),
        PathBuf::from("/usr/local/bin/agy"),
    ];
    if let Some(h) = home {
        fallbacks.insert(0, h.join(".local/bin/agy"));
        fallbacks.push(h.join(".antigravity/bin/agy"));
        fallbacks.push(h.join(".gemini/antigravity-cli/bin/agy"));
    }
    fallbacks.into_iter().find(|p| p.is_file())
}

/// Query live subscription quota via `agy usage --json` (blocking; call on a background thread).
pub fn fetch_agy_quota() -> Result<AgyQuotaSnapshot, String> {
    let bin = find_agy_binary().ok_or_else(|| "agy CLI not found".to_string())?;
    let output = Command::new(&bin)
        .args(["usage", "--json"])
        .output()
        .map_err(|e| format!("failed to run agy usage: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let msg = stderr.lines().last().unwrap_or("agy usage failed").trim();
        return Err(msg.to_string());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_agy_usage_json(&stdout, now_unix_secs())
}

#[derive(Debug, Clone, PartialEq)]
pub struct AgyConversationUsage {
    pub agent: AgentKind,
    pub conversation_id: String,
    /// First user prompt snippet for quick session resume pickers.
    pub title: String,
    pub model: String,
    /// Working directory of the session, if known.
    pub cwd: Option<String>,
    /// Current context window size from the latest turn (`input_tokens + cache_read_tokens`).
    pub context_tokens: u64,
    /// Estimated context window limit for `model`.
    pub context_limit: u64,
    /// Sum of uncached input tokens across all turns.
    pub total_input: u64,
    /// Sum of cache-read tokens across all turns.
    pub total_cache_read: u64,
    /// Sum of output tokens across all turns.
    pub total_output: u64,
    /// Total cost in USD if reported (e.g. Claude Code / OpenCode).
    pub cost_usd: Option<f64>,
    /// Number of model turns.
    pub turns: u32,
    /// Tokens generated/ingested in the last 60 seconds (uncached input + output).
    pub recent_tokens_1m: u64,
    /// True if the latest turn is `RUNNING` or the file was modified in the last 5 seconds.
    pub is_running: bool,
    /// Last modification time as unix seconds.
    pub updated_unix_secs: u64,
}

impl AgyConversationUsage {
    pub fn context_ratio(&self) -> f32 {
        if self.context_limit == 0 {
            return 0.0;
        }
        (self.context_tokens as f32 / self.context_limit as f32).clamp(0.0, 1.0)
    }

    pub fn cache_hit_percent(&self) -> f32 {
        let total = self.total_input + self.total_cache_read;
        if total == 0 {
            return 0.0;
        }
        (self.total_cache_read as f32 / total as f32) * 100.0
    }

    /// Billable / non-cached tokens (`total_input + total_output`).
    pub fn active_tokens(&self) -> u64 {
        self.total_input + self.total_output
    }
}

#[derive(Debug, Clone, Default)]
pub struct AgyUsageSnapshot {
    pub active: Option<AgyConversationUsage>,
    pub recent: Vec<AgyConversationUsage>,
    /// Uncached input + output tokens across all local `agy` conversations updated in the last 5 hours.
    pub rolling_5h_tokens: u64,
    /// Total tokens including cache reads in the last 5 hours.
    pub rolling_5h_with_cache: u64,
    /// Uncached input + output tokens across all local `agy` conversations updated in the last 24 hours.
    pub rolling_24h_tokens: u64,
    pub claude_active: Option<AgyConversationUsage>,
    pub claude_recent: Vec<AgyConversationUsage>,
    pub claude_rolling_5h: u64,
    pub claude_rolling_24h: u64,
    pub opencode_active: Option<AgyConversationUsage>,
    pub opencode_recent: Vec<AgyConversationUsage>,
    pub opencode_rolling_5h: u64,
    pub opencode_rolling_24h: u64,
}

impl AgyUsageSnapshot {
    pub fn active_for(&self, agent: AgentKind) -> Option<&AgyConversationUsage> {
        match agent {
            AgentKind::Agy => self.active.as_ref(),
            AgentKind::Claude => self.claude_active.as_ref(),
            AgentKind::Opencode => self.opencode_active.as_ref(),
            _ => None,
        }
    }

    pub fn recent_for(&self, agent: AgentKind) -> &[AgyConversationUsage] {
        match agent {
            AgentKind::Agy => &self.recent,
            AgentKind::Claude => &self.claude_recent,
            AgentKind::Opencode => &self.opencode_recent,
            _ => &[],
        }
    }

    pub fn rolling_5h_for(&self, agent: AgentKind) -> u64 {
        match agent {
            AgentKind::Agy => self.rolling_5h_tokens,
            AgentKind::Claude => self.claude_rolling_5h,
            AgentKind::Opencode => self.opencode_rolling_5h,
            _ => 0,
        }
    }

    pub fn rolling_24h_for(&self, agent: AgentKind) -> u64 {
        match agent {
            AgentKind::Agy => self.rolling_24h_tokens,
            AgentKind::Claude => self.claude_rolling_24h,
            AgentKind::Opencode => self.opencode_rolling_24h,
            _ => 0,
        }
    }

    /// Return the best session to display for `preferred_agent` (or the most recently updated agent).
    pub fn best_active(&self, preferred_agent: Option<AgentKind>) -> Option<&AgyConversationUsage> {
        if let Some(a) = preferred_agent
            && let Some(u) = self.active_for(a)
        {
            return Some(u);
        }
        [
            self.active.as_ref(),
            self.claude_active.as_ref(),
            self.opencode_active.as_ref(),
        ]
        .into_iter()
        .flatten()
        .max_by_key(|u| u.updated_unix_secs)
    }
}

struct CachedTranscript {
    file_len: u64,
    parsed_offset: u64,
    mtime_secs: u64,
    recent_turns_1m: Vec<(u64, u64)>,
    usage: AgyConversationUsage,
}

pub struct AgyUsageTracker {
    brain_dirs: Vec<PathBuf>,
    claude_dir: Option<PathBuf>,
    opencode_db: Option<PathBuf>,
    cache: HashMap<String, CachedTranscript>,
    claude_cache: HashMap<String, CachedTranscript>,
    opencode_sessions: Vec<AgyConversationUsage>,
    opencode_db_stamp: (u64, u64),
    snapshot: AgyUsageSnapshot,
    last_scan: Option<Instant>,
    last_preferred_session_id: Option<String>,
    has_built_snapshot: bool,
}

impl AgyUsageTracker {
    pub fn new(home: &Path) -> Self {
        Self {
            brain_dirs: vec![
                home.join(".gemini").join("antigravity-cli").join("brain"),
                home.join(".gemini").join("antigravity").join("brain"),
            ],
            claude_dir: Some(home.join(".claude").join("projects")),
            opencode_db: Some(
                home.join(".local")
                    .join("share")
                    .join("opencode")
                    .join("opencode.db"),
            ),
            cache: HashMap::new(),
            claude_cache: HashMap::new(),
            opencode_sessions: Vec::new(),
            opencode_db_stamp: (0, 0),
            snapshot: AgyUsageSnapshot::default(),
            last_scan: None,
            last_preferred_session_id: None,
            has_built_snapshot: false,
        }
    }

    pub fn with_brain_dir(brain_dir: PathBuf) -> Self {
        Self::with_brain_dirs(vec![brain_dir])
    }

    pub fn with_brain_dirs(brain_dirs: Vec<PathBuf>) -> Self {
        Self {
            brain_dirs,
            claude_dir: None,
            opencode_db: None,
            cache: HashMap::new(),
            claude_cache: HashMap::new(),
            opencode_sessions: Vec::new(),
            opencode_db_stamp: (0, 0),
            snapshot: AgyUsageSnapshot::default(),
            last_scan: None,
            last_preferred_session_id: None,
            has_built_snapshot: false,
        }
    }

    pub fn snapshot(&self) -> &AgyUsageSnapshot {
        &self.snapshot
    }

    /// Force the next `refresh` call to bypass the 1.5s throttle.
    pub fn invalidate_throttle(&mut self) {
        self.last_scan = None;
    }

    /// Scan `agy`, Claude Code, and OpenCode local logs incrementally.
    /// Throttled to at most once every 1.5s unless `last_scan` is `None`.
    pub fn refresh(&mut self, preferred_session_id: Option<&str>) -> bool {
        if let Some(last) = self.last_scan
            && last.elapsed() < Duration::from_millis(1500)
        {
            return false;
        }
        self.last_scan = Some(Instant::now());

        let now_secs = now_unix_secs();
        // Prune stale (>48h) entries from caches so long-running sessions stay bounded.
        let cutoff_48h = now_secs.saturating_sub(2 * 86_400);
        self.cache.retain(|_, c| c.mtime_secs >= cutoff_48h);
        self.claude_cache.retain(|_, c| c.mtime_secs >= cutoff_48h);

        let mut changed = self.refresh_agy(now_secs);
        if self.refresh_claude(now_secs) {
            changed = true;
        }
        if self.refresh_opencode(now_secs) {
            changed = true;
        }

        let preferred_changed = self.last_preferred_session_id.as_deref() != preferred_session_id;
        if changed || preferred_changed || !self.has_built_snapshot {
            self.last_preferred_session_id = preferred_session_id.map(str::to_string);
            self.has_built_snapshot = true;
            self.rebuild_snapshot(preferred_session_id, now_secs);
        }
        changed
    }

    fn refresh_agy(&mut self, now_secs: u64) -> bool {
        let mut changed = false;

        for brain_dir in &self.brain_dirs {
            let Ok(entries) = fs::read_dir(brain_dir) else {
                continue;
            };

            for entry in entries.flatten() {
                let conv_id = entry.file_name().to_string_lossy().into_owned();
                let transcript_path = entry
                    .path()
                    .join(".system_generated")
                    .join("logs")
                    .join("transcript.jsonl");
                let Ok(meta) = fs::metadata(&transcript_path) else {
                    continue;
                };
                let file_len = meta.len();
                let mtime_secs = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);

                // Skip old conversations (>48h) unless already cached to keep startup & memory lean.
                if now_secs.saturating_sub(mtime_secs) > 2 * 86_400
                    && !self.cache.contains_key(&conv_id)
                {
                    continue;
                }

                if let Some(cached) = self.cache.get_mut(&conv_id) {
                    if prune_recent_1m(cached, now_secs) {
                        changed = true;
                    }
                    if cached.file_len == file_len && cached.mtime_secs == mtime_secs {
                        let still_hot = now_secs.saturating_sub(cached.mtime_secs) <= 5;
                        if cached.usage.is_running && !still_hot {
                            cached.usage.is_running = false;
                            changed = true;
                        }
                        continue;
                    }
                    if file_len >= cached.parsed_offset && file_len >= cached.file_len {
                        let mut recent_turns = std::mem::take(&mut cached.recent_turns_1m);
                        if let Some(new_offset) = parse_transcript_into(
                            &transcript_path,
                            cached.parsed_offset,
                            now_secs,
                            &mut cached.usage,
                            &mut recent_turns,
                        ) {
                            cached.file_len = file_len;
                            cached.parsed_offset = new_offset;
                            cached.mtime_secs = mtime_secs;
                            cached.usage.updated_unix_secs = mtime_secs;
                            cached.recent_turns_1m = recent_turns;
                            prune_recent_1m(cached, now_secs);
                            if now_secs.saturating_sub(mtime_secs) <= 5 {
                                cached.usage.is_running = true;
                            }
                            changed = true;
                        } else {
                            cached.recent_turns_1m = recent_turns;
                        }
                        continue;
                    }
                }

                let mut recent_turns = Vec::new();
                if let Some((mut usage, parsed_offset)) = parse_transcript_with_offset(
                    &transcript_path,
                    &conv_id,
                    mtime_secs,
                    now_secs,
                    &mut recent_turns,
                ) {
                    if now_secs.saturating_sub(mtime_secs) <= 5 {
                        usage.is_running = true;
                    }
                    let mut entry = CachedTranscript {
                        file_len,
                        parsed_offset,
                        mtime_secs,
                        recent_turns_1m: recent_turns,
                        usage,
                    };
                    prune_recent_1m(&mut entry, now_secs);
                    self.cache.insert(conv_id, entry);
                    changed = true;
                }
            }
        }

        changed
    }

    fn refresh_claude(&mut self, now_secs: u64) -> bool {
        let Some(ref projects_dir) = self.claude_dir else {
            return false;
        };
        let Ok(proj_entries) = fs::read_dir(projects_dir) else {
            return false;
        };

        let mut candidates: Vec<(u64, u64, String, PathBuf)> = Vec::new();
        for proj in proj_entries.flatten() {
            let Ok(files) = fs::read_dir(proj.path()) else {
                continue;
            };
            for f in files.flatten() {
                let path = f.path();
                if path.extension().and_then(|s| s.to_str()) != Some("jsonl") {
                    continue;
                }
                let Ok(meta) = f.metadata() else {
                    continue;
                };
                let mtime_secs = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                if now_secs.saturating_sub(mtime_secs) > 7 * 86_400 {
                    continue;
                }
                let Some(sid) = path.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                candidates.push((mtime_secs, meta.len(), sid.to_string(), path));
            }
        }
        candidates.sort_by_key(|c| std::cmp::Reverse(c.0));
        candidates.truncate(8);

        let mut changed = false;
        for (mtime_secs, file_len, sid, path) in candidates {
            if let Some(cached) = self.claude_cache.get_mut(&sid) {
                if cached.file_len == file_len && cached.mtime_secs == mtime_secs {
                    let still_hot = now_secs.saturating_sub(cached.mtime_secs) <= 5;
                    if cached.usage.is_running && !still_hot {
                        cached.usage.is_running = false;
                        changed = true;
                    }
                    continue;
                }
                if file_len >= cached.parsed_offset
                    && file_len >= cached.file_len
                    && let Some(new_offset) =
                        parse_claude_transcript_into(&path, cached.parsed_offset, &mut cached.usage)
                {
                    cached.file_len = file_len;
                    cached.parsed_offset = new_offset;
                    cached.mtime_secs = mtime_secs;
                    cached.usage.updated_unix_secs = mtime_secs;
                    cached.usage.is_running = now_secs.saturating_sub(mtime_secs) <= 5;
                    changed = true;
                    continue;
                }
            }

            if let Some((mut usage, parsed_offset)) =
                parse_claude_transcript_with_offset(&path, &sid, mtime_secs)
            {
                usage.is_running = now_secs.saturating_sub(mtime_secs) <= 5;
                self.claude_cache.insert(
                    sid,
                    CachedTranscript {
                        file_len,
                        parsed_offset,
                        mtime_secs,
                        recent_turns_1m: Vec::new(),
                        usage,
                    },
                );
                changed = true;
            }
        }
        changed
    }

    fn refresh_opencode(&mut self, now_secs: u64) -> bool {
        let Some(ref db_path) = self.opencode_db else {
            return false;
        };
        let Ok(db_meta) = fs::metadata(db_path) else {
            return false;
        };
        let mut stamp_mtime = db_meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut stamp_len = db_meta.len();
        let wal_path = PathBuf::from(format!("{}-wal", db_path.display()));
        if let Ok(wal_meta) = fs::metadata(&wal_path) {
            let wm = wal_meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            stamp_mtime = stamp_mtime.max(wm);
            stamp_len = stamp_len.wrapping_add(wal_meta.len());
        }

        if (stamp_mtime, stamp_len) == self.opencode_db_stamp {
            let mut hot_changed = false;
            for s in &mut self.opencode_sessions {
                let still_hot = now_secs.saturating_sub(s.updated_unix_secs) <= 5;
                if s.is_running && !still_hot {
                    s.is_running = false;
                    hot_changed = true;
                }
            }
            return hot_changed;
        }
        self.opencode_db_stamp = (stamp_mtime, stamp_len);

        if let Some(sessions) = query_opencode_sessions(db_path, now_secs) {
            self.opencode_sessions = sessions;
            return true;
        }
        false
    }

    fn rebuild_snapshot(&mut self, preferred_session_id: Option<&str>, now_secs: u64) {
        const MAX_CACHED_AGY: usize = 64;
        let mut list: Vec<AgyConversationUsage> =
            self.cache.values().map(|c| c.usage.clone()).collect();
        list.sort_by_key(|a| std::cmp::Reverse(a.updated_unix_secs));

        let mut rolling_5h_tokens = 0u64;
        let mut rolling_5h_with_cache = 0u64;
        let mut rolling_24h_tokens = 0u64;

        for u in &list {
            let age = now_secs.saturating_sub(u.updated_unix_secs);
            if age <= 5 * 3600 {
                rolling_5h_tokens += u.active_tokens();
                rolling_5h_with_cache += u.total_input + u.total_cache_read + u.total_output;
            }
            if age <= 24 * 3600 {
                rolling_24h_tokens += u.active_tokens();
            }
        }

        let active = preferred_session_id
            .and_then(|id| list.iter().find(|u| u.conversation_id == id).cloned())
            .or_else(|| list.first().cloned());

        // Keep up to MAX_CACHED_AGY entries in cache so rolling 5h/24h totals don't thrash
        // disk re-parsing when more than 8 conversations exist.
        if self.cache.len() > MAX_CACHED_AGY {
            let keep: std::collections::HashSet<String> = list
                .iter()
                .take(MAX_CACHED_AGY)
                .map(|u| u.conversation_id.clone())
                .collect();
            self.cache.retain(|id, _| keep.contains(id));
            self.cache.shrink_to_fit();
        }
        list.truncate(8);

        // Claude Code snapshot
        let mut claude_recent: Vec<AgyConversationUsage> = self
            .claude_cache
            .values()
            .map(|c| c.usage.clone())
            .collect();
        claude_recent.sort_by_key(|a| std::cmp::Reverse(a.updated_unix_secs));
        let (claude_5h, claude_24h) = rolling_window_totals(&claude_recent, now_secs);
        let claude_active = preferred_session_id
            .and_then(|id| {
                claude_recent
                    .iter()
                    .find(|u| u.conversation_id == id)
                    .cloned()
            })
            .or_else(|| claude_recent.first().cloned());
        claude_recent.truncate(8);
        if self.claude_cache.len() > 8 {
            let keep: std::collections::HashSet<String> = claude_recent
                .iter()
                .map(|u| u.conversation_id.clone())
                .collect();
            self.claude_cache.retain(|id, _| keep.contains(id));
            self.claude_cache.shrink_to_fit();
        }

        // OpenCode snapshot
        let mut opencode_recent = self.opencode_sessions.clone();
        opencode_recent.sort_by_key(|a| std::cmp::Reverse(a.updated_unix_secs));
        let (oc_5h, oc_24h) = rolling_window_totals(&opencode_recent, now_secs);
        let opencode_active = preferred_session_id
            .and_then(|id| {
                opencode_recent
                    .iter()
                    .find(|u| u.conversation_id == id)
                    .cloned()
            })
            .or_else(|| opencode_recent.first().cloned());
        opencode_recent.truncate(8);

        self.snapshot = AgyUsageSnapshot {
            active,
            recent: list,
            rolling_5h_tokens,
            rolling_5h_with_cache,
            rolling_24h_tokens,
            claude_active,
            claude_recent,
            claude_rolling_5h: claude_5h,
            claude_rolling_24h: claude_24h,
            opencode_active,
            opencode_recent,
            opencode_rolling_5h: oc_5h,
            opencode_rolling_24h: oc_24h,
        };
    }
}

fn prune_recent_1m(cached: &mut CachedTranscript, now_secs: u64) -> bool {
    let before_len = cached.recent_turns_1m.len();
    cached
        .recent_turns_1m
        .retain(|&(ts, _)| now_secs.saturating_sub(ts) <= 60);
    if cached.recent_turns_1m.len() != before_len {
        cached.usage.recent_tokens_1m = cached.recent_turns_1m.iter().map(|&(_, t)| t).sum();
        true
    } else {
        false
    }
}

fn rolling_window_totals(list: &[AgyConversationUsage], now_secs: u64) -> (u64, u64) {
    let mut t5 = 0u64;
    let mut t24 = 0u64;
    for u in list {
        let age = now_secs.saturating_sub(u.updated_unix_secs);
        if age <= 5 * 3600 {
            t5 += u.active_tokens();
        }
        if age <= 24 * 3600 {
            t24 += u.active_tokens();
        }
    }
    (t5, t24)
}

#[derive(Deserialize)]
struct TranscriptRow {
    #[serde(default)]
    source: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    input_tokens: Option<u64>,
    #[serde(default)]
    cache_read_tokens: Option<u64>,
    #[serde(default)]
    output_tokens: Option<u64>,
    #[serde(default)]
    created_at: Option<String>,
}

fn extract_user_prompt_preview(content: &str) -> Option<String> {
    // Strip <USER_REQUEST>...</USER_REQUEST> wrapper if present.
    let inner = if let Some(start) = content.find("<USER_REQUEST>") {
        let rest = &content[start + "<USER_REQUEST>".len()..];
        rest.split("</USER_REQUEST>").next().unwrap_or(rest)
    } else {
        content
    };
    let line = inner.lines().map(str::trim).find(|l| !l.is_empty())?;
    let mut chars = line.chars();
    let mut s: String = chars.by_ref().take(54).collect();
    if chars.next().is_some() {
        s.push('…');
    }
    Some(s)
}

pub fn parse_transcript(
    path: &Path,
    conv_id: &str,
    mtime_secs: u64,
    now_secs: u64,
) -> Option<AgyConversationUsage> {
    let mut recent = Vec::new();
    parse_transcript_with_offset(path, conv_id, mtime_secs, now_secs, &mut recent)
        .map(|(usage, _)| usage)
}

fn parse_transcript_with_offset(
    path: &Path,
    conv_id: &str,
    mtime_secs: u64,
    now_secs: u64,
    recent_turns: &mut Vec<(u64, u64)>,
) -> Option<(AgyConversationUsage, u64)> {
    let short_id: String = conv_id.chars().take(8).collect();
    let mut usage = AgyConversationUsage {
        agent: AgentKind::Agy,
        conversation_id: conv_id.to_string(),
        title: String::new(),
        model: String::new(),
        cwd: None,
        context_tokens: 0,
        context_limit: 1_000_000,
        total_input: 0,
        total_cache_read: 0,
        total_output: 0,
        cost_usd: None,
        turns: 0,
        recent_tokens_1m: 0,
        is_running: false,
        updated_unix_secs: mtime_secs,
    };

    let offset = parse_transcript_into(path, 0, now_secs, &mut usage, recent_turns)?;
    if usage.turns == 0 {
        return None;
    }

    if usage.title.is_empty() {
        usage.title = short_id;
    }
    if usage.model.is_empty() {
        usage.model = "agy".to_string();
    }
    usage.context_limit = model_context_limit(&usage.model);
    Some((usage, offset))
}

fn parse_transcript_into(
    path: &Path,
    start_offset: u64,
    now_secs: u64,
    usage: &mut AgyConversationUsage,
    recent_turns: &mut Vec<(u64, u64)>,
) -> Option<u64> {
    let mut file = File::open(path).ok()?;
    if start_offset > 0 && file.seek(SeekFrom::Start(start_offset)).is_err() {
        return None;
    }
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    let mut offset = start_offset;

    loop {
        let n = reader.read_line(&mut line).unwrap_or(0);
        if n == 0 {
            break;
        }
        // Do not advance past a partial line that hasn't been newline-terminated yet.
        if !line.ends_with('\n') {
            break;
        }
        offset += n as u64;

        let maybe_user = usage.title.is_empty() && line.contains("\"USER\"");
        let maybe_tokens = line.contains("input_tokens") || line.contains("output_tokens");
        if !maybe_user && !maybe_tokens {
            line.clear();
            if line.capacity() > 64 * 1024 {
                line.shrink_to(4096);
            }
            continue;
        }
        let Ok(row) = serde_json::from_str::<TranscriptRow>(&line) else {
            line.clear();
            if line.capacity() > 64 * 1024 {
                line.shrink_to(4096);
            }
            continue;
        };
        line.clear();
        if line.capacity() > 64 * 1024 {
            line.shrink_to(4096);
        }
        if maybe_user
            && row.source.eq_ignore_ascii_case("USER")
            && let Some(ref c) = row.content
            && let Some(preview) = extract_user_prompt_preview(c)
        {
            usage.title = preview;
        }
        if row.input_tokens.is_none() && row.output_tokens.is_none() {
            continue;
        }
        let inp = row.input_tokens.unwrap_or(0);
        let cache = row.cache_read_tokens.unwrap_or(0);
        let out = row.output_tokens.unwrap_or(0);

        if let Some(m) = row.model
            && !m.is_empty()
        {
            usage.model = m;
            usage.context_limit = model_context_limit(&usage.model);
        }
        usage.context_tokens = inp + cache;
        usage.total_input += inp;
        usage.total_cache_read += cache;
        usage.total_output += out;
        usage.turns += 1;
        usage.is_running = row.status.eq_ignore_ascii_case("RUNNING");

        if let Some(ref ts) = row.created_at
            && let Some(ts_secs) = parse_rfc3339_unix(ts)
            && now_secs.saturating_sub(ts_secs) <= 60
        {
            let tok = inp + out;
            recent_turns.push((ts_secs, tok));
            usage.recent_tokens_1m += tok;
        }
    }
    Some(offset)
}

/// Known context window limits by model prefix.
pub fn model_context_limit(model: &str) -> u64 {
    let m = model.to_ascii_lowercase();
    if m.contains("claude") {
        if m.contains("5-5") || m.contains("5.5") || m.contains("1m") {
            1_000_000
        } else {
            200_000
        }
    } else if m.contains("gpt-5") || m.contains("o3") || m.contains("o4") {
        400_000
    } else if m.contains("deepseek") {
        128_000
    } else {
        // Gemini 2.5 / 3 / 4 family default 1M context window.
        1_000_000
    }
}

pub fn parse_claude_transcript(
    path: &Path,
    session_id: &str,
    mtime_secs: u64,
) -> Option<AgyConversationUsage> {
    parse_claude_transcript_with_offset(path, session_id, mtime_secs).map(|(u, _)| u)
}

fn parse_claude_transcript_with_offset(
    path: &Path,
    session_id: &str,
    mtime_secs: u64,
) -> Option<(AgyConversationUsage, u64)> {
    let short_id: String = session_id.chars().take(8).collect();
    let mut usage = AgyConversationUsage {
        agent: AgentKind::Claude,
        conversation_id: session_id.to_string(),
        title: String::new(),
        model: String::new(),
        cwd: None,
        context_tokens: 0,
        context_limit: 200_000,
        total_input: 0,
        total_cache_read: 0,
        total_output: 0,
        cost_usd: None,
        turns: 0,
        recent_tokens_1m: 0,
        is_running: false,
        updated_unix_secs: mtime_secs,
    };

    let offset = parse_claude_transcript_into(path, 0, &mut usage)?;
    if usage.turns == 0 && usage.cost_usd.is_none() {
        return None;
    }

    if usage.title.is_empty() {
        usage.title = short_id;
    }
    if usage.model.is_empty() {
        usage.model = "claude".to_string();
    }
    usage.context_limit = model_context_limit(&usage.model).max(usage.context_tokens);
    Some((usage, offset))
}

fn extract_claude_user_text(msg: &serde_json::Value) -> Option<&str> {
    let content = msg.get("content")?;
    if let Some(s) = content.as_str() {
        return Some(s);
    }
    let arr = content.as_array()?;
    for item in arr {
        if item.get("type").and_then(|v| v.as_str()) == Some("text")
            && let Some(text) = item.get("text").and_then(|v| v.as_str())
        {
            return Some(text);
        }
    }
    None
}

fn parse_claude_transcript_into(
    path: &Path,
    start_offset: u64,
    usage: &mut AgyConversationUsage,
) -> Option<u64> {
    let mut file = File::open(path).ok()?;
    if start_offset > 0 && file.seek(SeekFrom::Start(start_offset)).is_err() {
        return None;
    }
    let mut reader = BufReader::new(file);
    let mut line = String::new();
    let mut offset = start_offset;

    loop {
        let n = reader.read_line(&mut line).unwrap_or(0);
        if n == 0 {
            break;
        }
        if !line.ends_with('\n') {
            break;
        }
        offset += n as u64;

        let maybe = line.contains("\"assistant\"")
            || line.contains("\"cost-state\"")
            || (usage.title.is_empty()
                && (line.contains("\"user\"") || line.contains("\"lastPrompt\"")));
        if !maybe {
            line.clear();
            if line.capacity() > 64 * 1024 {
                line.shrink_to(4096);
            }
            continue;
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&line) else {
            line.clear();
            if line.capacity() > 64 * 1024 {
                line.shrink_to(4096);
            }
            continue;
        };
        line.clear();
        if line.capacity() > 64 * 1024 {
            line.shrink_to(4096);
        }

        if usage.cwd.is_none()
            && let Some(cwd) = val.get("cwd").and_then(|v| v.as_str())
        {
            usage.cwd = Some(cwd.to_string());
        }

        let row_type = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
        match row_type {
            "last-prompt" if usage.title.is_empty() => {
                if let Some(lp) = val.get("lastPrompt").and_then(|v| v.as_str())
                    && let Some(preview) = extract_user_prompt_preview(lp)
                {
                    usage.title = preview;
                }
            }
            "user" if usage.title.is_empty() => {
                if let Some(msg) = val.get("message")
                    && let Some(content) = extract_claude_user_text(msg)
                    && let Some(preview) = extract_user_prompt_preview(content)
                {
                    usage.title = preview;
                }
            }
            "assistant" => {
                let Some(msg) = val.get("message") else {
                    continue;
                };
                if let Some(m) = msg.get("model").and_then(|v| v.as_str())
                    && !m.is_empty()
                {
                    usage.model = m.to_string();
                    usage.context_limit = model_context_limit(&usage.model);
                }
                if let Some(u) = msg.get("usage") {
                    let inp = u.get("input_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
                    let cache_create = u
                        .get("cache_creation_input_tokens")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    let cache_read = u
                        .get("cache_read_input_tokens")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    let out = u.get("output_tokens").and_then(|v| v.as_u64()).unwrap_or(0);

                    usage.context_tokens = inp + cache_create + cache_read;
                    if usage.context_tokens > usage.context_limit {
                        usage.context_limit = 1_000_000;
                    }
                    usage.total_input += inp + cache_create;
                    usage.total_cache_read += cache_read;
                    usage.total_output += out;
                    usage.turns += 1;
                }
            }
            "cost-state" => {
                if let Some(cost) = val.get("totalCostUSD").and_then(|v| v.as_f64()) {
                    usage.cost_usd = Some(cost);
                }
            }
            _ => {}
        }
    }
    Some(offset)
}

#[derive(Deserialize)]
struct OpencodeSessionRow {
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    directory: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    cost: f64,
    #[serde(default)]
    tokens_input: u64,
    #[serde(default)]
    tokens_output: u64,
    #[serde(default)]
    tokens_cache_read: u64,
    #[serde(default)]
    time_updated: u64,
    #[serde(default)]
    time_busy: u64,
}

fn parse_opencode_model(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with('{')
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed)
        && let Some(id) = val.get("id").and_then(|v| v.as_str())
        && !id.is_empty()
    {
        return id.to_string();
    }
    if trimmed.is_empty() {
        "opencode".to_string()
    } else {
        trimmed.to_string()
    }
}

fn query_opencode_sessions(db_path: &Path, now_secs: u64) -> Option<Vec<AgyConversationUsage>> {
    for table in ["session_v2", "session"] {
        let sql = format!(
            "SELECT id, COALESCE(title, '') AS title, COALESCE(directory, '') AS directory, COALESCE(model, '') AS model, COALESCE(cost, 0) AS cost, tokens_input, tokens_output, tokens_cache_read, time_updated, COALESCE(time_busy, 0) AS time_busy FROM {table} ORDER BY time_updated DESC LIMIT 8;"
        );
        let Ok(out) = Command::new("sqlite3")
            .arg("-readonly")
            .arg("-cmd")
            .arg(".timeout 200")
            .arg("-json")
            .arg(db_path)
            .arg(&sql)
            .output()
        else {
            continue;
        };
        if !out.status.success() {
            continue;
        }
        let Ok(rows) = serde_json::from_slice::<Vec<OpencodeSessionRow>>(&out.stdout) else {
            continue;
        };
        if rows.is_empty() && table == "session_v2" {
            continue;
        }
        let list = rows
            .into_iter()
            .map(|r| {
                let model = parse_opencode_model(&r.model);
                let updated_secs = if r.time_updated > 1_000_000_000_000 {
                    r.time_updated / 1000
                } else {
                    r.time_updated
                };
                let busy_secs = if r.time_busy > 1_000_000_000_000 {
                    r.time_busy / 1000
                } else {
                    r.time_busy
                };
                let is_running = now_secs.saturating_sub(updated_secs.max(busy_secs)) <= 5;
                let title = if r.title.trim().is_empty() {
                    r.id.chars().take(10).collect()
                } else {
                    r.title
                };
                let context_limit = model_context_limit(&model);
                // Estimate current context fill from latest input + cache_read capped to model window.
                let context_tokens = (r.tokens_input + r.tokens_cache_read).min(context_limit);
                AgyConversationUsage {
                    agent: AgentKind::Opencode,
                    conversation_id: r.id,
                    title,
                    model,
                    cwd: (!r.directory.is_empty()).then_some(r.directory),
                    context_tokens,
                    context_limit,
                    total_input: r.tokens_input,
                    total_cache_read: r.tokens_cache_read,
                    total_output: r.tokens_output,
                    cost_usd: (r.cost > 0.0).then_some(r.cost),
                    turns: 1,
                    recent_tokens_1m: 0,
                    is_running,
                    updated_unix_secs: updated_secs,
                }
            })
            .collect();
        return Some(list);
    }
    None
}

/// Format token counts compactly (e.g. `842`, `12.4k`, `1.2M`).
pub fn format_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs()
}

/// Minimal RFC3339 (`YYYY-MM-DDTHH:MM:SS[Z|+HH:MM|-HH:MM]`) -> unix seconds parser (no chrono dep needed).
fn parse_rfc3339_unix(s: &str) -> Option<u64> {
    if s.len() < 19 {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes.get(4) != Some(&b'-')
        || bytes.get(7) != Some(&b'-')
        || !matches!(bytes.get(10), Some(b'T' | b't' | b' '))
        || bytes.get(13) != Some(&b':')
        || bytes.get(16) != Some(&b':')
    {
        return None;
    }
    let year: i64 = s.get(0..4)?.parse().ok()?;
    let month: i64 = s.get(5..7)?.parse().ok()?;
    let day: i64 = s.get(8..10)?.parse().ok()?;
    let hour: i64 = s.get(11..13)?.parse().ok()?;
    let min: i64 = s.get(14..16)?.parse().ok()?;
    let sec: i64 = s.get(17..19)?.parse().ok()?;

    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..24).contains(&hour)
        || !(0..60).contains(&min)
        || !(0..=60).contains(&sec)
    {
        return None;
    }

    // Parse optional timezone offset (`Z`, `+HH:MM`, `-HH:MM`) after optional fractional seconds.
    let mut tz_offset_secs: i64 = 0;
    let mut rest = &s[19..];
    if rest.starts_with('.') {
        let digits = rest[1..].bytes().take_while(|b| b.is_ascii_digit()).count();
        rest = &rest[1 + digits..];
    }
    if let Some(sign_byte) = rest.as_bytes().first().copied()
        && (sign_byte == b'+' || sign_byte == b'-')
        && rest.len() >= 6
        && rest.as_bytes().get(3) == Some(&b':')
    {
        let off_h: i64 = rest.get(1..3)?.parse().ok()?;
        let off_m: i64 = rest.get(4..6)?.parse().ok()?;
        if (0..24).contains(&off_h) && (0..60).contains(&off_m) {
            let abs_off = off_h * 3600 + off_m * 60;
            tz_offset_secs = if sign_byte == b'+' { abs_off } else { -abs_off };
        }
    }

    // Howard Hinnant civil-from-days inverse algorithm.
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let total = days * 86400 + hour * 3600 + min * 60 + sec - tz_offset_secs;
    u64::try_from(total).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_agy_transcript_and_computes_usage() {
        let tmp = std::env::temp_dir().join(format!(
            "delphin-agy-usage-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let log_dir = tmp.join("conv-1").join(".system_generated").join("logs");
        fs::create_dir_all(&log_dir).unwrap();
        let transcript = log_dir.join("transcript.jsonl");
        fs::write(
            &transcript,
            concat!(
                r#"{"step_index":1,"source":"USER","type":"USER_INPUT","status":"DONE","content":"<USER_REQUEST>\nstart development\n</USER_REQUEST>"}"#, "\n",
                r#"{"step_index":2,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","created_at":"2026-12-09T23:50:00Z","model":"gemini-4-neon-medium","input_tokens":5000,"cache_read_tokens":195000,"output_tokens":1200}"#, "\n",
                r#"{"step_index":3,"source":"MODEL","type":"PLANNER_RESPONSE","status":"DONE","created_at":"2026-12-09T23:51:00Z","model":"gemini-4-neon-medium","input_tokens":3000,"cache_read_tokens":247000,"output_tokens":800}"#, "\n",
            ),
        )
        .unwrap();

        let mut tracker = AgyUsageTracker::with_brain_dir(tmp.clone());
        assert!(tracker.refresh(None));
        let snap = tracker.snapshot();
        let active = snap
            .active
            .as_ref()
            .expect("should detect active agy conversation");
        assert_eq!(active.title, "start development");
        assert_eq!(active.model, "gemini-4-neon-medium");
        assert_eq!(active.context_tokens, 250_000);
        assert_eq!(active.context_limit, 1_000_000);
        assert!((active.context_ratio() - 0.25).abs() < 0.001);
        assert_eq!(active.total_input, 8_000);
        assert_eq!(active.total_cache_read, 442_000);
        assert_eq!(active.total_output, 2_000);
        assert_eq!(active.turns, 2);
        assert_eq!(snap.rolling_5h_tokens, 10_000);

        // Second refresh immediately is throttled; reset throttle to verify cache hit.
        assert!(!tracker.refresh(None));
        tracker.last_scan = None;
        assert!(!tracker.refresh(None));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn formats_token_counts() {
        assert_eq!(format_tokens(850), "850");
        assert_eq!(format_tokens(12_400), "12.4k");
        assert_eq!(format_tokens(1_250_000), "1.25M");
    }

    #[test]
    fn parses_agy_usage_json_and_matches_models() {
        let fixture = r#"{"conversation_id":"","status":"SUCCESS","command":{"name":"usage","data":{"groups":[{"name":"Gemini Models","buckets":[{"id":"gemini-weekly","name":"Weekly Limit Remaining","window":"weekly","remaining_fraction":0.754,"reset_time":"2026-12-16T21:54:01Z"},{"id":"gemini-5h","name":"Five Hour Limit Remaining","window":"5h","remaining_fraction":0.017,"reset_time":"2026-12-10T02:54:01Z"}]},{"name":"Claude and GPT models","buckets":[{"id":"3p-weekly","name":"Weekly Limit Remaining","window":"weekly","remaining_fraction":0.5,"reset_time":"2026-12-16T21:45:07Z"},{"id":"3p-5h","name":"Five Hour Limit Remaining","window":"5h","remaining_fraction":1}]}]}}}"#;

        let now = parse_rfc3339_unix("2026-12-10T02:49:01Z").unwrap();
        let snap = parse_agy_usage_json(fixture, now).expect("should parse usage json");
        assert_eq!(snap.groups.len(), 2);

        let gem = snap
            .five_hour_for_model(Some("gemini-4-neon-medium"))
            .unwrap();
        assert_eq!(gem.id, "gemini-5h");
        assert_eq!(gem.remaining_percent(), 2);
        assert_eq!(gem.time_until_reset(now).as_deref(), Some("5m"));

        let claude = snap.five_hour_for_model(Some("claude-opus-5.5")).unwrap();
        assert_eq!(claude.id, "3p-5h");
        assert_eq!(claude.remaining_percent(), 100);
        assert_eq!(claude.time_until_reset(now), None);

        // With no model specified, picks lowest remaining 5h quota.
        let lowest = snap.five_hour_for_model(None).unwrap();
        assert_eq!(lowest.id, "gemini-5h");

        assert_eq!(format_reset_countdown(30), "<1m");
        assert_eq!(format_reset_countdown(5 * 60), "5m");
        assert_eq!(format_reset_countdown(2 * 3600 + 14 * 60), "2h 14m");
        assert_eq!(format_reset_countdown(6 * 86400 + 19 * 3600), "6d 19h");
    }

    #[test]
    fn parses_claude_transcript_and_opencode_model() {
        let tmp = std::env::temp_dir().join(format!(
            "delphin-claude-usage-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&tmp).unwrap();
        let path = tmp.join("sess-123.jsonl");
        fs::write(
            &path,
            concat!(
                r#"{"type":"user","cwd":"/proj","message":{"role":"user","content":"fix opencode hooks"}}"#, "\n",
                r#"{"type":"assistant","message":{"model":"claude-sonnet-5-5","usage":{"input_tokens":100,"cache_creation_input_tokens":400,"cache_read_input_tokens":49500,"output_tokens":250}}}"#, "\n",
                r#"{"type":"cost-state","totalCostUSD":1.42}"#, "\n",
            ),
        )
        .unwrap();

        let u =
            parse_claude_transcript(&path, "sess-123", 1000).expect("should parse claude jsonl");
        assert_eq!(u.agent, AgentKind::Claude);
        assert_eq!(u.title, "fix opencode hooks");
        assert_eq!(u.model, "claude-sonnet-5-5");
        assert_eq!(u.cwd.as_deref(), Some("/proj"));
        assert_eq!(u.context_tokens, 50_000);
        assert_eq!(u.context_limit, 1_000_000);
        assert_eq!(u.total_input, 500);
        assert_eq!(u.total_cache_read, 49_500);
        assert_eq!(u.total_output, 250);
        assert!((u.cost_usd.unwrap() - 1.42).abs() < 0.001);

        assert_eq!(
            parse_opencode_model(r#"{"id":"deepseek-v4.1-flash-free","providerID":"opencode"}"#),
            "deepseek-v4.1-flash-free"
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn handles_pretty_usage_json_tz_offset_and_partial_lines() {
        let pretty = "{\n  \"command\": {\n    \"data\": {\n      \"groups\": [{\n        \"name\": \"Gemini Models\",\n        \"buckets\": [{\n          \"id\": \"g5\",\n          \"name\": \"5h\",\n          \"window\": \"5h\",\n          \"remaining_fraction\": 0.5,\n          \"reset_time\": \"2026-12-10T04:54:01+02:00\"\n        }]\n      }]\n    }\n  }\n}";
        let now = parse_rfc3339_unix("2026-12-10T02:49:01Z").unwrap();
        let snap = parse_agy_usage_json(pretty, now).expect("should parse pretty usage json");
        let b = snap.lowest_five_hour().unwrap();
        assert_eq!(b.time_until_reset(now).as_deref(), Some("5m"));

        // Partial trailing line must not advance parsed_offset past incomplete JSON.
        let tmp = std::env::temp_dir().join(format!(
            "delphin-partial-usage-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let log_dir = tmp.join("conv-p").join(".system_generated").join("logs");
        fs::create_dir_all(&log_dir).unwrap();
        let transcript = log_dir.join("transcript.jsonl");
        let line1 = r#"{"source":"MODEL","status":"DONE","model":"gemini-4-neon-medium","input_tokens":100,"cache_read_tokens":0,"output_tokens":50}"#;
        let partial_line2 = r#"{"source":"MODEL","status":"DONE","model":"gemini-4-neon-medium","input_tokens":200"#;
        fs::write(&transcript, format!("{line1}\n{partial_line2}")).unwrap();

        let mut tracker = AgyUsageTracker::with_brain_dir(tmp.clone());
        assert!(tracker.refresh(None));
        assert_eq!(tracker.snapshot().active.as_ref().unwrap().turns, 1);

        // Complete the second line and verify incremental parse picks it up.
        let rest_line2 = r#","cache_read_tokens":0,"output_tokens":75}"#;
        fs::write(
            &transcript,
            format!("{line1}\n{partial_line2}{rest_line2}\n"),
        )
        .unwrap();
        tracker.invalidate_throttle();
        assert!(tracker.refresh(None));
        let active = tracker.snapshot().active.as_ref().unwrap();
        assert_eq!(active.turns, 2);
        assert_eq!(active.total_input, 300);
        assert_eq!(active.total_output, 125);

        let _ = fs::remove_dir_all(&tmp);
    }
}
