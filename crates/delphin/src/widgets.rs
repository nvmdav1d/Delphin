//! Extensible widget system: built-in macOS hardware/git/clock/agy widgets + custom `[[widget]]` commands.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use delphin_config::{WidgetConfig, WidgetKind};
use delphin_term::parse_hex_color;
use gpui::Hsla;
use serde::Deserialize;

#[derive(Debug, Clone)]
pub struct WidgetValue {
    pub text: String,
    pub detail: Option<String>,
    pub percent: Option<f32>,
    pub color: Option<Hsla>,
    /// Multi-line output lines (up to 12) for `WidgetDisplayMode::Log` panels.
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct MemoryBreakdown {
    pub total_gb: f32,
    pub used_gb: f32,
    pub active_gb: f32,
    pub wired_gb: f32,
    pub compressed_gb: f32,
    pub free_gb: f32,
    pub delphin_mb: f32,
    pub agy_mb: f32,
    pub agy_procs: usize,
}

#[derive(Debug, Clone, Default)]
pub struct CpuBreakdown {
    pub total_percent: f32,
    pub user_percent: f32,
    pub system_percent: f32,
    pub idle_percent: f32,
    pub cores: usize,
    pub load_avg: [f64; 3],
}

struct HwSample {
    cpu: Option<CpuBreakdown>,
    prev_cpu: Option<(u64, u64, u64, u64)>,
    mem: Option<MemoryBreakdown>,
    git: Option<Option<(String, String)>>,
    need_cpu: bool,
    need_mem: bool,
    detailed_mem: bool,
}

/// Holds live values and expanded breakdowns for hardware, git, clock, and custom command widgets.
pub struct WidgetManager {
    prev_cpu: Option<(u64, u64, u64, u64)>, // user, system, idle, nice
    pub cpu: CpuBreakdown,
    pub mem: MemoryBreakdown,
    pub cpu_history: VecDeque<f32>,
    pub mem_history: VecDeque<f32>,
    pub git_branch: Option<String>,
    pub git_repo_root: Option<String>,
    pub clock_text: String,
    pub clock_full: String,
    last_hw_sample: Instant,
    hw_in_flight: Arc<AtomicBool>,
    hw_tx: smol::channel::Sender<HwSample>,
    hw_rx: smol::channel::Receiver<HwSample>,
    custom_values: HashMap<String, WidgetValue>,
    custom_last_run: HashMap<String, Instant>,
    custom_in_flight: Arc<Mutex<HashSet<String>>>,
    custom_tx: smol::channel::Sender<(String, WidgetValue)>,
    pub custom_rx: smol::channel::Receiver<(String, WidgetValue)>,
}

impl Default for WidgetManager {
    fn default() -> Self {
        Self::new()
    }
}

impl WidgetManager {
    pub fn new() -> Self {
        let (custom_tx, custom_rx) = smol::channel::unbounded();
        let (hw_tx, hw_rx) = smol::channel::unbounded();
        let (hhmm, full) = local_time_strings();
        Self {
            prev_cpu: None,
            cpu: CpuBreakdown {
                cores: cpu_core_count(),
                ..CpuBreakdown::default()
            },
            mem: MemoryBreakdown::default(),
            cpu_history: VecDeque::with_capacity(20),
            mem_history: VecDeque::with_capacity(20),
            git_branch: None,
            git_repo_root: None,
            clock_text: hhmm,
            clock_full: full,
            last_hw_sample: Instant::now() - Duration::from_secs(10),
            hw_in_flight: Arc::new(AtomicBool::new(false)),
            hw_tx,
            hw_rx,
            custom_values: HashMap::new(),
            custom_last_run: HashMap::new(),
            custom_in_flight: Arc::new(Mutex::new(HashSet::new())),
            custom_tx,
            custom_rx,
        }
    }

    pub fn apply_custom_result(&mut self, id: String, val: WidgetValue) {
        self.custom_values.insert(id, val);
    }

    pub fn force_refresh_custom(&mut self, id: &str) {
        self.custom_last_run.remove(id);
    }

    /// Immediately re-sample built-in hardware/git/clock widgets and launch any due custom widgets.
    pub fn tick_now(
        &mut self,
        widgets: &[WidgetConfig],
        active_cwd: Option<&str>,
        detailed_mem: bool,
    ) -> bool {
        self.last_hw_sample = Instant::now() - Duration::from_secs(10);
        self.tick(widgets, active_cwd, detailed_mem)
    }

