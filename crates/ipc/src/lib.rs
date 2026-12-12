//! Unix-domain socket IPC between `delphin-notify` (agent hooks / CLI) and the Delphin app.

use std::io::{ErrorKind, Write};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use smol::io::AsyncReadExt;

const MAX_IPC_LINE_BYTES: usize = 256 * 1024;
const IPC_IO_TIMEOUT: Duration = Duration::from_secs(2);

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
    let _ = stream.set_write_timeout(Some(IPC_IO_TIMEOUT));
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
    shutdown_tx: Option<smol::channel::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl IpcServer {
    pub fn bind(path: PathBuf) -> Result<Self> {
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("removing stale {}", path.display())),
        }
        let listener =
            UnixListener::bind(&path).with_context(|| format!("binding {}", path.display()))?;
        #[cfg(unix)]
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .with_context(|| format!("setting permissions on {}", path.display()))?;

        let (tx, rx) = smol::channel::bounded(4096);
        let (shutdown_tx, shutdown_rx) = smol::channel::bounded(1);

        let thread = std::thread::Builder::new()
            .name("delphin-ipc".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                let Ok(async_listener) = smol::Async::new(listener) else {
                    return;
                };
                let ex = smol::LocalExecutor::new();
                smol::block_on(ex.run(async {
                    loop {
                        let next = smol::future::or(
                            async { Some(async_listener.accept().await) },
                            async {
                                let _ = shutdown_rx.recv().await;
                                None
                            },
                        )
                        .await;
                        match next {
                            Some(Ok((stream, _))) => {
                                let tx = tx.clone();
                                ex.spawn(handle_ipc_client(stream, tx)).detach();
                            }
                            Some(Err(_)) | None => break,
                        }
                    }
                }));
            })
            .context("spawning IPC accept thread")?;

        Ok(Self {
            path,
            rx,
            shutdown_tx: Some(shutdown_tx),
            thread: Some(thread),
        })
    }
}

async fn handle_ipc_client(
    mut stream: smol::Async<UnixStream>,
    tx: smol::channel::Sender<IpcMessage>,
) {
    let mut line_buf: Vec<u8> = Vec::with_capacity(1024);
    let mut read_buf = [0u8; 4096];
    let mut skipping_overlong = false;

    loop {
        let read_res = smol::future::or(
            async { Some(stream.read(&mut read_buf).await) },
            async {
                smol::Timer::after(IPC_IO_TIMEOUT).await;
                None
            },
        )
        .await;

        let n = match read_res {
            Some(Ok(0)) | Some(Err(_)) | None => break,
            Some(Ok(n)) => n,
        };

        for &b in &read_buf[..n] {
            if b == b'\n' {
                if !skipping_overlong {
                    dispatch_ipc_line(&line_buf, &tx);
                }
                line_buf.clear();
                skipping_overlong = false;
            } else if !skipping_overlong {
                if line_buf.len() < MAX_IPC_LINE_BYTES {
                    line_buf.push(b);
                } else {
                    line_buf.clear();
                    skipping_overlong = true;
                }
            }
        }
    }

    if !skipping_overlong && !line_buf.is_empty() {
        dispatch_ipc_line(&line_buf, &tx);
    }
}

fn dispatch_ipc_line(bytes: &[u8], tx: &smol::channel::Sender<IpcMessage>) {
    let Ok(line) = std::str::from_utf8(bytes) else {
        return;
    };
    if line.trim().is_empty() {
        return;
    }
    if let Ok(msg) = serde_json::from_str::<IpcMessage>(line) {
        let _ = tx.try_send(msg);
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        self.shutdown_tx.take();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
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
        drop(server);
        assert!(!sock.exists());
    }

    #[test]
    fn stalled_client_does_not_block_subsequent_messages() {
        let sock = std::env::temp_dir().join(format!(
            "delphin-test-concurrent-{}-{}.sock",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let server = IpcServer::bind(sock.clone()).unwrap();
        // Hold open an idle connection that never sends a newline.
        let _stalled = UnixStream::connect(&sock).unwrap();

        let msg = IpcMessage::ToggleQuickTerminal;
        send_sync(&sock, &msg).unwrap();
        let received = smol::block_on(server.rx.recv()).unwrap();
        assert_eq!(received, msg);
    }
}
