//! Live token usage, context-window fill, cache hit rate, and rolling burn tracker
//! for Antigravity CLI (`agy`) by reading local `transcript.jsonl` logs incrementally.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
    let json_slice = trimmed
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with('{'))
        .or_else(|| trimmed.find('{').map(|idx| &trimmed[idx..]))
        .ok_or_else(|| "no JSON payload in agy usage output".to_string())?;

    let env: AgyUsageEnvelope =
        serde_json::from_str(json_slice).map_err(|e| format!("invalid agy usage JSON: {e}"))?;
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
    pub conversation_id: String,
    /// First user prompt snippet for quick session resume pickers.
    pub title: String,
    pub model: String,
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
    /// Number of model turns (`PLANNER_RESPONSE`).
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
}

struct CachedTranscript {
    file_len: u64,
    mtime_secs: u64,
    usage: AgyConversationUsage,
}

pub struct AgyUsageTracker {
    brain_dirs: Vec<PathBuf>,
    cache: HashMap<String, CachedTranscript>,
    snapshot: AgyUsageSnapshot,
    last_scan: Option<Instant>,
}

impl AgyUsageTracker {
    pub fn new(home: &Path) -> Self {
        Self::with_brain_dirs(vec![
            home.join(".gemini").join("antigravity-cli").join("brain"),
            home.join(".gemini").join("antigravity").join("brain"),
        ])
    }

    pub fn with_brain_dir(brain_dir: PathBuf) -> Self {
        Self::with_brain_dirs(vec![brain_dir])
    }

    pub fn with_brain_dirs(brain_dirs: Vec<PathBuf>) -> Self {
        Self {
            brain_dirs,
            cache: HashMap::new(),
            snapshot: AgyUsageSnapshot::default(),
            last_scan: None,
        }
    }

    pub fn snapshot(&self) -> &AgyUsageSnapshot {
        &self.snapshot
    }

    /// Scan `brain_dirs` and incrementally parse only newly appended bytes of changed transcripts.
    /// Throttled to at most once every 1.5s unless `last_scan` is `None`.
    pub fn refresh(&mut self, preferred_session_id: Option<&str>) -> bool {
        if let Some(last) = self.last_scan
            && last.elapsed() < Duration::from_millis(1500)
        {
            return false;
        }
        self.last_scan = Some(Instant::now());

        let now_secs = now_unix_secs();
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
            if now_secs.saturating_sub(mtime_secs) > 2 * 86_400 && !self.cache.contains_key(&conv_id) {
                continue;
            }

            if let Some(cached) = self.cache.get_mut(&conv_id) {
                if cached.file_len == file_len && cached.mtime_secs == mtime_secs {
                    let still_hot = now_secs.saturating_sub(cached.mtime_secs) <= 5;
                    if cached.usage.is_running && !still_hot {
                        cached.usage.is_running = false;
                        changed = true;
                    }
                    continue;
                }
                if file_len > cached.file_len {
                    // Incremental tail-parse from previous byte offset.
                    if parse_transcript_into(
                        &transcript_path,
                        cached.file_len,
                        now_secs,
                        &mut cached.usage,
                    ) {
                        cached.file_len = file_len;
                        cached.mtime_secs = mtime_secs;
                        cached.usage.updated_unix_secs = mtime_secs;
                        if now_secs.saturating_sub(mtime_secs) <= 5 {
                            cached.usage.is_running = true;
                        }
                        changed = true;
                    }
                    continue;
                }
            }

            if let Some(mut usage) = parse_transcript(&transcript_path, &conv_id, mtime_secs, now_secs) {
                if now_secs.saturating_sub(mtime_secs) <= 5 {
                    usage.is_running = true;
                }
                self.cache.insert(
                    conv_id,
                    CachedTranscript {
                        file_len,
                        mtime_secs,
                        usage,
                    },
                );
                changed = true;
            }
            }
        }

        if changed || self.snapshot.active.is_none() {
            self.rebuild_snapshot(preferred_session_id, now_secs);
        }
        changed
    }

    fn rebuild_snapshot(&mut self, preferred_session_id: Option<&str>, now_secs: u64) {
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

        list.truncate(8);
        // Prune stale cached transcripts beyond the top 8 to bound memory.
        if self.cache.len() > 8 {
            let keep: std::collections::HashSet<String> =
                list.iter().map(|u| u.conversation_id.clone()).collect();
            self.cache.retain(|id, _| keep.contains(id));
            self.cache.shrink_to_fit();
        }
        self.snapshot = AgyUsageSnapshot {
            active,
            recent: list,
            rolling_5h_tokens,
            rolling_5h_with_cache,
            rolling_24h_tokens,
        };
    }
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
    let mut s: String = line.chars().take(54).collect();
    if line.chars().count() > 54 {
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
    let short_id: String = conv_id.chars().take(8).collect();
    let mut usage = AgyConversationUsage {
        conversation_id: conv_id.to_string(),
        title: String::new(),
        model: String::new(),
        context_tokens: 0,
        context_limit: 1_000_000,
        total_input: 0,
        total_cache_read: 0,
        total_output: 0,
        turns: 0,
        recent_tokens_1m: 0,
        is_running: false,
        updated_unix_secs: mtime_secs,
    };

    if !parse_transcript_into(path, 0, now_secs, &mut usage) || usage.turns == 0 {
        return None;
    }

    if usage.title.is_empty() {
        usage.title = short_id;
    }
    if usage.model.is_empty() {
        usage.model = "agy".to_string();
    }
    usage.context_limit = model_context_limit(&usage.model);
    Some(usage)
}

fn parse_transcript_into(
    path: &Path,
    start_offset: u64,
    now_secs: u64,
    usage: &mut AgyConversationUsage,
) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    if start_offset > 0 && file.seek(SeekFrom::Start(start_offset)).is_err() {
        return false;
    }
    let mut reader = BufReader::new(file);
    let mut line = String::new();

    while reader.read_line(&mut line).unwrap_or(0) > 0 {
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
            usage.recent_tokens_1m += inp + out;
        }
    }
    true
}

/// Known context window limits by model prefix.
pub fn model_context_limit(model: &str) -> u64 {
    let m = model.to_ascii_lowercase();
    if m.contains("claude") {
        200_000
    } else if m.contains("gpt-5") || m.contains("o3") || m.contains("o4") {
        400_000
    } else {
        // Gemini 2.5 / 3 / 4 family default 1M context window.
        1_000_000
    }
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

/// Minimal UTC RFC3339 (`YYYY-MM-DDTHH:MM:SSZ`) -> unix seconds parser (no chrono dep needed).
fn parse_rfc3339_unix(s: &str) -> Option<u64> {
    if s.len() < 19 {
        return None;
    }
    let year: i64 = s.get(0..4)?.parse().ok()?;
    let month: i64 = s.get(5..7)?.parse().ok()?;
    let day: i64 = s.get(8..10)?.parse().ok()?;
    let hour: i64 = s.get(11..13)?.parse().ok()?;
    let min: i64 = s.get(14..16)?.parse().ok()?;
    let sec: i64 = s.get(17..19)?.parse().ok()?;

    // Howard Hinnant civil-from-days inverse algorithm.
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let total = days * 86400 + hour * 3600 + min * 60 + sec;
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
        let active = snap.active.as_ref().expect("should detect active agy conversation");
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

        let gem = snap.five_hour_for_model(Some("gemini-4-neon-medium")).unwrap();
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
}