    /// Called on the background tick. Drains completed background samples, refreshes
    /// built-in metrics off the UI thread (throttled to ~2s), and schedules custom commands.
    pub fn tick(
        &mut self,
        widgets: &[WidgetConfig],
        active_cwd: Option<&str>,
        detailed_mem: bool,
    ) -> bool {
        let mut changed = false;

        while let Ok(sample) = self.hw_rx.try_recv() {
            if let Some(prev_cpu) = sample.prev_cpu {
                self.prev_cpu = Some(prev_cpu);
            }
            if let Some(cpu) = sample.cpu {
                let prev_cpu_pct = self.cpu.total_percent.round() as u32;
                if self.cpu_history.len() >= 20 {
                    self.cpu_history.pop_front();
                }
                self.cpu_history
                    .push_back((cpu.total_percent / 100.0).clamp(0.0, 1.0));
                if sample.need_cpu && (cpu.total_percent.round() as u32) != prev_cpu_pct {
                    changed = true;
                }
                self.cpu = cpu;
            }
            if let Some(mut mem) = sample.mem {
                if !sample.detailed_mem {
                    mem.delphin_mb = self.mem.delphin_mb;
                    mem.agy_mb = self.mem.agy_mb;
                    mem.agy_procs = self.mem.agy_procs;
                }
                let prev_mem_tenths = (self.mem.used_gb * 10.0).round() as u32;
                let prev_delphin_mb = self.mem.delphin_mb.round() as u32;
                let prev_agy_mb = self.mem.agy_mb.round() as u32;
                if mem.total_gb > 0.0 {
                    if self.mem_history.len() >= 20 {
                        self.mem_history.pop_front();
                    }
                    self.mem_history
                        .push_back((mem.used_gb / mem.total_gb).clamp(0.0, 1.0));
                }
                if sample.need_mem
                    && ((mem.used_gb * 10.0).round() as u32 != prev_mem_tenths
                        || (sample.detailed_mem
                            && ((mem.delphin_mb.round() as u32) != prev_delphin_mb
                                || (mem.agy_mb.round() as u32) != prev_agy_mb)))
                {
                    changed = true;
                }
                self.mem = mem;
            }
            if let Some(next_git) = sample.git {
                let (next_branch, next_root) = match next_git {
                    Some((b, r)) => (Some(b), Some(r)),
                    None => (None, None),
                };
                if next_branch != self.git_branch || next_root != self.git_repo_root {
                    self.git_branch = next_branch;
                    self.git_repo_root = next_root;
                    changed = true;
                }
            }
        }

        // Refresh built-in hardware/clock/git every ~2s (hardware + git off the UI thread).
        if self.last_hw_sample.elapsed() >= Duration::from_secs(2) {
            self.last_hw_sample = Instant::now();
            let need_cpu = widgets
                .iter()
                .any(|w| w.enabled && w.kind == WidgetKind::Cpu);
            let need_mem = detailed_mem
                || widgets
                    .iter()
                    .any(|w| w.enabled && w.kind == WidgetKind::Memory);
            let need_git = widgets
                .iter()
                .any(|w| w.enabled && w.kind == WidgetKind::Git);
            let need_clock = widgets
                .iter()
                .any(|w| w.enabled && w.kind == WidgetKind::Clock);

            if (need_cpu || need_mem || need_git) && !self.hw_in_flight.swap(true, Ordering::AcqRel)
            {
                let prev_cpu = self.prev_cpu;
                let cores = self.cpu.cores;
                let cwd = active_cwd.map(str::to_string);
                let tx = self.hw_tx.clone();
                let inflight = self.hw_in_flight.clone();
                let _ = std::thread::Builder::new()
                    .name("delphin-hw".into())
                    .stack_size(128 * 1024)
                    .spawn(move || {
                        let (next_cpu, next_prev_cpu) = if need_cpu || need_mem {
                            let mut cpu = CpuBreakdown {
                                cores,
                                load_avg: read_load_avg(),
                                ..CpuBreakdown::default()
                            };
                            let mut next_prev = prev_cpu;
                            if let Some((u, s, i, n)) = read_macos_cpu_ticks() {
                                if let Some((pu, ps, pi, pn)) = prev_cpu {
                                    let du = u.saturating_sub(pu);
                                    let ds = s.saturating_sub(ps);
                                    let di = i.saturating_sub(pi);
                                    let dn = n.saturating_sub(pn);
                                    let dt = du + ds + di + dn;
                                    if dt > 0 {
                                        let f = 100.0 / dt as f64;
                                        cpu.user_percent =
                                            ((du + dn) as f64 * f).clamp(0.0, 100.0) as f32;
                                        cpu.system_percent =
                                            (ds as f64 * f).clamp(0.0, 100.0) as f32;
                                        cpu.idle_percent = (di as f64 * f).clamp(0.0, 100.0) as f32;
                                        cpu.total_percent =
                                            ((du + ds + dn) as f64 * f).clamp(0.0, 100.0) as f32;
                                    }
                                }
                                next_prev = Some((u, s, i, n));
                            }
                            (Some(cpu), next_prev)
                        } else {
                            (None, None)
                        };

                        let next_mem = if need_cpu || need_mem {
                            read_macos_memory_breakdown().map(|mut m| {
                                if detailed_mem {
                                    let (delphin_mb, agy_mb, agy_procs) = read_process_memory_mb();
                                    m.delphin_mb = delphin_mb;
                                    m.agy_mb = agy_mb;
                                    m.agy_procs = agy_procs;
                                }
                                m
                            })
                        } else {
                            None
                        };

                        let next_git = if need_git {
                            Some(cwd.as_deref().and_then(|c| detect_git_info(Path::new(c))))
                        } else {
                            None
                        };

                        let _ = tx.try_send(HwSample {
                            cpu: next_cpu,
                            prev_cpu: next_prev_cpu,
                            mem: next_mem,
                            git: next_git,
                            need_cpu,
                            need_mem,
                            detailed_mem,
                        });
                        inflight.store(false, Ordering::Release);
                    });
            }
            if need_clock {
                let (next_clock, next_full) = local_time_strings();
                if next_clock != self.clock_text || next_full != self.clock_full {
                    self.clock_text = next_clock;
                    self.clock_full = next_full;
                    changed = true;
                }
            }
        }

        // Trigger due custom command widgets on background threads.
        for w in widgets {
            if !w.enabled || w.kind != WidgetKind::Command {
                continue;
            }
            let Some(ref cmd) = w.command else {
                continue;
            };
            let interval = Duration::from_secs(w.interval_secs.max(1));
            let due = self
                .custom_last_run
                .get(&w.id)
                .is_none_or(|t| t.elapsed() >= interval);
            if !due {
                continue;
            }
            {
                let Ok(mut inflight) = self.custom_in_flight.lock() else {
                    continue;
                };
                if !inflight.insert(w.id.clone()) {
                    continue;
                }
            }
            self.custom_last_run.insert(w.id.clone(), Instant::now());
            let id = w.id.clone();
            let cmd = cmd.clone();
            let cwd = active_cwd.map(str::to_string);
            let tx = self.custom_tx.clone();
            let inflight = self.custom_in_flight.clone();

            let _ = std::thread::Builder::new()
                .name("delphin-widget".into())
                .stack_size(128 * 1024)
                .spawn(move || {
                    let val = match execute_widget_command(
                        &cmd,
                        cwd.as_deref(),
                        Duration::from_secs(5),
                    ) {
                        Ok(val) => val,
                        Err(msg) => WidgetValue {
                            text: if msg == "No output" { "--" } else { "err" }.to_string(),
                            detail: Some(msg.clone()),
                            percent: None,
                            color: if msg == "No output" {
                                None
                            } else {
                                Some(delphin_term::hex(0xf38ba8))
                            },
                            lines: vec![msg],
                        },
                    };
                    let _ = tx.try_send((id.clone(), val));
                    if let Ok(mut set) = inflight.lock() {
                        set.remove(&id);
                    }
                });
        }

        changed
    }

