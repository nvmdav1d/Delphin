//! Keyboard & paste encoding from GPUI keystrokes to VT/xterm byte sequences.

use alacritty_terminal::term::TermMode;
use gpui::Keystroke;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OptionAsMeta {
    #[default]
    Left,
    Both,
    None,
}

/// Encode a GPUI `Keystroke` into bytes for the PTY.
/// Returns `None` if the keystroke should not be sent (e.g. Command shortcuts).
pub fn encode_keystroke(
    ks: &Keystroke,
    mode: TermMode,
    option_as_meta: OptionAsMeta,
) -> Option<Vec<u8>> {
    // Let macOS Command shortcuts pass to GPUI actions.
    if ks.modifiers.platform {
        return None;
    }

    let ctrl = ks.modifiers.control;
    let alt = ks.modifiers.alt && option_as_meta != OptionAsMeta::None;
    let shift = ks.modifiers.shift;
    let app_cursor = mode.contains(TermMode::APP_CURSOR);

    let mod_param = xterm_modifier(shift, alt, ctrl);

    // Special named keys
    let special: Option<Vec<u8>> = match ks.key.as_str() {
        "enter" => Some(if alt {
            b"\x1b\r".to_vec()
        } else {
            b"\r".to_vec()
        }),
        "tab" => Some(if shift {
            b"\x1b[Z".to_vec()
        } else if alt {
            b"\x1b\t".to_vec()
        } else {
            b"\t".to_vec()
        }),
        "backspace" => Some(if alt && ctrl {
            b"\x1b\x08".to_vec()
        } else if alt {
            b"\x1b\x7f".to_vec()
        } else if ctrl {
            b"\x08".to_vec()
        } else {
            b"\x7f".to_vec()
        }),
        "escape" => Some(b"\x1b".to_vec()),
        "space" => Some(if ctrl {
            vec![0x00]
        } else if alt {
            b"\x1b ".to_vec()
        } else {
            b" ".to_vec()
        }),
        "up" => Some(csi_cursor(b'A', mod_param, app_cursor)),
        "down" => Some(csi_cursor(b'B', mod_param, app_cursor)),
        "right" => Some(csi_cursor(b'C', mod_param, app_cursor)),
        "left" => Some(csi_cursor(b'D', mod_param, app_cursor)),
        "home" => Some(csi_cursor(b'H', mod_param, app_cursor)),
        "end" => Some(csi_cursor(b'F', mod_param, app_cursor)),
        "insert" => Some(csi_tilde(2, mod_param)),
        "delete" => Some(csi_tilde(3, mod_param)),
        "pageup" => Some(csi_tilde(5, mod_param)),
        "pagedown" => Some(csi_tilde(6, mod_param)),
        "f1" => Some(ss3_or_csi(b'P', mod_param)),
        "f2" => Some(ss3_or_csi(b'Q', mod_param)),
        "f3" => Some(ss3_or_csi(b'R', mod_param)),
        "f4" => Some(ss3_or_csi(b'S', mod_param)),
        "f5" => Some(csi_tilde(15, mod_param)),
        "f6" => Some(csi_tilde(17, mod_param)),
        "f7" => Some(csi_tilde(18, mod_param)),
        "f8" => Some(csi_tilde(19, mod_param)),
        "f9" => Some(csi_tilde(20, mod_param)),
        "f10" => Some(csi_tilde(21, mod_param)),
        "f11" => Some(csi_tilde(23, mod_param)),
        "f12" => Some(csi_tilde(24, mod_param)),
        _ => None,
    };

    if special.is_some() {
        return special;
    }

    // Control + ASCII letter/punctuation
    if ctrl && ks.key.len() == 1 {
        let ch = ks.key.as_bytes()[0];
        let ctrl_byte = match ch {
            b'a'..=b'z' => Some(ch - b'a' + 1),
            b'A'..=b'Z' => Some(ch - b'A' + 1),
            b'@' | b'2' => Some(0x00),
            b'[' | b'3' => Some(0x1b),
            b'\\' | b'4' => Some(0x1c),
            b']' | b'5' => Some(0x1d),
            b'^' | b'6' => Some(0x1e),
            b'_' | b'-' | b'/' | b'7' => Some(0x1f),
            b'?' | b'8' => Some(0x7f),
            _ => None,
        };
        if let Some(b) = ctrl_byte {
            return Some(if alt { vec![0x1b, b] } else { vec![b] });
        }
    }

    // Option-as-Meta + single printable key
    if alt && ks.key.len() == 1 {
        let mut out = vec![0x1b];
        let b = ks.key.as_bytes()[0];
        if shift {
            if let Some(shifted) = shift_us_punct(b) {
                out.push(shifted);
            } else {
                out.extend_from_slice(ks.key.to_uppercase().as_bytes());
            }
        } else {
            out.push(b);
        }
        return Some(out);
    }

    // Printable character from OS key mapping
    if let Some(ref key_char) = ks.key_char
        && !key_char.is_empty()
    {
        return Some(key_char.as_bytes().to_vec());
    }

    // Fallback for single-char key without key_char
    if ks.key.len() == 1 {
        let s = if shift {
            ks.key.to_uppercase()
        } else {
            ks.key.clone()
        };
        return Some(s.into_bytes());
    }

    None
}

