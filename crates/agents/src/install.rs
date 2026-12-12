//! Idempotent, backup-first hook installers for Claude Code, Codex, OpenCode, and agy.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use delphin_ipc::AgentKind;
use serde_json::{Map, Value, json};

const DELPHIN_MARKER: &str = "delphin-notify";

#[derive(Debug, Clone)]
pub struct HookTarget {
    pub agent: AgentKind,
    pub config_path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct AgentInstallStatus {
    pub agent: AgentKind,
    pub installed: bool,
    pub hooks_installed: bool,
    pub config_path: PathBuf,
}

pub fn resolve_notify_bin() -> String {
    let raw = resolve_notify_bin_unquoted();
    if raw.contains(' ') {
        return format!("\"{raw}\"");
    }
    raw
}

fn resolve_notify_bin_unquoted() -> String {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join(DELPHIN_MARKER);
        if sibling.is_file() {
            return sibling.to_string_lossy().into_owned();
        }
    }
    DELPHIN_MARKER.to_string()
}

pub fn is_agent_installed(home: &Path, agent: AgentKind) -> bool {
    match agent {
        AgentKind::Claude => home.join(".claude").exists() || command_exists("claude"),
        AgentKind::Codex => home.join(".codex").exists() || command_exists("codex"),
        AgentKind::Opencode => {
            home.join(".config").join("opencode").exists() || command_exists("opencode")
        }
        AgentKind::Agy => {
            home.join(".gemini").join("antigravity-cli").exists()
                || home.join(".gemini").join("antigravity").exists()
                || command_exists("agy")
        }
        AgentKind::Gemini => {
            home.join(".gemini").join("settings.json").exists() || command_exists("gemini")
        }
    }
}

pub fn inspect_agent_statuses(home: &Path) -> Vec<AgentInstallStatus> {
    let specs = [
        (
            AgentKind::Agy,
            home.join(".gemini").join("config").join("hooks.json"),
        ),
        (
            AgentKind::Claude,
            home.join(".claude").join("settings.json"),
        ),
        (AgentKind::Codex, home.join(".codex").join("config.toml")),
        (
            AgentKind::Opencode,
            home.join(".config")
                .join("opencode")
                .join("plugins")
                .join("delphin.ts"),
        ),
        (
            AgentKind::Gemini,
            home.join(".gemini").join("settings.json"),
        ),
    ];
    specs
        .into_iter()
        .map(|(agent, config_path)| {
            let installed = is_agent_installed(home, agent);
            let hooks_installed = config_path
                .exists()
                .then(|| std::fs::read_to_string(&config_path).ok())
                .flatten()
                .is_some_and(|raw| raw.contains(DELPHIN_MARKER));
            AgentInstallStatus {
                agent,
                installed,
                hooks_installed,
                config_path,
            }
        })
        .collect()
}

/// Detect which agents appear to be installed on this machine and return the config files Delphin will edit.
pub fn detect_installed_targets(home: &Path) -> Vec<HookTarget> {
    let mut targets = Vec::new();
    let claude_dir = home.join(".claude");
    if claude_dir.exists() || command_exists("claude") {
        targets.push(HookTarget {
            agent: AgentKind::Claude,
            config_path: claude_dir.join("settings.json"),
        });
    }
    let codex_dir = home.join(".codex");
    if codex_dir.exists() || command_exists("codex") {
        targets.push(HookTarget {
            agent: AgentKind::Codex,
            config_path: codex_dir.join("config.toml"),
        });
    }
    let opencode_dir = home.join(".config").join("opencode");
    if opencode_dir.exists() || command_exists("opencode") {
        targets.push(HookTarget {
            agent: AgentKind::Opencode,
            config_path: opencode_dir.join("plugins").join("delphin.ts"),
        });
    }
    let gemini_cfg_dir = home.join(".gemini").join("config");
    if is_agent_installed(home, AgentKind::Agy) || gemini_cfg_dir.exists() {
        targets.push(HookTarget {
            agent: AgentKind::Agy,
            config_path: gemini_cfg_dir.join("hooks.json"),
        });
    }
    if is_agent_installed(home, AgentKind::Gemini) {
        targets.push(HookTarget {
            agent: AgentKind::Gemini,
            config_path: home.join(".gemini").join("settings.json"),
        });
    }
    targets
}