    pub fn value_for(&self, w: &WidgetConfig) -> Option<WidgetValue> {
        let override_color = w.color.as_deref().and_then(parse_hex_color);
        let mem_pct = if self.mem.total_gb > 0.0 {
            (self.mem.used_gb / self.mem.total_gb * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let mut val = match w.kind {
            WidgetKind::Cpu => Some(WidgetValue {
                text: format!("{:.0}%", self.cpu.total_percent),
                detail: Some(format!(
                    "{} cores · load {:.2}",
                    self.cpu.cores, self.cpu.load_avg[0]
                )),
                percent: Some((self.cpu.total_percent / 100.0).clamp(0.0, 1.0)),
                color: Some(usage_color(self.cpu.total_percent / 100.0)),
                lines: Vec::new(),
            }),
            WidgetKind::Memory => Some(WidgetValue {
                text: format!("{:.1}/{:.0}G", self.mem.used_gb, self.mem.total_gb),
                detail: Some(format!("{mem_pct:.0}% RAM · click for breakdown")),
                percent: Some((mem_pct / 100.0).clamp(0.0, 1.0)),
                color: Some(usage_color(mem_pct / 100.0)),
                lines: Vec::new(),
            }),
            WidgetKind::Git => Some(match self.git_branch.as_ref() {
                Some(b) => WidgetValue {
                    text: b.clone(),
                    detail: self.git_repo_root.clone(),
                    percent: None,
                    color: Some(delphin_term::hex(0xcba6f7)),
                    lines: Vec::new(),
                },
                None => WidgetValue {
                    text: "no repo".to_string(),
                    detail: Some("Open a git directory".to_string()),
                    percent: None,
                    color: None,
                    lines: Vec::new(),
                },
            }),
            WidgetKind::Clock => Some(WidgetValue {
                text: self.clock_text.clone(),
                detail: Some(self.clock_full.clone()),
                percent: None,
                color: None,
                lines: Vec::new(),
            }),
            WidgetKind::Command => Some(self.custom_values.get(&w.id).cloned().unwrap_or_else(
                || WidgetValue {
                    text: "…".to_string(),
                    detail: Some("Running…".to_string()),
                    percent: None,
                    color: None,
                    lines: vec!["Running…".to_string()],
                },
            )),
            WidgetKind::AgyTokens => None, // rendered directly from AgyUsageSnapshot
        }?;
        if override_color.is_some() {
            val.color = override_color;
        }
        Some(val)
    }

    pub fn sample_hardware(&mut self, include_per_process: bool) {
        if let Some((u, s, i, n)) = read_macos_cpu_ticks() {
            if let Some((pu, ps, pi, pn)) = self.prev_cpu {
                let du = u.saturating_sub(pu);
                let ds = s.saturating_sub(ps);
                let di = i.saturating_sub(pi);
                let dn = n.saturating_sub(pn);
                let dt = du + ds + di + dn;
                if dt > 0 {
                    let f = 100.0 / dt as f64;
                    self.cpu.user_percent = ((du + dn) as f64 * f).clamp(0.0, 100.0) as f32;
                    self.cpu.system_percent = (ds as f64 * f).clamp(0.0, 100.0) as f32;
                    self.cpu.idle_percent = (di as f64 * f).clamp(0.0, 100.0) as f32;
                    self.cpu.total_percent = ((du + ds + dn) as f64 * f).clamp(0.0, 100.0) as f32;
                    if self.cpu_history.len() >= 20 {
                        self.cpu_history.pop_front();
                    }
                    self.cpu_history
                        .push_back((self.cpu.total_percent / 100.0).clamp(0.0, 1.0));
                }
            }
            self.prev_cpu = Some((u, s, i, n));
        }
        self.cpu.load_avg = read_load_avg();

        if let Some(mut mem) = read_macos_memory_breakdown() {
            if include_per_process {
                let (delphin_mb, agy_mb, agy_procs) = read_process_memory_mb();
                mem.delphin_mb = delphin_mb;
                mem.agy_mb = agy_mb;
                mem.agy_procs = agy_procs;
            } else {
                mem.delphin_mb = self.mem.delphin_mb;
                mem.agy_mb = self.mem.agy_mb;
                mem.agy_procs = self.mem.agy_procs;
            }
            if mem.total_gb > 0.0 {
                if self.mem_history.len() >= 20 {
                    self.mem_history.pop_front();
                }
                self.mem_history
                    .push_back((mem.used_gb / mem.total_gb).clamp(0.0, 1.0));
            }
            self.mem = mem;
        }
    }
}

pub fn usage_color_for(ratio: f32, is_light: bool) -> Hsla {
    if is_light {
        if ratio >= 0.85 {
            delphin_term::hex(0xd20f39) // accessible red on light
        } else if ratio >= 0.65 {
            delphin_term::hex(0xdf8e1d) // accessible amber on light
        } else {
            delphin_term::hex(0x40a02b) // accessible green on light
        }
    } else if ratio >= 0.85 {
        delphin_term::hex(0xf38ba8) // red
    } else if ratio >= 0.65 {
        delphin_term::hex(0xfab387) // orange
    } else {
        delphin_term::hex(0xa6e3a1) // green
    }
}

pub fn usage_color(ratio: f32) -> Hsla {
    usage_color_for(ratio, false)
}

#[derive(Deserialize)]
struct CustomJsonOutput {
    text: String,
    #[serde(default)]
    detail: Option<String>,
    #[serde(default)]
    percent: Option<f32>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default)]
    lines: Vec<String>,
}

/// Extract an embedded percentage (e.g. `87%` or `42.5%`) from plain text if present.
fn extract_inline_percent(text: &str) -> Option<f32> {
    let pct_idx = text.find('%')?;
    let prefix = &text[..pct_idx];
    let start = prefix
        .rfind(|c: char| !c.is_ascii_digit() && c != '.')
        .map(|i| i + 1)
        .unwrap_or(0);
    let num: f32 = prefix[start..].parse().ok()?;
    Some((num / 100.0).clamp(0.0, 1.0))
}

/// Parse custom command stdout: either JSON `{"text","detail","percent","color","lines"}`
/// or plain text (first line as `text`, up to 12 lines stored in `lines`, auto-detects `NN%`).
pub fn parse_command_output(stdout: &str) -> Option<WidgetValue> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('{')
        && let Ok(parsed) = serde_json::from_str::<CustomJsonOutput>(trimmed)
    {
        return Some(WidgetValue {
            text: parsed.text,
            detail: parsed.detail,
            percent: parsed.percent.map(|p| {
                if p > 1.0 {
                    (p / 100.0).clamp(0.0, 1.0)
                } else {
                    p.clamp(0.0, 1.0)
                }
            }),
            color: parsed.color.as_deref().and_then(parse_hex_color),
            lines: parsed.lines.into_iter().take(12).collect(),
        });
    }
    let lines: Vec<String> = trimmed
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .take(12)
        .map(str::to_string)
        .collect();
    let first_line = lines.first()?.trim();
    let detail = if lines.len() > 1 {
        Some(format!("{} lines", lines.len()))
    } else {
        None
    };
    Some(WidgetValue {
        text: first_line.to_string(),
        detail,
        percent: extract_inline_percent(first_line),
        color: None,
        lines,
    })
}

