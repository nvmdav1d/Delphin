//! Working directory of a PTY's processes, asked from the kernel.
//!
//! OSC 7 alone is not enough: macOS zsh and bash only emit it under Apple Terminal.

use std::os::fd::RawFd;
use std::path::PathBuf;

/// Current working directory of `pid`.
#[cfg(target_os = "macos")]
pub fn process_cwd(pid: libc::pid_t) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;

    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
    let written = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            (&raw mut info).cast(),
            size,
        )
    };
    if written < size {
        return None;
    }
    let bytes: Vec<u8> = info
        .pvi_cdir
        .vip_path
        .as_flattened()
        .iter()
        .map(|&c| c as u8)
        .take_while(|&b| b != 0)
        .collect();
    (!bytes.is_empty()).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(&bytes)))
}

#[cfg(not(target_os = "macos"))]
pub fn process_cwd(pid: libc::pid_t) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

/// Directory of the foreground process group, falling back to the PTY's child.
pub(crate) fn pty_cwd(master_fd: RawFd, child_pid: u32) -> Option<PathBuf> {
    let foreground = (master_fd >= 0)
        .then(|| unsafe { libc::tcgetpgrp(master_fd) })
        .filter(|&pgid| pgid > 0)
        .and_then(process_cwd);
    foreground.or_else(|| process_cwd(child_pid as libc::pid_t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_directory_of_a_child_process() {
        let dir = std::env::temp_dir().canonicalize().unwrap();
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("5")
            .current_dir(&dir)
            .spawn()
            .unwrap();
        let found = process_cwd(child.id() as libc::pid_t);
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(found, Some(dir));
    }

    #[test]
    fn unknown_process_has_no_directory() {
        assert_eq!(process_cwd(-1), None);
    }

    #[test]
    fn follows_cd_in_a_zsh_that_sends_no_osc7() {
        use alacritty_terminal::event_loop::Msg;
        use std::time::{Duration, Instant};

        let target = PathBuf::from("/usr/share").canonicalize().unwrap();
        let pty = crate::pty::spawn_pty(&crate::pty::SpawnOptions {
            shell: "/bin/zsh".into(),
            shell_args: vec!["-f".into()],
            working_directory: Some("/".into()),
            ..Default::default()
        })
        .unwrap();
        pty.sender
            .send(Msg::Input(b"cd /usr/share\n".to_vec().into()))
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut found = None;
        while found.as_ref() != Some(&target) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            found = pty_cwd(pty.raw_fd, pty.child_pid);
        }
        let _ = pty.sender.send(Msg::Shutdown);
        assert_eq!(found, Some(target));
    }
}
