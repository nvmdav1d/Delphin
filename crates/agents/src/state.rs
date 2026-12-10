//! Agent pane state machine and session model.

use std::time::{Duration, Instant};

use delphin_ipc::{AgentHookEvent, AgentKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentState {
    Detected,
    Working,
    NeedsInput,
    Done,
}

impl AgentState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Detected => "detected",
            Self::Working => "working",
            Self::NeedsInput => "needs input",
            Self::Done => "done",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AgentSession {
    pub pane_id: String,
    pub agent: AgentKind,
    pub state: AgentState,
    pub session_id: Option<String>,
    pub cwd: Option<String>,
    pub last_message: Option<String>,
    pub current_tool: Option<String>,
    pub started_at: Instant,
    pub last_activity: Instant,
    /// True once Layer 2 hook events have been received for this session (takes priority over heuristics).
    pub hook_driven: bool,
    pub missed_polls: u8,
}

impl AgentSession {
    pub fn new(pane_id: String, agent: AgentKind, cwd: Option<String>) -> Self {
        let now = Instant::now();
        Self {
            pane_id,
            agent,
            state: AgentState::Detected,
            session_id: None,
            cwd,
            last_message: None,
            current_tool: None,
            started_at: now,
            last_activity: now,
            hook_driven: false,
            missed_polls: 0,
        }
    }

    pub fn elapsed_secs(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    /// Apply an exact Layer 2 hook event. Returns `Some(new_state)` if a notable state transition occurred.
    pub fn apply_hook(
        &mut self,
        event: AgentHookEvent,
        session_id: Option<String>,
        cwd: Option<String>,
        message: Option<String>,
        tool_name: Option<String>,
    ) -> Option<AgentState> {
        self.hook_driven = true;
        self.missed_polls = 0;
        self.last_activity = Instant::now();
        if session_id.is_some() {
            self.session_id = session_id;
        }
        if cwd.is_some() {
            self.cwd = cwd;
        }
        if message.is_some() {
            self.last_message = message;
        }

        let next = match event {
            AgentHookEvent::SessionStart => AgentState::Detected,
            AgentHookEvent::Working => {
                self.current_tool = tool_name.or_else(|| self.current_tool.take());
                AgentState::Working
            }
            AgentHookEvent::NeedsInput => {
                if tool_name.is_some() {
                    self.current_tool = tool_name;
                }
                AgentState::NeedsInput
            }
            AgentHookEvent::Done | AgentHookEvent::SessionEnd => {
                self.current_tool = None;
                AgentState::Done
            }
        };
        if next != self.state {
            self.state = next;
            Some(next)
        } else {
            None
        }
    }

    /// Layer 1 heuristic: PTY produced output.
    pub fn on_output(&mut self) {
        self.last_activity = Instant::now();
        if !self.hook_driven && matches!(self.state, AgentState::Detected | AgentState::Done) {
            self.state = AgentState::Working;
        }
    }

    /// Layer 1 heuristic: user typed into the pane.
    pub fn on_user_input(&mut self) {
        self.last_activity = Instant::now();
        if matches!(self.state, AgentState::NeedsInput | AgentState::Done) {
            self.state = AgentState::Working;
        }
    }

    /// Layer 1 heuristic: BEL or OSC 9/777 notification received while agent is active.
    pub fn on_attention(&mut self, message: Option<String>) -> bool {
        self.last_activity = Instant::now();
        if message.is_some() {
            self.last_message = message;
        }
        let changed = self.state != AgentState::NeedsInput;
        self.state = AgentState::NeedsInput;
        changed
    }

    /// Layer 1 heuristic: mark idle/done if quiet for `idle_after`.
    pub fn tick_idle(&mut self, idle_after: Duration) -> bool {
        if !self.hook_driven
            && self.state == AgentState::Working
            && self.last_activity.elapsed() >= idle_after
        {
            self.state = AgentState::Done;
            return true;
        }
        false
    }
}
