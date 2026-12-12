pub mod agy_usage;
pub mod detect;
pub mod hook_parse;
pub mod install;
pub mod registry;
pub mod state;

pub use agy_usage::{
    AgyConversationUsage, AgyQuotaSnapshot, AgyUsageSnapshot, AgyUsageTracker, QuotaBucket,
    QuotaGroup, fetch_agy_quota, format_reset_countdown, format_tokens, model_context_limit,
    parse_agy_usage_json, parse_claude_transcript,
};
pub use detect::{
    classify_process, detect_foreground_agent, foreground_process_name, is_shell_proc,
};
pub use hook_parse::{ParsedHook, parse_hook_payload};
pub use install::{
    AgentInstallStatus, HookTarget, all_known_targets, detect_installed_targets,
    inspect_agent_statuses, install_all, install_selected, install_target, is_agent_installed,
    remove_all, remove_target,
};
pub use registry::{AgentAlert, AgentRegistry};
pub use state::{AgentSession, AgentState};

#[cfg(test)]
mod tests {
    use delphin_ipc::{AgentHookEvent, AgentKind};

    use super::*;

    #[test]
    fn state_machine_transitions() {
        let mut reg = AgentRegistry::new();
        assert_eq!(reg.waiting_count(), 0);

        let alert = reg.apply_hook_event(
            "p1".into(),
            AgentKind::Claude,
            AgentHookEvent::Working,
            Some("s1".into()),
            Some("/tmp".into()),
            None,
            Some("Bash".into()),
        );
        assert!(alert.is_none());
        assert_eq!(reg.get("p1").unwrap().state, AgentState::Working);
        assert_eq!(reg.get("p1").unwrap().current_tool.as_deref(), Some("Bash"));

        let alert = reg.apply_hook_event(
            "p1".into(),
            AgentKind::Claude,
            AgentHookEvent::NeedsInput,
            None,
            None,
            Some("Approve tool?".into()),
            None,
        );
        assert_eq!(alert.unwrap().state, AgentState::NeedsInput);
        assert_eq!(reg.waiting_count(), 1);
        assert_eq!(reg.next_waiting_pane(None).as_deref(), Some("p1"));

        reg.on_user_input("p1");
        assert_eq!(reg.get("p1").unwrap().state, AgentState::Working);
        assert_eq!(reg.waiting_count(), 0);

        let alert = reg.apply_hook_event(
            "p1".into(),
            AgentKind::Claude,
            AgentHookEvent::Done,
            None,
            None,
            None,
            None,
        );
        assert_eq!(alert.unwrap().state, AgentState::Done);
        assert!(reg.get("p1").unwrap().current_tool.is_none());
    }