/// Encode pasted text, wrapping in bracketed paste markers when enabled.
pub fn encode_paste(text: &str, mode: TermMode) -> Vec<u8> {
    // Strip ESC and other control characters (except tab and CR/LF) from untrusted
    // clipboard text so nested/crafted escape sequences cannot break out of bracketed paste
    // or inject control codes.
    let mut sanitized = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                sanitized.push('\r');
            }
            '\n' => sanitized.push('\r'),
            '\t' => sanitized.push('\t'),
            c if c.is_control() => {}
            c => sanitized.push(c),
        }
    }
    if mode.contains(TermMode::BRACKETED_PASTE) {
        let mut out = Vec::with_capacity(sanitized.len() + 12);
        out.extend_from_slice(b"\x1b[200~");
        out.extend_from_slice(sanitized.as_bytes());
        out.extend_from_slice(b"\x1b[201~");
        out
    } else {
        sanitized.into_bytes()
    }
}

fn shift_us_punct(b: u8) -> Option<u8> {
    match b {
        b'1' => Some(b'!'),
        b'2' => Some(b'@'),
        b'3' => Some(b'#'),
        b'4' => Some(b'$'),
        b'5' => Some(b'%'),
        b'6' => Some(b'^'),
        b'7' => Some(b'&'),
        b'8' => Some(b'*'),
        b'9' => Some(b'('),
        b'0' => Some(b')'),
        b'-' => Some(b'_'),
        b'=' => Some(b'+'),
        b'[' => Some(b'{'),
        b']' => Some(b'}'),
        b'\\' => Some(b'|'),
        b';' => Some(b':'),
        b'\'' => Some(b'"'),
        b',' => Some(b'<'),
        b'.' => Some(b'>'),
        b'/' => Some(b'?'),
        b'`' => Some(b'~'),
        _ => None,
    }
}

/// Mouse button code for xterm/SGR mouse reporting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseEventKind {
    Press(u8), // 0=left, 1=middle, 2=right
    Release(u8),
    Drag(u8),
    ScrollUp,
    ScrollDown,
}

/// Encode a mouse event for terminal apps (vim, htop, tmux) when mouse reporting is enabled.
/// Returns `None` if the active `TermMode` does not request this mouse event.
pub fn encode_mouse(
    kind: MouseEventKind,
    col: usize,
    row: usize,
    shift: bool,
    alt: bool,
    ctrl: bool,
    mode: TermMode,
) -> Option<Vec<u8>> {
    let any_mouse = mode.intersects(TermMode::MOUSE_MODE);
    if !any_mouse {
        return None;
    }
    if matches!(kind, MouseEventKind::Drag(_))
        && !mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION)
    {
        return None;
    }

    let mut cb: u8 = match kind {
        MouseEventKind::Press(b) | MouseEventKind::Release(b) => b,
        MouseEventKind::Drag(b) => b + 32,
        MouseEventKind::ScrollUp => 64,
        MouseEventKind::ScrollDown => 65,
    };
    if shift {
        cb |= 4;
    }
    if alt {
        cb |= 8;
    }
    if ctrl {
        cb |= 16;
    }

    let cx = col + 1;
    let cy = row + 1;
    if mode.contains(TermMode::SGR_MOUSE) {
        let suffix = if matches!(kind, MouseEventKind::Release(_)) {
            'm'
        } else {
            'M'
        };
        Some(format!("\x1b[<{cb};{cx};{cy}{suffix}").into_bytes())
    } else {
        // Legacy X10/normal encoding (1..=223)
        let b = if matches!(kind, MouseEventKind::Release(_)) {
            3 + (cb & !3)
        } else {
            cb
        };
        let x = (cx.min(223) as u8) + 32;
        let y = (cy.min(223) as u8) + 32;
        Some(vec![0x1b, b'[', b'M', b + 32, x, y])
    }
}

fn xterm_modifier(shift: bool, alt: bool, ctrl: bool) -> u8 {
    let mut m = 1u8;
    if shift {
        m += 1;
    }
    if alt {
        m += 2;
    }
    if ctrl {
        m += 4;
    }
    m
}

fn csi_cursor(final_byte: u8, mod_param: u8, app_cursor: bool) -> Vec<u8> {
    if mod_param > 1 {
        format!("\x1b[1;{mod_param}{}", final_byte as char).into_bytes()
    } else if app_cursor {
        vec![0x1b, b'O', final_byte]
    } else {
        vec![0x1b, b'[', final_byte]
    }
}

