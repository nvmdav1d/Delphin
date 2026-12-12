//! Central `AgentRegistry` tracking per-pane agent state across all tabs and splits.

use std::collections::HashMap;
use std::os::fd::RawFd;
use std::time::Duration;

use delphin_ipc::{AgentHookEvent, AgentKind};

use crate::detect::inspect_foreground;
use crate::state::{AgentSession, AgentState};

/// Notification trigger emitted by `AgentRegistry` when a pane enters `NeedsInput` or `Done`.
#[derive(Debug, Clone)]
pub struct AgentAlert {
    pub pane_id: String,
    pub agent: AgentKind,
    pub state: AgentState,
    pub cwd: Option<String>,
    pub message: Option<String>,
}

#[derive(Default)]
pub struct AgentRegistry {
    sessions: HashMap<String, AgentSession>,
}

impl AgentRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, pane_id: &str) -> Option<&AgentSession> {
        self.sessions.get(pane_id)
    }

    pub fn sessions(&self) -> Vec<&AgentSession> {
        let mut list: Vec<&AgentSession> = self.sessions.values().collect();
        list.sort_by_key(|s| s.started_at);
        list
    }

    /// Number of agents currently waiting for user input (drives the macOS Dock badge).
    pub fn waiting_count(&self) -> usize {
        self.sessions
            .values()
            .filter(|s| s.state == AgentState::NeedsInput)
            .count()
    }

    /// Return `(working, needs_input, done)` counts across all tracked agent sessions.
    pub fn counts(&self) -> (usize, usize, usize) {
        let mut working = 0usize;
        let mut needs_input = 0usize;
        let mut done = 0usize;
        for s in self.sessions.values() {
            match s.state {
                AgentState::Working | AgentState::Detected => working += 1,
                AgentState::NeedsInput => needs_input += 1,
                AgentState::Done => done += 1,
            }
        }
        (working, needs_input, done)
    }

    /// Cycle to the next pane needing attention (`NeedsInput`, falling back to `Done`).
    pub fn next_waiting_pane(&self, after_pane_id: Option<&str>) -> Option<String> {
        let ordered = self.sessions();
        let mut candidates: Vec<&str> = ordered
            .iter()
            .filter(|s| s.state == AgentState::NeedsInput)
            .map(|s| s.pane_id.as_str())
            .collect();
        if candidates.is_empty() {
            candidates = ordered
                .iter()
                .filter(|s| s.state == AgentState::Done)
                .map(|s| s.pane_id.as_str())
                .collect();
        }
        if candidates.is_empty() {
            return None;
        }
        if let Some(cur) = after_pane_id
            && let Some(pos) = candidates.iter().position(|&id| id == cur)
        {
            return Some(candidates[(pos + 1) % candidates.len()].to_string());
        }
        Some(candidates[0].to_string())
    }

    pub fn remove_pane(&mut self, pane_id: &str) {
        self.sessions.remove(pane_id);
    }

    /// Pre-register an agent session launched directly from Delphin UI (e.g. Resume modal or Launcher)
    /// so the tab title and sidebar show the agent immediately before the first background poll.
    pub fn register_launched(&mut self, pane_id: String, agent: AgentKind, cwd: Option<String>) {
        self.sessions
            .entry(pane_id.clone())
            .or_insert_with(|| AgentSession::new(pane_id, agent, cwd));
    }

    /// Poll a pane's PTY fd (Layer 1). Returns `true` if registry state changed.
    pub fn poll_pane(&mut self, pane_id: &str, raw_fd: RawFd, cwd: Option<String>) -> bool {
        let (detected, is_shell) = inspect_foreground(raw_fd);
        match detected {
            Some(kind) => {
                if let Some(sess) = self.sessions.get_mut(pane_id) {
                    sess.missed_polls = 0;
                    if let Some(c) = cwd {
                        sess.cwd = Some(c);
                    }
                    if !sess.hook_driven && sess.agent != kind {
                        sess.agent = kind;
                        sess.state = AgentState::Detected;
                        sess.last_activity = std::time::Instant::now();
                        return true;
                    }
                    sess.tick_idle(Duration::from_secs(6))
                } else {
                    self.sessions.insert(
                        pane_id.to_string(),
                        AgentSession::new(pane_id.to_string(), kind, cwd),
                    );
                    true
                }
            }
            None => {
                if let Some(sess) = self.sessions.get_mut(pane_id) {
                    if !sess.hook_driven {
                        // Allow newly-launched agents a brief startup window before expiring.
                        if sess.last_activity.elapsed() < Duration::from_secs(3) {
                            return false;
                        }
                        sess.missed_polls = sess.missed_polls.saturating_add(1);
                        if sess.missed_polls >= 3 || is_shell {
                            self.sessions.remove(pane_id);
                            return true;
                        }
                        return false;
                    }
                    if is_shell && sess.last_activity.elapsed() >= Duration::from_secs(3) {
                        sess.missed_polls = sess.missed_polls.saturating_add(1);
                        if sess.missed_polls >= 3 {
                            self.sessions.remove(pane_id);
                            return true;
                        }
                    }
                }
                false
            }
        }
    }

    pub fn on_output(&mut self, pane_id: &str) {
        if let Some(sess) = self.sessions.get_mut(pane_id) {
            sess.on_output();
        }
    }

    pub fn on_user_input(&mut self, pane_id: &str) {
        if let Some(sess) = self.sessions.get_mut(pane_id) {
            sess.on_user_input();
        }
    }

    pub fn on_attention(&mut self, pane_id: &str, message: Option<String>) -> Option<AgentAlert> {
        let sess = self.sessions.get_mut(pane_id)?;
        if sess.on_attention(message) {
            Some(AgentAlert {
                pane_id: sess.pane_id.clone(),
                agent: sess.agent,
                state: sess.state,
                cwd: sess.cwd.clone(),
                message: sess.last_message.clone(),
            })
        } else {
            None
        }
    }

    /// Apply a Layer 2 hook event arriving over `$DELPHIN_SOCK`.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_hook_event(
        &mut self,
        pane_id: String,
        agent: AgentKind,
        event: AgentHookEvent,
        session_id: Option<String>,
        cwd: Option<String>,
        message: Option<String>,
        tool_name: Option<String>,
    ) -> Option<AgentAlert> {
        if event == AgentHookEvent::SessionEnd {
            self.sessions.remove(&pane_id);
            return None;
        }
        let sess = self
            .sessions
            .entry(pane_id.clone())
            .or_insert_with(|| AgentSession::new(pane_id.clone(), agent, cwd.clone()));
        sess.agent = agent;
        let transition = sess.apply_hook(event, session_id, cwd, message, tool_name);
        match transition {
            Some(state @ (AgentState::NeedsInput | AgentState::Done)) => Some(AgentAlert {
                pane_id: sess.pane_id.clone(),
                agent: sess.agent,
                state,
                cwd: sess.cwd.clone(),
                message: sess.last_message.clone(),
            }),
            _ => None,
        }
    }
}