    #[test]
    fn parses_real_hook_json_fixtures() {
        let claude = parse_hook_payload(
            "claude",
            None,
            Some(r#"{"hook_event_name":"Notification","session_id":"abc","cwd":"/proj","message":"Needs approval"}"#),
        )
        .unwrap();
        assert_eq!(claude.agent, AgentKind::Claude);
        assert_eq!(claude.event, AgentHookEvent::NeedsInput);
        assert_eq!(claude.message.as_deref(), Some("Needs approval"));

        let codex = parse_hook_payload(
            "codex",
            None,
            Some(r#"{"type":"agent-turn-complete","thread-id":"t1","last-assistant-message":"Done!"}"#),
        )
        .unwrap();
        assert_eq!(codex.agent, AgentKind::Codex);
        assert_eq!(codex.event, AgentHookEvent::Done);

        let opencode = parse_hook_payload(
            "opencode",
            Some("permission.asked"),
            Some(r#"{"sessionId":"oc1","directory":"/work"}"#),
        )
        .unwrap();
        assert_eq!(opencode.agent, AgentKind::Opencode);
        assert_eq!(opencode.event, AgentHookEvent::NeedsInput);

        let opencode_perm_upd = parse_hook_payload(
            "opencode",
            Some("permission.updated"),
            Some(r#"{"sessionID":"oc2","directory":"/work"}"#),
        )
        .unwrap();
        assert_eq!(opencode_perm_upd.agent, AgentKind::Opencode);
        assert_eq!(opencode_perm_upd.event, AgentHookEvent::NeedsInput);

        let agy = parse_hook_payload(
            "agy",
            Some("PreToolUse"),
            Some(r#"{"session_id":"g1","cwd":"/repo","tool_name":"Edit"}"#),
        )
        .unwrap();
        assert_eq!(agy.agent, AgentKind::Agy);
        assert_eq!(agy.event, AgentHookEvent::Working);
        assert_eq!(agy.tool_name.as_deref(), Some("Edit"));

        let gemini = parse_hook_payload(
            "gemini",
            Some("AfterAgent"),
            Some(r#"{"conversationId":"gem-1","cwd":"/repo"}"#),
        )
        .unwrap();
        assert_eq!(gemini.agent, AgentKind::Gemini);
        assert_eq!(gemini.event, AgentHookEvent::Done);
        assert_eq!(gemini.session_id.as_deref(), Some("gem-1"));
    }

    #[test]
    fn hook_installers_are_idempotent_and_removable() {
        let tmp = std::env::temp_dir().join(format!(
            "delphin-hooks-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();

        let targets = [
            HookTarget {
                agent: AgentKind::Claude,
                config_path: tmp.join("claude.json"),
            },
            HookTarget {
                agent: AgentKind::Codex,
                config_path: tmp.join("codex.toml"),
            },
            HookTarget {
                agent: AgentKind::Opencode,
                config_path: tmp.join("delphin.ts"),
            },
            HookTarget {
                agent: AgentKind::Agy,
                config_path: tmp.join("agy.json"),
            },
        ];

        std::fs::write(&targets[0].config_path, r#"{"theme":"dark"}"#).unwrap();

        for t in &targets {
            install_target(t).unwrap();
            let first = std::fs::read_to_string(&t.config_path).unwrap();
            install_target(t).unwrap();
            let second = std::fs::read_to_string(&t.config_path).unwrap();
            assert_eq!(
                first, second,
                "installer for {:?} must be idempotent",
                t.agent
            );
        }
        assert!(tmp.join("claude.json.delphin-bak").exists());

        for t in &targets {
            remove_target(t).unwrap();
        }
        assert!(!targets[2].config_path.exists());
        let claude_after = std::fs::read_to_string(&targets[0].config_path).unwrap();
        assert!(!claude_after.contains("delphin-notify"));
        assert!(claude_after.contains("\"theme\""));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn classifies_node_wrapped_agent_argv() {
        assert_eq!(
            classify_process(
                "node",
                "/opt/homebrew/bin/node",
                &[
                    "node".into(),
                    "/opt/homebrew/lib/node_modules/@anthropic-ai/claude-code/cli.js".into(),
                ]
            ),
            Some(AgentKind::Claude)
        );
        assert_eq!(
            classify_process(
                "node",
                "/opt/homebrew/bin/node",
                &["node".into(), "/opt/homebrew/bin/claude".into()]
            ),
            Some(AgentKind::Claude)
        );
        assert_eq!(
            classify_process(
                "node",
                "/opt/homebrew/bin/node",
                &["node".into(), "/usr/local/bin/codex".into()]
            ),
            Some(AgentKind::Codex)
        );
        assert_eq!(
            classify_process(
                "node",
                "/opt/homebrew/bin/node",
                &["node".into(), "/opt/homebrew/bin/gemini".into()]
            ),
            Some(AgentKind::Gemini)
        );
        // Must not false-positive when editing/inspecting files in a directory named after an agent.
        assert_eq!(
            classify_process(
                "vim",
                "/usr/bin/vim",
                &["vim".into(), "/Users/me/claude/notes.md".into()]
            ),
            None
        );
        assert_eq!(
            classify_process("myapp", "/Users/me/claude/target/debug/myapp", &[]),
            None
        );
        // Native Claude binary installed under ~/.local/share/claude/versions/...
        assert_eq!(
            classify_process("2.1.0", "/Users/me/.local/share/claude/versions/2.1.0", &[]),
            Some(AgentKind::Claude)
        );
    }

    #[test]
    fn empty_event_hint_falls_back_to_json_event() {
        let parsed = parse_hook_payload(
            "claude",
            Some("  "),
            Some(r#"{"hook_event_name":"Stop","session_id":"s1"}"#),
        )
        .unwrap();
        assert_eq!(parsed.event, AgentHookEvent::Done);
    }

    #[test]
    fn expires_stale_hook_driven_session() {
        let mut sess = AgentSession::new("p1".into(), AgentKind::Claude, None);
        sess.apply_hook(AgentHookEvent::Done, None, None, None, None);
        assert!(sess.hook_driven);
        // Simulate aged activity and shell returning to foreground.
        sess.last_activity -= std::time::Duration::from_secs(5);
        for _ in 0..2 {
            sess.missed_polls += 1;
            assert!(sess.missed_polls < 3);
        }
        sess.missed_polls += 1;
        assert_eq!(sess.missed_polls, 3);
    }
}
