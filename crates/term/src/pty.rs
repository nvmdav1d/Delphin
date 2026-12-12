//! PTY spawning and OSC-intercepting wrapper around `alacritty_terminal::tty::Pty`.

use std::collections::HashMap;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, RawFd};
use std::path::PathBuf;
use std::sync::Arc;

use alacritty_terminal::event::{Event as AlacrittyEvent, EventListener, OnResize, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config as TermConfig, Term};
use alacritty_terminal::tty::{
    self, ChildEvent, EventedPty, EventedReadWrite, Options, Pty, Shell,
};
use anyhow::{Context, Result};
use polling::{Event as PollEvent, PollMode, Poller};

use crate::osc::{OscEvent, OscParser};

/// Events emitted by the PTY / `alacritty_terminal` to GPUI.
#[derive(Debug, Clone)]
pub enum TermEvent {
    Wakeup,
    Title(String),
    ResetTitle,
    Bell,
    ChildExit(Option<i32>),
    PtyWrite(String),
    Osc(OscEvent),
}

/// EventListener passed to `alacritty_terminal::Term` and `EventLoop`.
#[derive(Clone)]
pub struct EventProxy {
    tx: smol::channel::Sender<TermEvent>,
}

impl EventProxy {
    pub fn new(tx: smol::channel::Sender<TermEvent>) -> Self {
        Self { tx }
    }

    pub fn send(&self, ev: TermEvent) {
        let _ = self.tx.try_send(ev);
    }
}

impl EventListener for EventProxy {
    fn send_event(&self, event: AlacrittyEvent) {
        match event {
            AlacrittyEvent::Wakeup => self.send(TermEvent::Wakeup),
            AlacrittyEvent::Title(t) => self.send(TermEvent::Title(t)),
            AlacrittyEvent::ResetTitle => self.send(TermEvent::ResetTitle),
            AlacrittyEvent::Bell => self.send(TermEvent::Bell),
            AlacrittyEvent::Exit => self.send(TermEvent::ChildExit(None)),
            AlacrittyEvent::ChildExit(code) => self.send(TermEvent::ChildExit(Some(code))),
            AlacrittyEvent::PtyWrite(text) => self.send(TermEvent::PtyWrite(text)),
            _ => {}
        }
    }
}

/// Configuration for spawning a new PTY session.
#[derive(Debug, Clone)]
pub struct SpawnOptions {
    pub shell: String,
    pub shell_args: Vec<String>,
    pub working_directory: Option<PathBuf>,
    pub pane_id: String,
    pub sock_path: Option<String>,
    pub scrollback: usize,
    pub size: WindowSize,
}

impl Default for SpawnOptions {
    fn default() -> Self {
        Self {
            shell: default_shell(),
            shell_args: vec!["-l".to_string()],
            working_directory: None,
            pane_id: uuid::Uuid::new_v4().to_string(),
            sock_path: None,
            scrollback: 4_000,
            size: WindowSize {
                num_lines: 24,
                num_cols: 80,
                cell_width: 8,
                cell_height: 16,
            },
        }
    }
}

pub fn default_shell() -> String {
    if std::path::Path::new("/opt/homebrew/bin/fish").exists() {
        return "/opt/homebrew/bin/fish".to_string();
    }
    std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string())
}

/// Owned reader adapter so `EventedReadWrite::Reader` has no lifetime parameter.
pub struct PtyReaderAdapter {
    file: std::fs::File,
    parser: OscParser,
    proxy: EventProxy,
}

impl Read for PtyReaderAdapter {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.file.read(buf)?;
        if n > 0 {
            let proxy = &self.proxy;
            self.parser.feed(&buf[..n], |ev| {
                proxy.send(TermEvent::Osc(ev));
            });
        }
        Ok(n)
    }
}

struct TrackedPty {
    pty: Pty,
    reader: PtyReaderAdapter,
}

impl EventedReadWrite for TrackedPty {
    type Reader = PtyReaderAdapter;
    type Writer = std::fs::File;

    unsafe fn register(
        &mut self,
        poll: &Arc<Poller>,
        interest: PollEvent,
        poll_opts: PollMode,
    ) -> io::Result<()> {
        unsafe { self.pty.register(poll, interest, poll_opts) }
    }

