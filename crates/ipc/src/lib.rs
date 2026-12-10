//! Unix-domain socket IPC between `delphin-notify` (agent hooks / CLI) and the Delphin app.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    Agy,
    Claude,
    Codex,
    Opencode,
    Gemini,
}

impl AgentKind {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Agy => "agy",
            Self::Claude => "Claude",
            Self::Codex => "Codex",
            Self::Opencode => "OpenCode",
            Self::Gemini => "Gemini",
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "agy" | "antigravity" => Some(Self::Agy),
            "claude" | "claude-code" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            "opencode" => Some(Self::Opencode),
            "gemini" | "gemini-cli" => Some(Self::Gemini),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentHookEvent {
    SessionStart,
    SessionEnd,
    Working,
    NeedsInput,
    Done,
}

/// Newline-delimited JSON messages sent over `$DELPHIN_SOCK`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum IpcMessage {
    AgentEvent {
        pane_id: String,
        agent: AgentKind,
        event: AgentHookEvent,
        #[serde(default)]
        session_id: Option<String>,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        message: Option<String>,
        #[serde(default)]
        tool_name: Option<String>,
    },
    OpenTab {
        cwd: Option<String>,
    },
    NewWindow {
        cwd: Option<String>,
    },
    ToggleQuickTerminal,
}

/// Default socket path for the current Delphin process: `$TMPDIR/delphin-<pid>.sock`.
pub fn default_socket_path() -> PathBuf {
    let dir = std::env::temp_dir();
    dir.join(format!("delphin-{}.sock", std::process::id()))
}

/// Synchronous client send used by `delphin-notify` (no async runtime needed).
pub fn send_sync(sock_path: &Path, msg: &IpcMessage) -> Result<()> {
    let mut stream = UnixStream::connect(sock_path)
        .with_context(|| format!("connecting to {}", sock_path.display()))?;
    let mut line = serde_json::to_string(msg)?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    stream.flush()?;
    Ok(())
}

/// Background Unix socket server that forwards parsed `IpcMessage`s over a `smol::channel`.
pub struct IpcServer {
    pub path: PathBuf,
    pub rx: smol::channel::Receiver<IpcMessage>,
}

impl IpcServer {
    pub fn bind(path: PathBuf) -> Result<Self> {
        if path.exists() {
            let _ = std::fs::remove_file(&path);
        }
        let listener =
            UnixListener::bind(&path).with_context(|| format!("binding {}", path.display()))?;
        let (tx, rx) = smol::channel::unbounded();

        std::thread::Builder::new()
            .name("delphin-ipc".into())
            .stack_size(128 * 1024)
            .spawn(move || {
                for conn in listener.incoming().flatten() {
                    let reader = BufReader::new(conn);
                    for line in reader.lines().map_while(Result::ok) {
                        if line.trim().is_empty() {
                            continue;
                        }
                        if let Ok(msg) = serde_json::from_str::<IpcMessage>(&line) {
                            let _ = tx.try_send(msg);
                        }
                    }
                }
            })
            .context("spawning IPC accept thread")?;

        Ok(Self { path, rx })
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_ipc_message_over_unix_socket() {
        let sock = std::env::temp_dir().join(format!(
            "delphin-test-{}-{}.sock",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let server = IpcServer::bind(sock.clone()).unwrap();
        let msg = IpcMessage::AgentEvent {
            pane_id: "pane-1".into(),
            agent: AgentKind::Claude,
            event: AgentHookEvent::NeedsInput,
            session_id: Some("sess-42".into()),
            cwd: Some("/tmp/proj".into()),
            message: Some("Approve bash command?".into()),
            tool_name: Some("Bash".into()),
        };
        send_sync(&sock, &msg).unwrap();
        let received = smol::block_on(server.rx.recv()).unwrap();
        assert_eq!(received, msg);
    }
}