fn ss3_or_csi(final_byte: u8, mod_param: u8) -> Vec<u8> {
    if mod_param > 1 {
        format!("\x1b[1;{mod_param}{}", final_byte as char).into_bytes()
    } else {
        vec![0x1b, b'O', final_byte]
    }
}

fn csi_tilde(num: u8, mod_param: u8) -> Vec<u8> {
    if mod_param > 1 {
        format!("\x1b[{num};{mod_param}~").into_bytes()
    } else {
        format!("\x1b[{num}~").into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Modifiers;

    fn ks(key: &str, key_char: Option<&str>, modifiers: Modifiers) -> Keystroke {
        Keystroke {
            modifiers,
            key: key.to_string(),
            key_char: key_char.map(str::to_string),
        }
    }

    #[test]
    fn encodes_basic_and_ctrl_and_meta_keys() {
        let mode = TermMode::empty();
        assert_eq!(
            encode_keystroke(
                &ks("a", Some("a"), Modifiers::default()),
                mode,
                OptionAsMeta::Left
            ),
            Some(b"a".to_vec())
        );
        assert_eq!(
            encode_keystroke(
                &ks("c", None, Modifiers::control()),
                mode,
                OptionAsMeta::Left
            ),
            Some(vec![0x03])
        );
        assert_eq!(
            encode_keystroke(
                &ks("f", Some("ƒ"), Modifiers::alt()),
                mode,
                OptionAsMeta::Left
            ),
            Some(b"\x1bf".to_vec())
        );
        assert_eq!(
            encode_keystroke(
                &ks("f", Some("ƒ"), Modifiers::alt()),
                mode,
                OptionAsMeta::None
            ),
            Some("ƒ".as_bytes().to_vec())
        );
        assert_eq!(
            encode_keystroke(
                &ks("t", None, Modifiers::command()),
                mode,
                OptionAsMeta::Left
            ),
            None
        );
    }

    #[test]
    fn encodes_arrows_and_app_cursor_and_paste() {
        assert_eq!(
            encode_keystroke(
                &ks("up", None, Modifiers::default()),
                TermMode::empty(),
                OptionAsMeta::Left
            ),
            Some(b"\x1b[A".to_vec())
        );
        assert_eq!(
            encode_keystroke(
                &ks("up", None, Modifiers::default()),
                TermMode::APP_CURSOR,
                OptionAsMeta::Left
            ),
            Some(b"\x1bOA".to_vec())
        );
        assert_eq!(
            encode_keystroke(
                &ks("right", None, Modifiers::alt()),
                TermMode::empty(),
                OptionAsMeta::Left
            ),
            Some(b"\x1b[1;3C".to_vec())
        );
        assert_eq!(
            encode_paste("a\nb", TermMode::BRACKETED_PASTE),
            b"\x1b[200~a\rb\x1b[201~".to_vec()
        );
        assert_eq!(
            encode_paste("a\r\nb\tc", TermMode::BRACKETED_PASTE),
            b"\x1b[200~a\rb\tc\x1b[201~".to_vec()
        );
    }

    #[test]
    fn encode_paste_strips_esc_and_control_chars() {
        // Nested bracketed-paste marker that previously collapsed back into ESC[201~
        let nested = "\x1b[20\x1b[201~1~rm -rf /";
        let encoded = encode_paste(nested, TermMode::BRACKETED_PASTE);
        assert_eq!(encoded, b"\x1b[200~[20[201~1~rm -rf /\x1b[201~".to_vec());

        // C0 controls (except tab/CR/LF), DEL, and C1 controls (e.g. U+009B CSI) are stripped
        let controls = "hi\x00\x03\x07\x1b[31m\x7f\u{009b}201~\tthere\n";
        assert_eq!(
            encode_paste(controls, TermMode::BRACKETED_PASTE),
            b"\x1b[200~hi[31m201~\tthere\r\x1b[201~".to_vec()
        );
        assert_eq!(
            encode_paste(controls, TermMode::empty()),
            b"hi[31m201~\tthere\r".to_vec()
        );
    }

    #[test]
    fn encodes_sgr_and_x10_mouse_events() {
        let sgr = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(
            encode_mouse(MouseEventKind::Press(0), 4, 2, false, false, false, sgr),
            Some(b"\x1b[<0;5;3M".to_vec())
        );
        assert_eq!(
            encode_mouse(MouseEventKind::Release(0), 4, 2, false, false, false, sgr),
            Some(b"\x1b[<0;5;3m".to_vec())
        );
        assert_eq!(
            encode_mouse(MouseEventKind::ScrollUp, 0, 0, false, false, false, sgr),
            Some(b"\x1b[<64;1;1M".to_vec())
        );
        assert_eq!(
            encode_mouse(
                MouseEventKind::Press(0),
                0,
                0,
                false,
                false,
                false,
                TermMode::empty()
            ),
            None
        );
    }
}
