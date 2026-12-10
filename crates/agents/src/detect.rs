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
    process_name(pgid).or_else(|| {
        process_path(pgid).and_then(|p| p.rsplit('/').next().map(str::to_string))
    })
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
    for pid in pids {
        let name = process_name(pid);
        let path = process_path(pid);
        let argv = process_argv(pid);
        if let Some(kind) = classify_process(
            name.as_deref().unwrap_or(""),
            path.as_deref().unwrap_or(""),
            &argv,
        ) {
            return Some(kind);
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn pgrp_pids(pgid: libc::pid_t) -> Vec<libc::pid_t> {
    let mut buf = [0i32; 32];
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

/// Match a process name, executable path, or argv (e.g. `node .../claude`) against known coding agents.
pub fn classify_process(name: &str, path: &str, argv: &[String]) -> Option<AgentKind> {
    let n = name.to_ascii_lowercase();
    let p = path.to_ascii_lowercase();
    let argv_lower: Vec<String> = argv.iter().map(|a| a.to_ascii_lowercase()).collect();

    for (needle, kind) in [
        ("claude", AgentKind::Claude),
        ("codex", AgentKind::Codex),
        ("opencode", AgentKind::Opencode),
        ("agy", AgentKind::Agy),
        ("antigravity", AgentKind::Agy),
        ("gemini", AgentKind::Gemini),
    ] {
        if matches_needle(&n, &p, needle)
            || argv_lower.iter().take(8).any(|arg| {
                arg == needle
                    || arg.ends_with(&format!("/{needle}"))
                    || arg.contains(&format!("/{needle}/"))
                    || arg.contains(&format!("/{needle}-"))
                    || arg.contains(&format!("/{needle}."))
                    || arg.contains(&format!("@{needle}/"))
            })
        {
            return Some(kind);
        }
    }
    None
}

fn matches_needle(name: &str, path: &str, needle: &str) -> bool {
    name == needle || name.starts_with(&format!("{needle}-")) || path.contains(&format!("/{needle}"))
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

    let mut buf = vec![0u8; size];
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
    buf.truncate(size);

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