    fn reregister(
        &mut self,
        poll: &Arc<Poller>,
        interest: PollEvent,
        poll_opts: PollMode,
    ) -> io::Result<()> {
        self.pty.reregister(poll, interest, poll_opts)
    }

    fn deregister(&mut self, poll: &Arc<Poller>) -> io::Result<()> {
        self.pty.deregister(poll)
    }

    fn reader(&mut self) -> &mut Self::Reader {
        &mut self.reader
    }

    fn writer(&mut self) -> &mut Self::Writer {
        self.pty.writer()
    }
}

impl EventedPty for TrackedPty {
    fn next_child_event(&mut self) -> Option<ChildEvent> {
        self.pty.next_child_event()
    }
}

impl OnResize for TrackedPty {
    fn on_resize(&mut self, window_size: WindowSize) {
        self.pty.on_resize(window_size);
    }
}

/// Handle returned after spawning a PTY + `alacritty_terminal::EventLoop`.
pub struct SpawnedPty {
    pub term: Arc<FairMutex<Term<EventProxy>>>,
    pub sender: EventLoopSender,
    pub rx: smol::channel::Receiver<TermEvent>,
    pub raw_fd: RawFd,
    pub child_pid: u32,
}

/// Minimal `Dimensions` implementation for initial `Term::new`.
#[derive(Debug, Clone, Copy)]
pub struct GridSize {
    pub cols: usize,
    pub rows: usize,
}

impl alacritty_terminal::grid::Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

/// Spawn a new PTY and background `EventLoop` thread.
pub fn spawn_pty(opts: &SpawnOptions) -> Result<SpawnedPty> {
    let (tx, rx) = smol::channel::unbounded();
    let proxy = EventProxy::new(tx);

    let mut env = HashMap::new();
    env.insert("TERM".into(), "xterm-256color".into());
    env.insert("COLORTERM".into(), "truecolor".into());
    env.insert("TERM_PROGRAM".into(), "delphin".into());
    env.insert(
        "TERM_PROGRAM_VERSION".into(),
        env!("CARGO_PKG_VERSION").into(),
    );
    env.insert("DELPHIN_PANE_ID".into(), opts.pane_id.clone());
    if let Some(ref sock) = opts.sock_path {
        env.insert("DELPHIN_SOCK".into(), sock.clone());
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let cur_path = std::env::var("PATH").unwrap_or_default();
        let dir_str = dir.to_string_lossy();
        if cur_path.is_empty() {
            env.insert("PATH".into(), dir_str.into_owned());
        } else {
            env.insert("PATH".into(), format!("{dir_str}:{cur_path}"));
        }
    }

    let working_directory = opts
        .working_directory
        .clone()
        .filter(|p| p.as_os_str() != "/")
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.exists())
        });

    let pty_opts = Options {
        shell: Some(Shell::new(opts.shell.clone(), opts.shell_args.clone())),
        working_directory,
        drain_on_exit: true,
        env,
    };

    let pty = tty::new(&pty_opts, opts.size, 0).context("failed to create PTY")?;
    let raw_fd = pty.file().as_raw_fd();
    let child_pid = pty.child().id();
    let dup_reader = pty
        .file()
        .try_clone()
        .context("failed to clone PTY fd for OSC reader")?;

    let tracked = TrackedPty {
        pty,
        reader: PtyReaderAdapter {
            file: dup_reader,
            parser: OscParser::new(),
            proxy: proxy.clone(),
        },
    };

    let term_config = TermConfig {
        scrolling_history: opts.scrollback,
        ..TermConfig::default()
    };
    let grid_size = GridSize {
        cols: opts.size.num_cols as usize,
        rows: opts.size.num_lines as usize,
    };
    let term = Arc::new(FairMutex::new(Term::new(
        term_config,
        &grid_size,
        proxy.clone(),
    )));

    let event_loop = EventLoop::new(term.clone(), proxy, tracked, true, false)
        .context("failed to create alacritty EventLoop")?;
    let sender = event_loop.channel();
    let _io_thread = event_loop.spawn();

    Ok(SpawnedPty {
        term,
        sender,
        rx,
        raw_fd,
        child_pid,
    })
}
