//! Streaming pre-parser for OSC 7 (cwd), OSC 9 / 777 (notifications), OSC 133 (prompt marks),
//! and inline graphics (iTerm2 OSC 1337 & Kitty APC G).

use std::collections::HashMap;

use base64::Engine;

use crate::graphics::GraphicsCommand;

/// Events extracted from OSC/APC sequences on the PTY byte stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OscEvent {
    /// Working directory reported via OSC 7 (`file://host/path`).
    Cwd(String),
    /// OSC 133;A — prompt start.
    PromptStart,
    /// OSC 133;B — command input start.
    CommandStart,
    /// OSC 133;C — command execution start.
    CommandExecuted,
    /// OSC 133;D[;exit_code] — command finished.
    CommandFinished(Option<i32>),
    /// OSC 9 or OSC 777 notification.
    Notification {
        title: Option<String>,
        body: String,
    },
    /// Inline image / animated GIF command (iTerm2 OSC 1337 or Kitty APC G).
    Graphics(GraphicsCommand),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Ground,
    Esc,
    Osc,
    OscEsc,
    ApcStart,
    Apc,
    ApcEsc,
}

/// Incremental byte-stream scanner for OSC & Kitty APC sequences.
/// Never blocks or alters the underlying PTY stream.
pub struct OscParser {
    state: State,
    buf: Vec<u8>,
}

const MAX_OSC_LEN: usize = 4096;
const MAX_GRAPHICS_LEN: usize = 32 * 1024 * 1024;
const BUF_SHRINK_THRESHOLD: usize = 64 * 1024;

impl Default for OscParser {
    fn default() -> Self {
        Self::new()
    }
}

impl OscParser {
    pub fn new() -> Self {
        Self {
            state: State::Ground,
            buf: Vec::with_capacity(256),
        }
    }

    fn reset_buf(&mut self) {
        self.buf.clear();
        if self.buf.capacity() > BUF_SHRINK_THRESHOLD {
            self.buf = Vec::with_capacity(256);
        }
    }

    /// Feed a chunk of PTY output bytes and invoke `on_event` for each parsed OSC event.
    pub fn feed(&mut self, bytes: &[u8], mut on_event: impl FnMut(OscEvent)) {
        let mut i = 0;
        while i < bytes.len() {
            if self.state == State::Ground {
                let Some(rel) = bytes[i..].iter().position(|&b| b == 0x1b) else {
                    break;
                };
                i += rel + 1;
                self.state = State::Esc;
                continue;
            }

            let b = bytes[i];
            i += 1;
            match self.state {
                State::Ground => unreachable!(),
                State::Esc => {
                    if b == b']' {
                        self.reset_buf();
                        self.state = State::Osc;
                    } else if b == b'_' {
                        self.reset_buf();
                        self.state = State::ApcStart;
                    } else if b == 0x1b {
                        self.state = State::Esc;
                    } else {
                        self.state = State::Ground;
                    }
                }
                State::Osc => {
                    if b == 0x07 {
                        if let Some(ev) = parse_osc(&self.buf) {
                            on_event(ev);
                        }
                        self.reset_buf();
                        self.state = State::Ground;
                    } else if b == 0x1b {
                        self.state = State::OscEsc;
                    } else if b == 0x18 || b == 0x1a {
                        self.reset_buf();
                        self.state = State::Ground;
                    } else {
                        let cap = if self.buf.starts_with(b"1337;File=") {
                            MAX_GRAPHICS_LEN
                        } else {
                            MAX_OSC_LEN
                        };
                        if self.buf.len() < cap {
                            self.buf.push(b);
                        }
                    }
                }
                State::OscEsc => {
                    if b == b'\\' {
                        if let Some(ev) = parse_osc(&self.buf) {
                            on_event(ev);
                        }
                        self.reset_buf();
                        self.state = State::Ground;
                    } else if b == b']' {
                        self.reset_buf();
                        self.state = State::Osc;
                    } else if b == b'_' {
                        self.reset_buf();
                        self.state = State::ApcStart;
                    } else if b == 0x1b {
                        self.reset_buf();
                        self.state = State::Esc;
                    } else {
                        self.reset_buf();
                        self.state = State::Ground;
                    }
                }
                State::ApcStart => {
                    if b == b'G' {
                        self.reset_buf();
                        self.state = State::Apc;
                    } else if b == 0x1b {
                        self.state = State::Esc;
                    } else {
                        self.state = State::Ground;
                    }
                }
                State::Apc => {
                    if b == 0x1b {
                        self.state = State::ApcEsc;
                    } else if b == 0x18 || b == 0x1a {
                        self.reset_buf();
                        self.state = State::Ground;
                    } else if self.buf.len() < MAX_GRAPHICS_LEN {
                        self.buf.push(b);
                    }
                }
                State::ApcEsc => {
                    if b == b'\\' {
                        if let Some(ev) = parse_kitty_apc(&self.buf) {
                            on_event(ev);
                        }
                        self.reset_buf();
                        self.state = State::Ground;
                    } else if b == b']' {
                        self.reset_buf();
                        self.state = State::Osc;
                    } else if b == b'_' {
                        self.reset_buf();
                        self.state = State::ApcStart;
                    } else if b == 0x1b {
                        self.reset_buf();
                        self.state = State::Esc;
                    } else {
                        self.reset_buf();
                        self.state = State::Ground;
                    }
                }
            }
        }
    }
}

