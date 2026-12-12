//! Parse hook JSON payloads from Claude Code, Codex, OpenCode, and agy into normalized IPC events.

use delphin_ipc::{AgentHookEvent, AgentKind};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedHook {
    pub agent: AgentKind,
    pub event: AgentHookEvent,
    pub session_id: Option<String>,
    pub cwd: Option<String>,
    pub message: Option<String>,
    pub tool_name: Option<String>,
}

/// Parse a hook payload given the agent name (e.g. `"claude"`, `"codex"`, `"opencode"`, `"agy"`),
/// an optional explicit event hint from argv, and optional JSON payload (stdin or argv).
pub fn parse_hook_payload(
    agent_arg: &str,
    event_hint: Option<&str>,
    json_input: Option<&str>,
) -> Option<ParsedHook> {
    let agent = AgentKind::from_name(agent_arg)?;
    let val: Value = json_input
        .and_then(|s| {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| serde_json::from_str(trimmed).ok())?
        })
        .unwrap_or(Value::Null);

    let raw_event = event_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| str_field(&val, &["hook_event_name", "event", "type"]))
        .unwrap_or_default();

    let event = map_event(agent, &raw_event)?;
    let session_id = str_field(
        &val,
        &[
            "session_id",
            "sessionId",
            "sessionID",
            "conversation_id",
            "conversationId",
            "thread-id",
            "thread_id",
        ],
    );
    let cwd = str_field(&val, &["cwd", "working_directory", "directory"]);
    let message = str_field(
        &val,
        &["message", "last-assistant-message", "title", "reason"],
    )
    .map(|m| truncate_chars(&m, 512));
    let tool_name = str_field(&val, &["tool_name", "tool", "toolName"]);

    Some(ParsedHook {
        agent,
        event,
        session_id,
        cwd,
        message,
        tool_name,
    })
}

fn map_event(agent: AgentKind, raw: &str) -> Option<AgentHookEvent> {
    let lower = raw.to_ascii_lowercase();
    match agent {
        AgentKind::Claude => match lower.as_str() {
            "sessionstart" | "session_start" => Some(AgentHookEvent::SessionStart),
            "sessionend" | "session_end" => Some(AgentHookEvent::SessionEnd),
            "userpromptsubmit" | "pretooluse" | "posttooluse" | "posttoolusefailure"
            | "subagentstart" | "working" => Some(AgentHookEvent::Working),
            "notification" | "permissionrequest" | "needs_input" => {
                Some(AgentHookEvent::NeedsInput)
            }
            "stop" | "subagentstop" | "done" => Some(AgentHookEvent::Done),
            _ => None,
        },
        AgentKind::Codex => match lower.as_str() {
            "agent-turn-complete" | "turn-complete" | "done" => Some(AgentHookEvent::Done),
            "approval-requested" | "needs_input" => Some(AgentHookEvent::NeedsInput),
            "working" | "turn-started" => Some(AgentHookEvent::Working),
            _ => None,
        },
        AgentKind::Opencode => match lower.as_str() {
            "session.idle" | "done" => Some(AgentHookEvent::Done),
            "permission.asked" | "permission.updated" | "session.error" | "needs_input" => {
                Some(AgentHookEvent::NeedsInput)
            }
            "message.updated"
            | "permission.replied"
            | "tool.execute.before"
            | "tool.execute.after"
            | "working" => Some(AgentHookEvent::Working),
            "session.created" | "session_start" => Some(AgentHookEvent::SessionStart),
            "session.deleted" | "session_end" => Some(AgentHookEvent::SessionEnd),
            _ => None,
        },
        AgentKind::Agy | AgentKind::Gemini => match lower.as_str() {
            "pretooluse" | "posttooluse" | "posttoolusefailure" | "beforeagent"
            | "userpromptsubmit" | "working" => Some(AgentHookEvent::Working),
            "permission" | "permissionrequest" | "notification" | "needs_input" => {
                Some(AgentHookEvent::NeedsInput)
            }
            "stop" | "afteragent" | "done" => Some(AgentHookEvent::Done),
            "sessionstart" | "session_start" => Some(AgentHookEvent::SessionStart),
            "sessionend" | "session_end" => Some(AgentHookEvent::SessionEnd),
            _ => None,
        },
    }
}

fn str_field(val: &Value, keys: &[&str]) -> Option<String> {
    for &k in keys {
        if let Some(s) = val.get(k).and_then(Value::as_str) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let mut out: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}