/// Build `/bin/sh -c <cmd>` with Homebrew and user-local bin directories on `PATH`
/// so custom widgets work when Delphin is launched from Finder/Dock.
fn widget_shell_command(cmd: &str, cwd: Option<&str>) -> std::process::Command {
    let mut proc = std::process::Command::new("/bin/sh");
    proc.args(["-c", cmd]);
    if let Some(dir) = cwd {
        proc.current_dir(dir);
    }

    let current_path = std::env::var("PATH").unwrap_or_default();
    let mut entries: Vec<String> = Vec::new();
    let mut push_unique = |p: String| {
        if !p.is_empty() && !entries.contains(&p) {
            entries.push(p);
        }
    };

    for dir in [
        "/opt/homebrew/bin",
        "/opt/homebrew/sbin",
        "/usr/local/bin",
        "/usr/local/sbin",
    ] {
        push_unique(dir.to_string());
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home = std::path::PathBuf::from(home);
        for rel in [".cargo/bin", ".local/bin", "bin"] {
            push_unique(home.join(rel).to_string_lossy().into_owned());
        }
    }
    for part in current_path.split(':') {
        push_unique(part.to_string());
    }
    proc.env("PATH", entries.join(":"));
    proc
}

/// Execute a custom widget shell command with a hard timeout so non-exiting
/// commands (e.g., `lavat`, `top`, `tail -f`) cannot wedge the widget or leak threads.
fn execute_widget_command(
    cmd: &str,
    cwd: Option<&str>,
    timeout: Duration,
) -> Result<WidgetValue, String> {
    use std::io::Read;
    use std::process::Stdio;

    const MAX_WIDGET_BYTES: u64 = 256 * 1024;
    let mut proc = widget_shell_command(cmd, cwd);
    proc.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = proc.spawn().map_err(|e| format!("Failed to run: {e}"))?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let (status, stdout_bytes, stderr_bytes) = std::thread::scope(|s| {
        let out_handle = s.spawn(move || {
            let mut buf = Vec::new();
            if let Some(out) = stdout_pipe {
                let _ = out.take(MAX_WIDGET_BYTES).read_to_end(&mut buf);
            }
            buf
        });
        let err_handle = s.spawn(move || {
            let mut buf = Vec::new();
            if let Some(err) = stderr_pipe {
                let _ = err.take(MAX_WIDGET_BYTES).read_to_end(&mut buf);
            }
            buf
        });

        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break Ok(st),
                Ok(None) => {
                    if start.elapsed() >= timeout {
                        let _ = child.kill();
                        let _ = child.wait();
                        break Err(format!("Timed out after {}s", timeout.as_secs()));
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(e) => break Err(format!("Wait error: {e}")),
            }
        };

        let stdout_bytes = out_handle.join().unwrap_or_default();
        let stderr_bytes = err_handle.join().unwrap_or_default();
        (status, stdout_bytes, stderr_bytes)
    });

    let status = status?;
    let stdout = String::from_utf8_lossy(&stdout_bytes);
    if let Some(val) = parse_command_output(&stdout) {
        return Ok(val);
    }
    let stderr = String::from_utf8_lossy(&stderr_bytes);
    let err_line = stderr.lines().next().unwrap_or("").trim();
    if !err_line.is_empty() {
        Err(err_line.to_string())
    } else if !status.success() {
        Err(format!("Exit {}", status.code().unwrap_or(1)))
    } else {
        Err("No output".to_string())
    }
}