fn command_exists(bin: &str) -> bool {
    if std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(bin).is_file()))
    {
        return true;
    }
    let mut extra_dirs = vec![
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        extra_dirs.push(home.join(".local/bin"));
        extra_dirs.push(home.join(".cargo/bin"));
        extra_dirs.push(home.join(".npm-global/bin"));
    }
    extra_dirs.into_iter().any(|dir| dir.join(bin).is_file())
}

/// Install hooks for all detected agents (idempotent; creates `*.delphin-bak` before first edit).
pub fn install_all(home: &Path) -> Result<Vec<PathBuf>> {
    let mut edited = Vec::new();
    for target in detect_installed_targets(home) {
        install_target(&target)?;
        edited.push(target.config_path);
    }
    Ok(edited)
}

/// Install hooks only for the user-selected coding agent harnesses (even if not yet in PATH).
pub fn install_selected(home: &Path, selected: &[AgentKind]) -> Result<Vec<PathBuf>> {
    let mut edited = Vec::new();
    for target in all_known_targets(home) {
        if selected.contains(&target.agent) {
            install_target(&target)?;
            edited.push(target.config_path);
        }
    }
    Ok(edited)
}

/// Return config paths for every supported coding agent harness.
pub fn all_known_targets(home: &Path) -> Vec<HookTarget> {
    inspect_agent_statuses(home)
        .into_iter()
        .map(|s| HookTarget {
            agent: s.agent,
            config_path: s.config_path,
        })
        .collect()
}

/// Remove Delphin-tagged hook entries from all agent config files.
pub fn remove_all(home: &Path) -> Result<Vec<PathBuf>> {
    let mut edited = Vec::new();
    for target in all_known_targets(home) {
        let has_legacy_opencode = target.agent == AgentKind::Opencode
            && target
                .config_path
                .parent()
                .and_then(|p| p.parent())
                .is_some_and(|opencode_dir| {
                    opencode_dir.join("plugin").join("delphin.ts").exists()
                });
        let has_marker = target.config_path.exists()
            && (target.agent == AgentKind::Opencode
                || std::fs::read_to_string(&target.config_path)
                    .is_ok_and(|raw| raw.contains(DELPHIN_MARKER)));
        if has_marker || has_legacy_opencode {
            remove_target(&target)?;
            edited.push(target.config_path);
        }
    }
    Ok(edited)
}

pub fn install_target(target: &HookTarget) -> Result<()> {
    backup_once(&target.config_path)?;
    match target.agent {
        AgentKind::Claude => install_claude(&target.config_path),
        AgentKind::Codex => install_codex(&target.config_path),
        AgentKind::Opencode => install_opencode(&target.config_path),
        AgentKind::Agy => install_agy(&target.config_path),
        AgentKind::Gemini => install_gemini(&target.config_path),
    }
}

pub fn remove_target(target: &HookTarget) -> Result<()> {
    match target.agent {
        AgentKind::Claude => remove_json_hooks(&target.config_path),
        AgentKind::Codex => remove_codex(&target.config_path),
        AgentKind::Opencode => {
            if target.config_path.exists() {
                std::fs::remove_file(&target.config_path)?;
            }
            // Also clean up legacy singular `plugin/delphin.ts` if present.
            if let Some(legacy) = target
                .config_path
                .parent()
                .and_then(|p| p.parent())
                .map(|opencode_dir| opencode_dir.join("plugin").join("delphin.ts"))
                && legacy.exists()
            {
                let _ = std::fs::remove_file(&legacy);
            }
            Ok(())
        }
        AgentKind::Agy | AgentKind::Gemini => remove_json_hooks(&target.config_path),
    }
}

fn backup_once(path: &Path) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let mut bak = path.as_os_str().to_os_string();
    bak.push(".delphin-bak");
    let bak_path = PathBuf::from(bak);
    if !bak_path.exists() {
        std::fs::copy(path, &bak_path).with_context(|| format!("backing up {}", path.display()))?;
    }
    Ok(())
}

