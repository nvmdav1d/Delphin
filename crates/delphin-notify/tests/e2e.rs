use std::io::Write;
use std::process::{Command, Stdio};

use delphin_agents::{AgentRegistry, AgentState};
use delphin_ipc::{AgentKind, IpcMessage, IpcServer};

#[test]
fn delphin_notify_binary_updates_registry_over_unix_socket() {
    let sock = std::env::temp_dir().join(format!(
        "delphin-e2e-{}-{}.sock",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let server = IpcServer::bind(sock.clone()).expect("bind IPC socket");

    let bin = env!("CARGO_BIN_EXE_delphin-notify");
    let mut child = Command::new(bin)
        .args(["claude"])
        .env("DELPHIN_SOCK", &sock)
        .env("DELPHIN_PANE_ID", "pane-e2e-1")
        .stdin(Stdio::piped())
        .spawn()
        .expect("spawn delphin-notify");

    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(
            br#"{"hook_event_name":"Notification","session_id":"s99","cwd":"/proj","message":"Approve command"}"#,
        )
        .unwrap();
    let status = child.wait().expect("wait delphin-notify");
    assert!(status.success());

    let msg = smol::block_on(server.rx.recv()).expect("receive IPC message");
    let mut registry = AgentRegistry::new();
    match msg {
        IpcMessage::AgentEvent {
            pane_id,
            agent,
            event,
            session_id,
            cwd,
            message,
            tool_name,
        } => {
            let alert = registry
                .apply_hook_event(pane_id, agent, event, session_id, cwd, message, tool_name)
                .expect("should emit alert");
            assert_eq!(alert.agent, AgentKind::Claude);
            assert_eq!(alert.state, AgentState::NeedsInput);
            assert_eq!(registry.waiting_count(), 1);
        }
        other => panic!("unexpected IPC message: {other:?}"),
    }
}