fn parse_osc(raw: &[u8]) -> Option<OscEvent> {
    let text = std::str::from_utf8(raw).ok()?;
    let (code, rest) = text.split_once(';')?;
    match code {
        "7" => parse_osc7_cwd(rest).map(OscEvent::Cwd),
        "9" => {
            // OSC 9;4;... is ConEmu/Ghostty progress reporting, not a notification.
            if rest.starts_with("4;") || rest.is_empty() {
                return None;
            }
            Some(OscEvent::Notification {
                title: None,
                body: rest.to_string(),
            })
        }
        "777" => {
            // OSC 777;notify;title;body
            let rest = rest.strip_prefix("notify;")?;
            let (title, body) = rest.split_once(';')?;
            Some(OscEvent::Notification {
                title: (!title.is_empty()).then(|| title.to_string()),
                body: body.to_string(),
            })
        }
        "133" => parse_osc133(rest),
        "1337" => parse_iterm2_osc(rest),
        _ => None,
    }
}

fn parse_iterm2_osc(rest: &str) -> Option<OscEvent> {
    let body = rest.strip_prefix("File=")?;
    let (meta, data_b64) = body.split_once(':')?;
    let mut params = HashMap::new();
    for kv in meta.split(';') {
        if let Some((k, v)) = kv.split_once('=') {
            params.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    if params.get("inline").map(String::as_str) != Some("1") {
        return None;
    }
    let data = if data_b64.bytes().any(|b| b.is_ascii_whitespace()) {
        let cleaned: Vec<u8> = data_b64
            .bytes()
            .filter(|b| !b.is_ascii_whitespace())
            .collect();
        base64::engine::general_purpose::STANDARD
            .decode(&cleaned)
            .ok()?
    } else {
        base64::engine::general_purpose::STANDARD
            .decode(data_b64.as_bytes())
            .ok()?
    };
    Some(OscEvent::Graphics(GraphicsCommand::Iterm2Inline {
        params,
        data,
    }))
}

fn parse_kitty_apc(raw: &[u8]) -> Option<OscEvent> {
    let text = std::str::from_utf8(raw).ok()?;
    let (meta, payload) = match text.split_once(';') {
        Some((m, p)) => (m, p.as_bytes().to_vec()),
        None => (text, Vec::new()),
    };
    let mut params = HashMap::new();
    for kv in meta.split(',') {
        if let Some((k, v)) = kv.split_once('=') {
            params.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    Some(OscEvent::Graphics(GraphicsCommand::KittyChunk {
        params,
        payload,
    }))
}

fn parse_osc7_cwd(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let path_start = rest.find('/')?;
    let encoded = &rest[path_start..];
    Some(percent_decode(encoded))
}

fn parse_osc133(rest: &str) -> Option<OscEvent> {
    let mut parts = rest.split(';');
    match parts.next()? {
        "A" => Some(OscEvent::PromptStart),
        "B" => Some(OscEvent::CommandStart),
        "C" => Some(OscEvent::CommandExecuted),
        "D" => {
            let code = parts.next().and_then(|s| s.parse::<i32>().ok());
            Some(OscEvent::CommandFinished(code))
        }
        _ => None,
    }
}

pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_osc7_osc9_osc777_osc133() {
        let mut p = OscParser::new();
        let mut events = Vec::new();
        let stream = concat!(
            "\x1b]7;file://macbook/Users/test/my%20proj\x07",
            "\x1b]133;A\x1b\\",
            "\x1b]133;B\x07",
            "\x1b]133;C\x07",
            "\x1b]133;D;0\x07",
            "\x1b]9;Claude needs input\x07",
            "\x1b]9;4;1;50\x07",
            "\x1b]777;notify;Codex;Turn complete\x1b\\",
        );
        // Feed in small chunks to test streaming across boundaries.
        for chunk in stream.as_bytes().chunks(5) {
            p.feed(chunk, |ev| events.push(ev));
        }
        assert_eq!(
            events,
            vec![
                OscEvent::Cwd("/Users/test/my proj".into()),
                OscEvent::PromptStart,
                OscEvent::CommandStart,
                OscEvent::CommandExecuted,
                OscEvent::CommandFinished(Some(0)),
                OscEvent::Notification {
                    title: None,
                    body: "Claude needs input".into(),
                },
                OscEvent::Notification {
                    title: Some("Codex".into()),
                    body: "Turn complete".into(),
                },
            ]
        );
    }

    #[test]
    fn parses_iterm2_and_kitty_graphics_across_chunks() {
        let mut p = OscParser::new();
        let mut events = Vec::new();
        let gif_hdr = b"GIF89a\x01\x00\x01\x00";
        let b64 = base64::engine::general_purpose::STANDARD.encode(gif_hdr);
        let stream = format!(
            "\x1b]1337;File=inline=1;width=12:{b64}\x07\x1b_Ga=T,f=100,m=1;QUJD\x1b\\\x1b_Gm=0;REVG\x1b\\"
        );
        for chunk in stream.as_bytes().chunks(7) {
            p.feed(chunk, |ev| events.push(ev));
        }
        assert_eq!(events.len(), 3);
        match &events[0] {
            OscEvent::Graphics(GraphicsCommand::Iterm2Inline { params, data }) => {
                assert_eq!(params.get("inline").map(String::as_str), Some("1"));
                assert_eq!(params.get("width").map(String::as_str), Some("12"));
                assert_eq!(data, gif_hdr);
            }
            other => panic!("unexpected event 0: {other:?}"),
        }
        match &events[1] {
            OscEvent::Graphics(GraphicsCommand::KittyChunk { params, payload }) => {
                assert_eq!(params.get("a").map(String::as_str), Some("T"));
                assert_eq!(params.get("m").map(String::as_str), Some("1"));
                assert_eq!(payload, b"QUJD");
            }
            other => panic!("unexpected event 1: {other:?}"),
        }
        match &events[2] {
            OscEvent::Graphics(GraphicsCommand::KittyChunk { params, payload }) => {
                assert_eq!(params.get("m").map(String::as_str), Some("0"));
                assert_eq!(payload, b"REVG");
            }
            other => panic!("unexpected event 2: {other:?}"),
        }
    }
}
