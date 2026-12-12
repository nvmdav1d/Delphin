//! Fast, zero-async hook helper invoked by agent hooks (`claude`, `codex`, `opencode`, `agy`).
//! No-op outside Delphin (`$DELPHIN_SOCK` unset). Also supports `--install` / `--remove`.

use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};

use base64::Engine;
use delphin_agents::{install_all, parse_hook_payload, remove_all};
use delphin_ipc::{IpcMessage, send_sync};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return;
    }

    match args[0].as_str() {
        "--install" => {
            let home = home_dir();
            match install_all(&home) {
                Ok(paths) => {
                    for p in paths {
                        println!("installed hooks in {}", p.display());
                    }
                }
                Err(e) => {
                    eprintln!("delphin-notify --install failed: {e}");
                    std::process::exit(1);
                }
            }
            return;
        }
        "--remove" => {
            let home = home_dir();
            match remove_all(&home) {
                Ok(paths) => {
                    for p in paths {
                        println!("removed hooks from {}", p.display());
                    }
                }
                Err(e) => {
                    eprintln!("delphin-notify --remove failed: {e}");
                    std::process::exit(1);
                }
            }
            return;
        }
        "--img" => {
            if let Err(e) = print_inline_image(&args[1..]) {
                eprintln!("delphin-notify --img failed: {e}");
                std::process::exit(1);
            }
            return;
        }
        _ => {}
    }

    // Outside Delphin: silent no-op.
    let Ok(sock) = std::env::var("DELPHIN_SOCK") else {
        return;
    };
    let Ok(pane_id) = std::env::var("DELPHIN_PANE_ID") else {
        return;
    };
    if sock.is_empty() || pane_id.is_empty() {
        return;
    }

    let agent_arg = &args[0];
    let mut event_hint: Option<&str> = None;
    let mut json_from_arg: Option<&str> = None;

    for arg in &args[1..] {
        let trimmed = arg.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('{') {
            json_from_arg = Some(arg.as_str());
        } else if event_hint.is_none() {
            event_hint = Some(trimmed);
        }
    }

    const MAX_STDIN_BYTES: u64 = 1024 * 1024;
    let stdin_buf = if json_from_arg.is_none() && !std::io::stdin().is_terminal() {
        let mut s = String::new();
        let _ = std::io::stdin()
            .take(MAX_STDIN_BYTES)
            .read_to_string(&mut s);
        (!s.trim().is_empty()).then_some(s)
    } else {
        None
    };

    let json_input = json_from_arg.or(stdin_buf.as_deref());
    let Some(parsed) = parse_hook_payload(agent_arg, event_hint, json_input) else {
        return;
    };

    let msg = IpcMessage::AgentEvent {
        pane_id,
        agent: parsed.agent,
        event: parsed.event,
        session_id: parsed.session_id,
        cwd: parsed.cwd,
        message: parsed.message,
        tool_name: parsed.tool_name,
    };
    let _ = send_sync(Path::new(&sock), &msg);
}

fn print_inline_image(args: &[String]) -> Result<(), String> {
    const MAX_IMAGE_BYTES: u64 = 64 * 1024 * 1024;
    let mut path: Option<&str> = None;
    let mut width: Option<&str> = None;
    let mut height: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--width" | "-w" => {
                i += 1;
                let val = args
                    .get(i)
                    .map(String::as_str)
                    .ok_or_else(|| "missing value after --width".to_string())?;
                width = Some(val);
            }
            "--height" | "-h" => {
                i += 1;
                let val = args
                    .get(i)
                    .map(String::as_str)
                    .ok_or_else(|| "missing value after --height".to_string())?;
                height = Some(val);
            }
            other if path.is_none() => path = Some(other),
            other => return Err(format!("unexpected argument: {other}")),
        }
        i += 1;
    }
    let path_str = path.ok_or_else(|| {
        "usage: delphin-notify --img <path> [--width <spec>] [--height <spec>]".to_string()
    })?;
    let p = Path::new(path_str);
    let meta = std::fs::metadata(p).map_err(|e| format!("reading {path_str}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("{path_str} is not a regular file"));
    }
    if meta.len() > MAX_IMAGE_BYTES {
        return Err(format!(
            "{path_str} exceeds max inline image size ({} bytes)",
            MAX_IMAGE_BYTES
        ));
    }
    let data = std::fs::read(p).map_err(|e| format!("reading {path_str}: {e}"))?;
    let engine = base64::engine::general_purpose::STANDARD;
    let name_b64 = p
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| engine.encode(n.as_bytes()))
        .unwrap_or_default();
    let payload_b64 = engine.encode(&data);

    let mut params = format!("inline=1;size={}", data.len());
    if !name_b64.is_empty() {
        params.push_str(&format!(";name={name_b64}"));
    }
    if let Some(w) = width {
        validate_osc_param("width", w)?;
        params.push_str(&format!(";width={w}"));
    }
    if let Some(h) = height {
        validate_osc_param("height", h)?;
        params.push_str(&format!(";height={h}"));
    }

    let mut out = std::io::stdout().lock();
    writeln!(out, "\x1b]1337;File={params}:{payload_b64}\x07")
        .map_err(|e| format!("writing stdout: {e}"))?;
    out.flush().map_err(|e| format!("flushing stdout: {e}"))?;
    Ok(())
}

fn validate_osc_param(name: &str, val: &str) -> Result<(), String> {
    if val.is_empty()
        || val
            .bytes()
            .any(|b| b < 0x20 || b == b';' || b == b':' || b == 0x7f)
    {
        return Err(format!("invalid {name} value"));
    }
    Ok(())
}

fn home_dir() -> PathBuf {
    std::env::var("HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}
