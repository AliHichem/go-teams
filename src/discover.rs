//! Finds running omp sessions by scanning the process table.
//!
//! A session is an omp process. Its transcript is the one omp writes now, from
//! omp's terminal map. The `--restore` path in argv is only the fallback: a
//! process that starts a new session keeps its launch argv. A process with
//! neither is reported with an empty path. Read-only.

use std::fs;
use std::io;
use std::path::Path;

/// One running omp session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    /// Working directory of the process.
    pub cwd: String,
    /// Transcript the process writes; empty when none is known.
    pub path: String,
}

/// Device major of Linux pseudo-terminals (/dev/pts/N).
const PTS_MAJOR: i64 = 136;

/// Lists the omp sessions under `proc_root` (normally `/proc`), sorted by PID.
/// `term_dir` is omp's terminal-to-transcript map (normally
/// `~/.omp/agent/terminal-sessions`); empty disables it. Processes that exit or
/// belong to another user during the scan are skipped.
pub fn scan(proc_root: &Path, term_dir: &Path) -> io::Result<Vec<Process>> {
    let mut out = Vec::new();
    for e in fs::read_dir(proc_root)? {
        let e = e?;
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if !e.file_type()?.is_dir() {
            continue;
        }
        let dir = e.path();
        let raw = match fs::read(dir.join("cmdline")) {
            Ok(raw) => raw,
            Err(err) if skip(&err) => continue,
            Err(err) => return Err(err),
        };
        let args = split_args(&raw);
        if !is_session(&args) {
            continue;
        }
        let cwd = match fs::read_link(dir.join("cwd")) {
            Ok(p) => p.to_string_lossy().into_owned(),
            Err(err) if skip(&err) => continue,
            Err(err) => return Err(err),
        };
        let path = transcript_path(&dir, term_dir, &args);
        out.push(Process { pid, cwd, path });
    }
    out.sort_by_key(|p| p.pid);
    Ok(out)
}

/// Transcript the process at `proc_dir` writes. omp rewrites
/// `terminal-sessions/pts-<n>` when a session starts, so the map names the
/// current transcript even after a new session replaced the one in argv.
/// Without a map entry it falls back to `--restore`, or "" when there is none.
fn transcript_path(proc_dir: &Path, term_dir: &Path, args: &[String]) -> String {
    if let Some(n) = pts_number(proc_dir) {
        let p = terminal_transcript(term_dir, n);
        if !p.is_empty() {
            return p;
        }
    }
    restore_path(args).unwrap_or_default().to_string()
}

/// Pseudo-terminal number of the process at `proc_dir`, from the `tty_nr` field
/// of its stat file. None when the process has no pts.
fn pts_number(proc_dir: &Path) -> Option<i64> {
    let raw = fs::read(proc_dir.join("stat")).ok()?;
    // comm is in parentheses and may contain spaces or ')'; fields follow the last one.
    let i = raw.iter().rposition(|&b| b == b')')?;
    let text = String::from_utf8_lossy(&raw[i + 1..]);
    let f: Vec<&str> = text.split_whitespace().collect();
    if f.len() < 5 {
        // state, ppid, pgrp, session, tty_nr
        return None;
    }
    let dev: i64 = f[4].parse().ok()?;
    // Linux new_encode_dev layout.
    let major = (dev >> 8) & 0xfff;
    let minor = (dev & 0xff) | ((dev >> 12) & 0xfff00);
    (major == PTS_MAJOR).then_some(minor)
}

/// Transcript on line 2 of `term_dir/pts-<n>`, or "" when there is no such
/// file. Line 1 is the cwd.
fn terminal_transcript(term_dir: &Path, n: i64) -> String {
    if term_dir.as_os_str().is_empty() {
        return String::new();
    }
    let Ok(raw) = fs::read_to_string(term_dir.join(format!("pts-{n}"))) else {
        return String::new();
    };
    let lines: Vec<&str> = raw.split('\n').collect();
    if lines.len() < 2 {
        return String::new();
    }
    let p = lines[1].trim();
    if !p.starts_with('/') {
        return String::new();
    }
    p.to_string()
}

/// Whether a /proc read failed only because the process went away or is not
/// ours to read.
fn skip(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
    )
}

/// Splits a `/proc/<pid>/cmdline` buffer, which is NUL-terminated per argument.
fn split_args(raw: &[u8]) -> Vec<String> {
    let s = String::from_utf8_lossy(raw);
    let s = s.strip_suffix('\0').unwrap_or(&s);
    if s.is_empty() {
        return Vec::new();
    }
    s.split('\0').map(str::to_string).collect()
}

/// Whether argv is an omp session. Internal workers started as `omp __omp_*`
/// are not sessions.
fn is_session(args: &[String]) -> bool {
    let Some(first) = args.first() else {
        return false;
    };
    if base(first) != "omp" {
        return false;
    }
    args.get(1).is_none_or(|a| !a.starts_with("__omp_"))
}

/// Transcript named by `--restore`, in either the `--restore <path>` or
/// `--restore=<path>` form.
fn restore_path(args: &[String]) -> Option<&str> {
    for (i, a) in args.iter().enumerate() {
        if a == "--restore" {
            if let Some(next) = args.get(i + 1) {
                return Some(next);
            }
        }
        if let Some(v) = a.strip_prefix("--restore=") {
            return Some(v);
        }
    }
    None
}

/// Last path element, following Go's filepath.Base for the inputs used here.
pub fn base(p: &str) -> &str {
    let t = p.trim_end_matches('/');
    if t.is_empty() {
        return if p.is_empty() { "." } else { "/" };
    }
    t.rsplit('/').next().unwrap_or(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn fake_proc(root: &Path, pid: u32, argv: &[&str], cwd: &str) {
        let dir = root.join(pid.to_string());
        fs::create_dir_all(&dir).unwrap();
        let mut raw = argv.join("\0");
        raw.push('\0');
        fs::write(dir.join("cmdline"), raw).unwrap();
        symlink(cwd, dir.join("cwd")).unwrap();
    }

    #[test]
    fn scan_finds_sessions_with_restore_paths() {
        let root = tempfile::tempdir().unwrap();
        let omp = "/home/agent/.local/share/omp";
        fake_proc(root.path(), 237760, &[omp, "--restore", "/s/david/a.jsonl"], "/app/david");
        fake_proc(root.path(), 109020, &[omp, "--restore=/s/mveek/b.jsonl"], "/app/mveek");
        fake_proc(root.path(), 239518, &["omp"], "/app/jon");
        fake_proc(root.path(), 240000, &["omp", "__omp_worker"], "/app/worker");
        let got = scan(root.path(), Path::new("")).unwrap();
        let want = vec![
            Process { pid: 109020, cwd: "/app/mveek".into(), path: "/s/mveek/b.jsonl".into() },
            Process { pid: 237760, cwd: "/app/david".into(), path: "/s/david/a.jsonl".into() },
            Process { pid: 239518, cwd: "/app/jon".into(), path: String::new() },
        ];
        assert_eq!(got, want);
    }
}
