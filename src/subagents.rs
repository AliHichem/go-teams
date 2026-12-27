//! Lists a session's subagent transcripts: omp stores each subagent's
//! transcript as `<parent-session-stem>/<Name>.jsonl` beside the parent's file,
//! with the parent's path in its `parentSession` header. Only `.jsonl` files
//! whose stem is not `changes` can be subagents; the header check in
//! [`super::model`] keeps change logs out.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The subagent transcripts of the session at `parent_path`, sorted by file
/// name. The directory is the parent transcript's stem as a directory;
/// missing directories and read errors yield an empty list.
pub fn list(parent_path: &str) -> Vec<String> {
    let parent = Path::new(parent_path);
    let Some(stem) = parent.file_stem() else {
        return Vec::new();
    };
    let dir: PathBuf = parent.with_file_name(stem);
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut paths: Vec<String> = rd
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.ends_with(".jsonl") && n != "changes.jsonl")
        .map(|n| dir.join(n).to_string_lossy().into_owned())
        .collect();
    paths.sort_unstable();
    paths
}

/// The subagent transcripts of every session in `parents`, keyed by parent
/// path. Parents without a transcript contribute nothing.
pub fn by_parent(parents: &[String]) -> HashMap<String, Vec<String>> {
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    for p in parents {
        if p.is_empty() {
            continue;
        }
        let subs = list(p);
        if !subs.is_empty() {
            out.insert(p.clone(), subs);
        }
    }
    out
}

/// Reads one line of `path`, for a transcript's session header. None when
/// the file does not exist or has no first line.
pub fn first_line(path: &str) -> io::Result<Option<String>> {
    use std::io::BufRead;
    let f = fs::File::open(path)?;
    let mut lines = std::io::BufReader::new(f).lines();
    match lines.next() {
        Some(Ok(l)) => Ok(Some(l)),
        Some(Err(e)) => Err(e),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_finds_subagent_files_only() {
        let dir = tempfile::tempdir().unwrap();
        let stem = dir.path().join("2026-01-01_abc");
        std::fs::create_dir(&stem).unwrap();
        std::fs::write(stem.join("Probe.jsonl"), "").unwrap();
        std::fs::write(stem.join("changes.jsonl"), "").unwrap();
        std::fs::write(stem.join("notes.txt"), "").unwrap();
        let parent = dir.path().join("2026-01-01_abc.jsonl");
        let got = list(&parent.to_string_lossy());
        assert_eq!(got.len(), 1);
        assert!(got[0].ends_with("Probe.jsonl"));
    }

    #[test]
    fn list_missing_dir_is_empty() {
        assert!(list("/nope/missing.jsonl").is_empty());
    }
}