fn read_json_or_empty(path: &Path) -> Result<Value> {
    match std::fs::read_to_string(path) {
        Ok(raw) if raw.trim().is_empty() => Ok(Value::Object(Map::new())),
        Ok(raw) => {
            serde_json::from_str(&raw).with_context(|| format!("parsing {}", path.display()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Object(Map::new())),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

fn write_json(path: &Path, val: &Value) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, serde_json::to_string_pretty(val)? + "\n")?;
    Ok(())
}

fn install_nested_json_hooks(
    path: &Path,
    agent_arg: &str,
    label: &str,
    events: &[(&str, &str)],
) -> Result<()> {
    let mut root = read_json_or_empty(path)?;
    let hooks = root
        .as_object_mut()
        .with_context(|| format!("{label} must be an object"))?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("hooks must be an object")?;
    let bin = resolve_notify_bin();

    for &(event_name, arg) in events {
        let cmd = format!("{bin} {agent_arg} {arg}");
        let marker_cmd = format!("{agent_arg} {arg}");
        let arr = hooks
            .entry(event_name)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .context("hook event list must be an array")?;

        let mut found = false;
        for entry in arr.iter_mut() {
            let mut matched_delphin = false;
            if let Some(inner) = entry.get_mut("hooks").and_then(Value::as_array_mut) {
                for hook in inner.iter_mut() {
                    if let Some(existing_cmd) = hook.get("command").and_then(Value::as_str)
                        && existing_cmd.contains(DELPHIN_MARKER)
                        && existing_cmd.contains(&marker_cmd)
                    {
                        found = true;
                        matched_delphin = true;
                        if existing_cmd != cmd
                            && let Some(obj) = hook.as_object_mut()
                        {
                            obj.insert("command".into(), Value::String(cmd.clone()));
                        }
                    }
                }
            } else {
                let s = entry.to_string();
                if s.contains(DELPHIN_MARKER) && s.contains(&marker_cmd) {
                    found = true;
                }
            }
            // Repair older Delphin entries that wrote `"matcher": ""` (invalid on Claude
            // non-matcher events like Stop / UserPromptSubmit / SessionStart / SessionEnd).
            if matched_delphin
                && let Some(obj) = entry.as_object_mut()
                && obj.get("matcher").and_then(Value::as_str) == Some("")
            {
                obj.remove("matcher");
            }
        }
        if !found {
            arr.push(json!({
                "hooks": [{ "type": "command", "command": cmd }]
            }));
        }
    }
    write_json(path, &root)
}

fn install_claude(path: &Path) -> Result<()> {
    install_nested_json_hooks(
        path,
        "claude",
        "Claude settings.json",
        &[
            ("SessionStart", "session_start"),
            ("UserPromptSubmit", "working"),
            ("PreToolUse", "working"),
            ("PostToolUse", "working"),
            ("Notification", "needs_input"),
            ("PermissionRequest", "needs_input"),
            ("Stop", "done"),
            ("SessionEnd", "session_end"),
        ],
    )
}

fn install_agy(path: &Path) -> Result<()> {
    let mut root = read_json_or_empty(path)?;
    let hooks = root
        .as_object_mut()
        .context("agy hooks.json must be an object")?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .context("hooks must be an object")?;
    let bin = resolve_notify_bin();

    for (event_name, arg) in [
        ("PreToolUse", "working"),
        ("PostToolUse", "working"),
        ("Notification", "needs_input"),
        ("Stop", "done"),
    ] {
        let cmd = format!("{bin} agy {arg}");
        let marker_cmd = format!("agy {arg}");
        let arr = hooks
            .entry(event_name)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .context("hook event list must be an array")?;
        let mut found = false;
        for entry in arr.iter_mut() {
            if let Some(existing_cmd) = entry.get("command").and_then(Value::as_str)
                && existing_cmd.contains(DELPHIN_MARKER)
                && existing_cmd.contains(&marker_cmd)
            {
                found = true;
                if existing_cmd != cmd
                    && let Some(obj) = entry.as_object_mut()
                {
                    obj.insert("command".into(), Value::String(cmd.clone()));
                }
            }
        }
        if !found {
            arr.push(json!({
                "type": "command",
                "command": cmd
            }));
        }
    }
    write_json(path, &root)
}

fn install_gemini(path: &Path) -> Result<()> {
    install_nested_json_hooks(
        path,
        "gemini",
        "Gemini settings.json",
        &[
            ("BeforeAgent", "working"),
            ("PreToolUse", "working"),
            ("PostToolUse", "working"),
            ("Notification", "needs_input"),
            ("AfterAgent", "done"),
        ],
    )
}

fn remove_json_hooks(path: &Path) -> Result<()> {
    let mut root = read_json_or_empty(path)?;
    let mut modified = false;
    if let Some(hooks) = root.get_mut("hooks").and_then(Value::as_object_mut) {
        for (_k, v) in hooks.iter_mut() {
            if let Some(arr) = v.as_array_mut() {
                let before = arr.len();
                arr.retain(|entry| !entry.to_string().contains(DELPHIN_MARKER));
                if arr.len() != before {
                    modified = true;
                }
            }
        }
    }
    if modified {
        write_json(path, &root)?;
    }
    Ok(())
}

fn read_toml_or_empty(path: &Path) -> Result<toml_edit::DocumentMut> {
    match std::fs::read_to_string(path) {
        Ok(raw) if raw.trim().is_empty() => Ok(toml_edit::DocumentMut::new()),
        Ok(raw) => raw
            .parse()
            .with_context(|| format!("parsing {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(toml_edit::DocumentMut::new()),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

fn install_codex(path: &Path) -> Result<()> {
    let mut doc = read_toml_or_empty(path)?;
    let bin = resolve_notify_bin_unquoted();
    let mut arr = toml_edit::Array::new();
    arr.push(bin);
    arr.push("codex");
    doc["notify"] = toml_edit::value(arr);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, doc.to_string())?;
    Ok(())
}

fn remove_codex(path: &Path) -> Result<()> {
    let mut doc = read_toml_or_empty(path)?;
    if let Some(item) = doc.get("notify")
        && item.to_string().contains(DELPHIN_MARKER)
    {
        doc.remove("notify");
        std::fs::write(path, doc.to_string())?;
    }
    Ok(())
}

fn install_opencode(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Remove legacy singular `plugin/delphin.ts` if Delphin previously wrote it there.
    if let Some(legacy) = path
        .parent()
        .and_then(|p| p.parent())
        .map(|opencode_dir| opencode_dir.join("plugin").join("delphin.ts"))
        && legacy != path
        && legacy.exists()
        && std::fs::read_to_string(&legacy).is_ok_and(|s| s.contains(DELPHIN_MARKER))
    {
        let _ = std::fs::remove_file(&legacy);
    }

    let raw_bin = resolve_notify_bin();
    let unquoted_bin = raw_bin.trim_matches('"');
    let bin_json =
        serde_json::to_string(unquoted_bin).unwrap_or_else(|_| "\"delphin-notify\"".into());

    let plugin_ts = format!(
        r#"// Auto-installed by Delphin terminal (delphin-notify)
import {{ spawn }} from "node:child_process";

const NOTIFY_BIN = {bin_json};

function send(event: string, payload: Record<string, unknown>) {{
  if (!process.env.DELPHIN_SOCK) return;
  try {{
    const child = spawn(NOTIFY_BIN, ["opencode", event], {{
      stdio: ["pipe", "ignore", "ignore"],
    }});
    child.on("error", () => {{
      if (NOTIFY_BIN !== "delphin-notify") {{
        try {{
          const fallback = spawn("delphin-notify", ["opencode", event], {{
            stdio: ["pipe", "ignore", "ignore"],
          }});
          fallback.on("error", () => {{}});
          fallback.stdin?.on("error", () => {{}});
          fallback.stdin?.end(JSON.stringify(payload));
        }} catch {{}}
      }}
    }});
    child.stdin?.on("error", () => {{}});
    child.stdin?.end(JSON.stringify(payload));
  }} catch {{}}
}}

export default {{
  id: "delphin-notify",
  async setup(ctx: any) {{
    const baseCwd = process.cwd();
    const subs: Array<{{ dispose?: () => void }} | void> = [];

    if (ctx?.event?.subscribe) {{
      subs.push(
        await ctx.event.subscribe((ev: any) => {{
          const type = ev?.type;
          const props = (ev?.properties ?? {{}}) as Record<string, unknown>;
          switch (type) {{
            case "session.created":
            case "session.idle":
            case "session.error":
            case "permission.asked":
            case "permission.updated":
            case "permission.replied":
            case "message.updated":
              send(type, {{ ...props, directory: props.directory ?? baseCwd }});
              break;
            case "session.status": {{
              const statusType = (props.status as {{ type?: string }} | undefined)?.type;
              const mapped = statusType === "idle" ? "session.idle" : "message.updated";
              send(mapped, {{ ...props, directory: props.directory ?? baseCwd }});
              break;
            }}
          }}
        }}),
      );
    }}

    if (ctx?.tool?.hook) {{
      subs.push(
        await ctx.tool.hook("execute.before", (input: any) => {{
          send("working", {{
            tool_name: input?.tool,
            session_id: input?.sessionID,
            directory: baseCwd,
          }});
        }}),
      );
    }}

    return () => {{
      for (const s of subs) {{
        try {{
          s?.dispose?.();
        }} catch {{}}
      }}
    }};
  }},
}};
"#
    );
    std::fs::write(path, plugin_ts)?;
    Ok(())
}