/// Run a custom widget shell command once synchronously (call on a background thread for live preview).
pub fn run_widget_command_once(cmd: &str, cwd: Option<&str>) -> Result<WidgetValue, String> {
    execute_widget_command(cmd, cwd, Duration::from_secs(5))
}

/// Walk up from `dir` to find `.git/HEAD` (or `.git` worktree file) and return `(branch_or_sha, repo_root)`.
pub fn detect_git_info(dir: &Path) -> Option<(String, String)> {
    let mut cur = Some(dir);
    while let Some(p) = cur {
        let dot_git = p.join(".git");
        let head_path = if dot_git.is_file() {
            std::fs::read_to_string(&dot_git).ok().and_then(|s| {
                s.trim()
                    .strip_prefix("gitdir:")
                    .map(|g| p.join(g.trim()).join("HEAD"))
            })
        } else {
            Some(dot_git.join("HEAD"))
        };
        if let Some(head) = head_path
            && let Ok(raw) = std::fs::read_to_string(&head)
        {
            let line = raw.trim();
            let root = p.to_string_lossy().into_owned();
            if let Some(branch) = line.strip_prefix("ref: refs/heads/") {
                return Some((branch.to_string(), root));
            }
            if line.len() >= 7 {
                return Some((line[..7].to_string(), root));
            }
        }
        cur = p.parent();
    }
    None
}

