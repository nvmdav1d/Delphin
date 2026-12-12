//! Layer 1 zero-config agent detection via PTY foreground process group (`tcgetpgrp` + `libproc` + `KERN_PROCARGS2`).

use std::ffi::CStr;
use std::os::fd::RawFd;

use delphin_ipc::AgentKind;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn proc_pidpath(pid: libc::c_int, buffer: *mut libc::c_void, buffersize: u32) -> libc::c_int;
    fn proc_name(pid: libc::c_int, buffer: *mut libc::c_void, buffersize: u32) -> libc::c_int;
    fn proc_listpgrppids(
        pgrp: libc::pid_t,
        buffer: *mut libc::c_void,
        buffersize: libc::c_int,
    ) -> libc::c_int;
    fn proc_listchildpids(
        ppid: libc::pid_t,
        buffer: *mut libc::c_void,
        buffersize: libc::c_int,
    ) -> libc::c_int;
}

pub fn is_shell_proc(name: &str) -> bool {
    let trimmed = name.trim_start_matches('-').to_ascii_lowercase();
    matches!(trimmed.as_str(), "fish" | "zsh" | "bash" | "sh" | "login")
}

/// Combined foreground inspection used by `AgentRegistry::poll_pane` to avoid scanning
/// `tcgetpgrp` and `proc_listpgrppids` twice when no agent is active.
/// Returns `(detected_agent, is_shell_foreground)`.
pub(crate) fn inspect_foreground(master_fd: RawFd) -> (Option<AgentKind>, bool) {
    if master_fd < 0 {
        return (None, false);
    }
    let pgid = unsafe { libc::tcgetpgrp(master_fd) };
    if pgid <= 0 {
        return (None, false);
    }
    let pids = pgrp_pids(pgid);
    if let Some(kind) = classify_pid_list(&pids) {
        return (Some(kind), false);
    }
    let descendants = collect_descendant_pids(&pids, 32);
    if let Some(kind) = classify_pid_list(&descendants) {
        return (Some(kind), false);
    }

    let fg_name = foreground_name_from(&pids, &descendants, pgid);
    let is_shell = fg_name.as_deref().is_some_and(is_shell_proc);
    (None, is_shell)
}

fn foreground_name_from(
    pids: &[libc::pid_t],
    descendants: &[libc::pid_t],
    pgid: libc::pid_t,
) -> Option<String> {
    let leader_name = process_name(pgid)
        .or_else(|| process_path(pgid).and_then(|p| p.rsplit('/').next().map(str::to_string)));
    if let Some(ref name) = leader_name
        && !is_shell_proc(name)
    {
        return leader_name;
    }
    for &pid in pids {
        if let Some(name) = process_name(pid)
            && !is_shell_proc(&name)
        {
            return Some(name);
        }
    }
    for &pid in descendants.iter().take(24) {
        if let Some(name) = process_name(pid)
            && !is_shell_proc(&name)
        {
            return Some(name);
        }
    }
    leader_name
}

/// Inspect the foreground process group of a PTY master fd and return its short process name
/// (e.g. `"agy"`, `"btop"`, `"cat"`, `"fish"`).
pub fn foreground_process_name(master_fd: RawFd) -> Option<String> {
    if master_fd < 0 {
        return None;
    }
    let pgid = unsafe { libc::tcgetpgrp(master_fd) };
    if pgid <= 0 {
        return None;
    }
    let pids = pgrp_pids(pgid);
    let descendants = collect_descendant_pids(&pids, 24);
    foreground_name_from(&pids, &descendants, pgid)
}

/// Inspect the foreground process group of a PTY master fd and classify if it is a known agent.
pub fn detect_foreground_agent(master_fd: RawFd) -> Option<AgentKind> {
    if master_fd < 0 {
        return None;
    }
    let pgid = unsafe { libc::tcgetpgrp(master_fd) };
    if pgid <= 0 {
        return None;
    }
    let pids = pgrp_pids(pgid);
    if let Some(kind) = classify_pid_list(&pids) {
        return Some(kind);
    }
    let descendants = collect_descendant_pids(&pids, 32);
    classify_pid_list(&descendants)
}

