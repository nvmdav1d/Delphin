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
        if arg.trim_start().starts_with('{') {
            json_from_arg = Some(arg.as_str());
        } else if event_hint.is_none() {
            event_hint = Some(arg.as_str());
        }
    }

    let stdin_buf = if json_from_arg.is_none() && !std::io::stdin().is_terminal() {
        let mut s = String::new();
        let _ = std::io::stdin().read_to_string(&mut s);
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
    let mut path: Option<&str> = None;
    let mut width: Option<&str> = None;
    let mut height: Option<&str> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--width" | "-w" => {
                i += 1;
                width = args.get(i).map(String::as_str);
            }
            "--height" | "-h" => {
                i += 1;
                height = args.get(i).map(String::as_str);
            }
            other if path.is_none() => path = Some(other),
            _ => {}
        }
        i += 1;
    }
    let path_str = path.ok_or_else(|| "usage: delphin-notify --img <path> [--width <spec>] [--height <spec>]".to_string())?;
    let p = Path::new(path_str);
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
        params.push_str(&format!(";width={w}"));
    }
    if let Some(h) = height {
        params.push_str(&format!(";height={h}"));
    }

    let mut out = std::io::stdout().lock();
    writeln!(out, "\x1b]1337;File={params}:{payload_b64}\x07")
        .map_err(|e| format!("writing stdout: {e}"))?;
    out.flush().map_err(|e| format!("flushing stdout: {e}"))?;
    Ok(())
}

fn home_dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".to_string()))
}