fn local_time_strings() -> (String, String) {
    let mut t: libc::time_t = 0;
    unsafe {
        libc::time(&mut t);
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        let hhmm = format!("{:02}:{:02}", tm.tm_hour, tm.tm_min);
        let days = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        let months = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let day = days.get(tm.tm_wday as usize).copied().unwrap_or("");
        let mon = months.get(tm.tm_mon as usize).copied().unwrap_or("");
        let full = format!(
            "{day} {:02} {mon} {} · {:02}:{:02}",
            tm.tm_mday,
            tm.tm_year + 1900,
            tm.tm_hour,
            tm.tm_min,
        );
        (hhmm, full)
    }
}

fn cpu_core_count() -> usize {
    let n = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
    n.max(1) as usize
}

fn read_load_avg() -> [f64; 3] {
    let mut avg = [0.0f64; 3];
    unsafe {
        libc::getloadavg(avg.as_mut_ptr(), 3);
    }
    avg
}

#[cfg(target_os = "macos")]
fn read_macos_cpu_ticks() -> Option<(u64, u64, u64, u64)> {
    const HOST_CPU_LOAD_INFO: i32 = 3;
    const HOST_CPU_LOAD_INFO_COUNT: u32 = 4;

    unsafe extern "C" {
        fn mach_host_self() -> u32;
        fn host_statistics(
            host_priv: u32,
            flavor: i32,
            host_info_out: *mut u32,
            host_info_out_cnt: *mut u32,
        ) -> i32;
    }

    let mut info = [0u32; 4]; // user, system, idle, nice
    let mut count = HOST_CPU_LOAD_INFO_COUNT;
    let kr = unsafe {
        host_statistics(
            mach_host_self(),
            HOST_CPU_LOAD_INFO,
            info.as_mut_ptr(),
            &mut count,
        )
    };
    if kr != 0 {
        return None;
    }
    Some((
        info[0] as u64,
        info[1] as u64,
        info[2] as u64,
        info[3] as u64,
    ))
}