fn classify_pid_list(pids: &[libc::pid_t]) -> Option<AgentKind> {
    for &pid in pids {
        let name = process_name(pid);
        let path = process_path(pid);
        let name_str = name.as_deref().unwrap_or("");
        let path_str = path.as_deref().unwrap_or("");
        if let Some(kind) = classify_process(name_str, path_str, &[]) {
            return Some(kind);
        }
        // Only pay for `KERN_PROCARGS2` sysctl when the process is a script runtime / wrapper.
        if is_wrapper_runtime(name_str, path_str) {
            let argv = process_argv(pid);
            if !argv.is_empty()
                && let Some(kind) = classify_process(name_str, path_str, &argv)
            {
                return Some(kind);
            }
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn child_pids(ppid: libc::pid_t) -> Vec<libc::pid_t> {
    let mut buf = [0i32; 64];
    let bytes = unsafe {
        proc_listchildpids(
            ppid,
            buf.as_mut_ptr().cast(),
            (buf.len() * std::mem::size_of::<i32>()) as libc::c_int,
        )
    };
    if bytes <= 0 {
        return Vec::new();
    }
    let count = (bytes as usize / std::mem::size_of::<i32>()).min(buf.len());
    buf[..count].iter().copied().filter(|&p| p > 0).collect()
}

#[cfg(not(target_os = "macos"))]
fn child_pids(_ppid: libc::pid_t) -> Vec<libc::pid_t> {
    Vec::new()
}

fn collect_descendant_pids(root_pids: &[libc::pid_t], limit: usize) -> Vec<libc::pid_t> {
    let mut visited = Vec::with_capacity(limit);
    let mut queue = std::collections::VecDeque::from(root_pids.to_vec());
    while let Some(pid) = queue.pop_front() {
        for child in child_pids(pid) {
            if root_pids.contains(&child) || visited.contains(&child) {
                continue;
            }
            visited.push(child);
            if visited.len() >= limit {
                return visited;
            }
            queue.push_back(child);
        }
    }
    visited
}

#[cfg(target_os = "macos")]
fn pgrp_pids(pgid: libc::pid_t) -> Vec<libc::pid_t> {
    let mut buf = [0i32; 64];
    let bytes = unsafe {
        proc_listpgrppids(
            pgid,
            buf.as_mut_ptr().cast(),
            (buf.len() * std::mem::size_of::<i32>()) as libc::c_int,
        )
    };
    if bytes <= 0 {
        return vec![pgid];
    }
    let count = (bytes as usize / std::mem::size_of::<i32>()).min(buf.len());
    let mut out = Vec::with_capacity(count.max(1));
    for &pid in &buf[..count] {
        if pid > 0 {
            out.push(pid);
        }
    }
    if out.is_empty() {
        out.push(pgid);
    }
    out
}

#[cfg(not(target_os = "macos"))]
fn pgrp_pids(pgid: libc::pid_t) -> Vec<libc::pid_t> {
    vec![pgid]
}

fn is_wrapper_runtime(name: &str, path: &str) -> bool {
    let base = path.rsplit('/').next().unwrap_or("");
    let check = |s: &str| {
        let lower = s.to_ascii_lowercase();
        let trimmed = lower.trim_start_matches('-');
        matches!(
            trimmed,
            "node"
                | "nodejs"
                | "bun"
                | "deno"
                | "npx"
                | "bunx"
                | "tsx"
                | "ts-node"
                | "python"
                | "python3"
                | "uv"
                | "env"
                | "sh"
                | "bash"
                | "zsh"
        ) || trimmed.starts_with("python3.")
    };
    check(name) || (!base.is_empty() && check(base))
}

/// Match a process name, executable path, or argv (e.g. `node .../claude`) against known coding agents.
pub fn classify_process(name: &str, path: &str, argv: &[String]) -> Option<AgentKind> {
    let n = name.to_ascii_lowercase();
    let p = path.to_ascii_lowercase();
    let base = p.rsplit('/').next().unwrap_or("");
    let check_argv =
        !argv.is_empty() && (is_wrapper_runtime(&n, &p) || (n.is_empty() && p.is_empty()));

    const NEEDLES: [(&str, AgentKind); 6] = [
        ("claude", AgentKind::Claude),
        ("codex", AgentKind::Codex),
        ("opencode", AgentKind::Opencode),
        ("agy", AgentKind::Agy),
        ("antigravity", AgentKind::Agy),
        ("gemini", AgentKind::Gemini),
    ];

    for (needle, kind) in NEEDLES {
        if matches_needle(&n, base, &p, needle) {
            return Some(kind);
        }
        if check_argv
            && argv.iter().take(8).any(|raw_arg| {
                let arg = raw_arg.to_ascii_lowercase();
                matches_argv_needle(&arg, needle)
            })
        {
            return Some(kind);
        }
    }
    None
}

fn matches_name_prefix(s: &str, needle: &str) -> bool {
    s == needle
        || s.strip_prefix(needle)
            .is_some_and(|rest| rest.starts_with('-') || rest.starts_with('.'))
}

fn contains_segment(haystack: &str, needle: &str) -> bool {
    let mut start = 0;
    while let Some(idx) = haystack[start..].find(needle) {
        let pos = start + idx;
        let before_ok = pos == 0 || matches!(haystack.as_bytes()[pos - 1], b'/' | b'@');
        let after_idx = pos + needle.len();
        let after_ok = after_idx == haystack.len()
            || matches!(haystack.as_bytes()[after_idx], b'/' | b'-' | b'.');
        if before_ok && after_ok {
            return true;
        }
        start = pos + 1;
    }
    false
}

fn matches_needle(name: &str, path_base: &str, full_path: &str, needle: &str) -> bool {
    matches_name_prefix(name, needle)
        || matches_name_prefix(path_base, needle)
        || ((full_path.contains("/.local/share/")
            || full_path.contains("/node_modules/")
            || full_path.contains("/.antigravity")
            || full_path.contains("/.gemini/"))
            && contains_segment(full_path, needle))
}

fn matches_argv_needle(arg: &str, needle: &str) -> bool {
    arg == needle || contains_segment(arg, needle)
}

#[cfg(target_os = "macos")]
fn process_argv(pid: libc::pid_t) -> Vec<String> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: libc::size_t = 0;
    let res = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as libc::c_uint,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if res != 0 || !(4..=1024 * 1024).contains(&size) {
        return Vec::new();
    }

    let mut stack_buf = [0u8; 4096];
    let mut heap_buf: Vec<u8> = Vec::new();
    let buf: &mut [u8] = if size <= stack_buf.len() {
        &mut stack_buf[..size]
    } else {
        heap_buf.resize(size, 0);
        &mut heap_buf
    };

    let res = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as libc::c_uint,
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if res != 0 || size < 4 {
        return Vec::new();
    }
    let buf = &buf[..size.min(buf.len())];

    let argc = i32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]).max(0) as usize;
    let mut i = 4;
    // Skip exec_path and trailing NUL padding.
    while i < buf.len() && buf[i] != 0 {
        i += 1;
    }
    while i < buf.len() && buf[i] == 0 {
        i += 1;
    }

    let mut args = Vec::with_capacity(argc.min(8));
    while i < buf.len() && args.len() < argc.min(8) {
        let start = i;
        while i < buf.len() && buf[i] != 0 {
            i += 1;
        }
        if let Ok(s) = std::str::from_utf8(&buf[start..i]) {
            args.push(s.to_string());
        }
        i += 1;
    }
    args
}

#[cfg(not(target_os = "macos"))]
fn process_argv(_pid: libc::pid_t) -> Vec<String> {
    Vec::new()
}

#[cfg(target_os = "macos")]
fn process_path(pid: libc::pid_t) -> Option<String> {
    let mut buf = [0u8; 4096];
    let len = unsafe { proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if len <= 0 {
        return None;
    }
    CStr::from_bytes_until_nul(&buf[..=(len as usize).min(buf.len() - 1)])
        .ok()
        .and_then(|c| c.to_str().ok())
        .map(str::to_string)
}

#[cfg(target_os = "macos")]
fn process_name(pid: libc::pid_t) -> Option<String> {
    let mut buf = [0u8; 256];
    let len = unsafe { proc_name(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if len <= 0 {
        return None;
    }
    CStr::from_bytes_until_nul(&buf[..=(len as usize).min(buf.len() - 1)])
        .ok()
        .and_then(|c| c.to_str().ok())
        .map(str::to_string)
}

#[cfg(not(target_os = "macos"))]
fn process_path(_pid: libc::pid_t) -> Option<String> {
    None
}

#[cfg(not(target_os = "macos"))]
fn process_name(_pid: libc::pid_t) -> Option<String> {
    None
}
