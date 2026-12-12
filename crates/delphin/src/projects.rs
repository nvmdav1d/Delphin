//! Fast off-thread Project / Git Repo Switcher discovery (zero git subprocess overhead).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone)]
pub struct ProjectEntry {
    pub name: String,
    pub path: PathBuf,
    pub display_path: String,
    pub branch: Option<String>,
    pub is_git: bool,
    pub modified_unix: u64,
}

const DEFAULT_SCAN_ROOTS: &[&str] = &[
    "Projects",
    "Developer",
    "code",
    "src",
    "workspace",
    "workspaces",
    "repos",
    "git",
    "Desktop",
    "Documents/GitHub",
];

/// Read the active git branch directly from `<repo>/.git/HEAD` without spawning a subprocess.
pub fn read_git_branch_fast(repo_dir: &Path) -> Option<String> {
    let dot_git = repo_dir.join(".git");
    let head_path = if dot_git.is_dir() {
        dot_git.join("HEAD")
    } else if dot_git.is_file() {
        // Git worktree or submodule: `.git` file contains `gitdir: <path>`.
        let raw = std::fs::read_to_string(&dot_git).ok()?;
        let gitdir = raw.trim().strip_prefix("gitdir:")?.trim();
        let resolved = if Path::new(gitdir).is_absolute() {
            PathBuf::from(gitdir)
        } else {
            repo_dir.join(gitdir)
        };
        resolved.join("HEAD")
    } else {
        return None;
    };

    let head = std::fs::read_to_string(head_path).ok()?;
    let trimmed = head.trim();
    if let Some(branch) = trimmed.strip_prefix("ref: refs/heads/") {
        Some(branch.to_string())
    } else if trimmed.len() >= 7 {
        Some(trimmed[..7].to_string())
    } else {
        None
    }
}

fn dir_mtime_unix(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn shorten_with_home(path: &Path, home: &Path) -> String {
    if let Ok(rel) = path.strip_prefix(home) {
        if rel.as_os_str().is_empty() {
            "~".to_string()
        } else {
            format!("~/{}", rel.display())
        }
    } else {
        path.display().to_string()
    }
}

fn is_skipped_dir_name(name: &str) -> bool {
    name.starts_with('.')
        || matches!(
            name,
            "node_modules" | "target" | "dist" | "build" | "vendor" | "venv" | ".venv" | "Library"
        )
}

fn scan_dir_for_git_repos(
    dir: &Path,
    depth: usize,
    max_depth: usize,
    home: &Path,
    seen: &mut HashSet<PathBuf>,
    out: &mut Vec<ProjectEntry>,
) {
    if depth > max_depth || out.len() >= 200 {
        return;
    }
    if dir.join(".git").exists() {
        let canonical = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
        if seen.insert(canonical.clone()) {
            let name = dir
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("project")
                .to_string();
            let branch = read_git_branch_fast(dir);
            out.push(ProjectEntry {
                name,
                display_path: shorten_with_home(dir, home),
                path: dir.to_path_buf(),
                branch,
                is_git: true,
                modified_unix: dir_mtime_unix(dir),
            });
        }
        return;
    }
    if depth == max_depth {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if is_skipped_dir_name(name_str) {
            continue;
        }
        scan_dir_for_git_repos(&entry.path(), depth + 1, max_depth, home, seen, out);
    }
}

/// Discover git repos and active/recent project directories off the UI thread.
pub fn discover_projects(home: &Path, active_cwds: &[PathBuf]) -> Vec<ProjectEntry> {
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut out: Vec<ProjectEntry> = Vec::new();

    // Always include active/open directories first.
    for cwd in active_cwds {
        if !cwd.is_dir() || cwd == home || cwd.as_os_str() == "/" {
            continue;
        }
        let canonical = std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.clone());
        if seen.insert(canonical) {
            let name = cwd
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("folder")
                .to_string();
            let branch = read_git_branch_fast(cwd);
            let is_git = branch.is_some();
            out.push(ProjectEntry {
                name,
                display_path: shorten_with_home(cwd, home),
                path: cwd.clone(),
                branch,
                is_git,
                modified_unix: dir_mtime_unix(cwd).saturating_add(10_000_000),
            });
        }
    }

    for rel in DEFAULT_SCAN_ROOTS {
        let root = home.join(rel);
        if root.is_dir() {
            scan_dir_for_git_repos(&root, 0, 2, home, &mut seen, &mut out);
        }
    }

    out.sort_by(|a, b| {
        b.modified_unix.cmp(&a.modified_unix).then_with(|| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
        })
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_git_branch_and_discovers_repos() {
        let base = std::env::temp_dir().join(format!(
            "delphin-proj-test-{}",
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let repo = base.join("Projects").join("demo-app");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::write(repo.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();

        assert_eq!(read_git_branch_fast(&repo).as_deref(), Some("main"));
        let found = discover_projects(&base, &[]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "demo-app");
        assert_eq!(found[0].branch.as_deref(), Some("main"));
        assert!(found[0].is_git);

        let _ = std::fs::remove_dir_all(&base);
    }
}