#[cfg(not(target_os = "macos"))]
fn read_macos_cpu_ticks() -> Option<(u64, u64, u64, u64)> {
    None
}

#[cfg(target_os = "macos")]
fn read_macos_memory_breakdown() -> Option<MemoryBreakdown> {
    const HOST_VM_INFO64: i32 = 4;
    const HOST_VM_INFO64_COUNT: u32 = 38;

    #[repr(C)]
    #[derive(Default)]
    struct VmStat64 {
        free_count: u32,
        active_count: u32,
        inactive_count: u32,
        wire_count: u32,
        zero_fill_count: u64,
        reactivations: u64,
        pageins: u64,
        pageouts: u64,
        faults: u64,
        cow_faults: u64,
        lookups: u64,
        hits: u64,
        purges: u64,
        purgeable_count: u32,
        speculative_count: u32,
        decompressions: u64,
        compressions: u64,
        swapins: u64,
        swapouts: u64,
        compressor_page_count: u32,
        throttled_count: u32,
        external_page_count: u32,
        internal_page_count: u32,
        total_uncompressed_pages_in_compressor: u64,
    }

    unsafe extern "C" {
        fn mach_host_self() -> u32;
        fn host_statistics64(
            host_priv: u32,
            flavor: i32,
            host_info_out: *mut VmStat64,
            host_info_out_cnt: *mut u32,
        ) -> i32;
    }

    let mut total_bytes: u64 = 0;
    let mut len = std::mem::size_of::<u64>();
    let name = b"hw.memsize\0";
    let rc = unsafe {
        libc::sysctlbyname(
            name.as_ptr().cast(),
            (&mut total_bytes as *mut u64).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 || total_bytes == 0 {
        return None;
    }

    let mut vm = VmStat64::default();
    let mut count = HOST_VM_INFO64_COUNT;
    let kr = unsafe { host_statistics64(mach_host_self(), HOST_VM_INFO64, &mut vm, &mut count) };
    if kr != 0 {
        return None;
    }

    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as f64;
    let gb = 1024.0 * 1024.0 * 1024.0;
    let to_gb = |pages: u32| (pages as f64 * page_size / gb) as f32;

    let active_gb = to_gb(vm.active_count);
    let wired_gb = to_gb(vm.wire_count);
    let compressed_gb = to_gb(vm.compressor_page_count);
    let used_gb = active_gb + wired_gb + compressed_gb;
    let total_gb = (total_bytes as f64 / gb) as f32;
    let free_gb = (total_gb - used_gb).max(0.0);

    Some(MemoryBreakdown {
        total_gb,
        used_gb,
        active_gb,
        wired_gb,
        compressed_gb,
        free_gb,
        delphin_mb: 0.0,
        agy_mb: 0.0,
        agy_procs: 0,
    })
}

#[cfg(not(target_os = "macos"))]
fn read_macos_memory_breakdown() -> Option<MemoryBreakdown> {
    None
}

/// Measure live RSS memory (in MB) for Delphin itself and all running `agy` / Antigravity processes
/// using macOS `libproc` (`proc_listallpids`, `proc_pidpath`, `proc_pidinfo`).
#[cfg(target_os = "macos")]
fn read_process_memory_mb() -> (f32, f32, usize) {
    const PROC_PIDTASKINFO: libc::c_int = 4;

    #[repr(C)]
    #[derive(Default)]
    struct ProcTaskInfo {
        pti_virtual_size: u64,
        pti_resident_size: u64,
        pti_total_user: u64,
        pti_total_system: u64,
        pti_threads_user: u64,
        pti_threads_system: u64,
        pti_policy: i32,
        pti_faults: i32,
        pti_pageins: i32,
        pti_cow_faults: i32,
        pti_messages_sent: i32,
        pti_messages_received: i32,
        pti_syscalls_mach: i32,
        pti_syscalls_unix: i32,
        pti_csw: i32,
        pti_threadnum: i32,
        pti_numrunning: i32,
        pti_priority: i32,
    }

    unsafe extern "C" {
        fn proc_listallpids(buffer: *mut libc::c_void, buffersize: libc::c_int) -> libc::c_int;
        fn proc_pidpath(
            pid: libc::c_int,
            buffer: *mut libc::c_void,
            buffersize: u32,
        ) -> libc::c_int;
        fn proc_pidinfo(
            pid: libc::c_int,
            flavor: libc::c_int,
            arg: u64,
            buffer: *mut libc::c_void,
            buffersize: libc::c_int,
        ) -> libc::c_int;
    }

    let rss_mb = |pid: libc::c_int| -> f32 {
        let mut info = ProcTaskInfo::default();
        let sz = std::mem::size_of::<ProcTaskInfo>() as libc::c_int;
        let ret = unsafe {
            proc_pidinfo(
                pid,
                PROC_PIDTASKINFO,
                0,
                (&mut info as *mut ProcTaskInfo).cast(),
                sz,
            )
        };
        if ret == sz {
            info.pti_resident_size as f32 / (1024.0 * 1024.0)
        } else {
            0.0
        }
    };

    let self_pid = std::process::id() as libc::c_int;
    let delphin_mb = rss_mb(self_pid);

    let mut pids = vec![0i32; 2048];
    let count = unsafe {
        proc_listallpids(
            pids.as_mut_ptr().cast(),
            (pids.len() * std::mem::size_of::<i32>()) as libc::c_int,
        )
    };
    if count <= 0 {
        return (delphin_mb, 0.0, 0);
    }

    let mut agy_mb = 0.0f32;
    let mut agy_procs = 0usize;
    let mut path_buf = [0u8; 1024];

    for &pid in pids.iter().take((count as usize).min(pids.len())) {
        if pid <= 0 {
            continue;
        }
        let plen =
            unsafe { proc_pidpath(pid, path_buf.as_mut_ptr().cast(), path_buf.len() as u32) };
        if plen <= 0 {
            continue;
        }
        let path_str = String::from_utf8_lossy(&path_buf[..(plen as usize).min(path_buf.len())])
            .to_ascii_lowercase();
        if path_str.contains("/agy") || path_str.contains("antigravity") {
            let mb = rss_mb(pid);
            if mb > 0.0 {
                agy_mb += mb;
                agy_procs += 1;
            }
        }
    }

    (delphin_mb, agy_mb, agy_procs)
}

#[cfg(not(target_os = "macos"))]
fn read_process_memory_mb() -> (f32, f32, usize) {
    (0.0, 0.0, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_and_json_custom_widget_outputs() {
        let plain = parse_command_output("  87%\nsecond line").unwrap();
        assert_eq!(plain.text, "87%");
        assert!((plain.percent.unwrap() - 0.87).abs() < 0.001);
        assert_eq!(plain.lines.len(), 2);

        let no_pct = parse_command_output("main\n").unwrap();
        assert_eq!(no_pct.text, "main");
        assert!(no_pct.percent.is_none());

        let json = parse_command_output(
            r##"{"text":"87%","detail":"Charging","percent":87,"color":"#a6e3a1"}"##,
        )
        .unwrap();
        assert_eq!(json.text, "87%");
        assert_eq!(json.detail.as_deref(), Some("Charging"));
        assert!((json.percent.unwrap() - 0.87).abs() < 0.001);
        assert!(json.color.is_some());
    }
}
