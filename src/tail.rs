//! Yields complete lines appended to a file, each line once.

use std::fs::{File, Metadata};
use std::io::{self, Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::time::SystemTime;

/// Tracks a byte offset into a file. A trailing partial line is held back until
/// its newline arrives. If the file shrinks or is replaced by another file at
/// the same path, reading restarts at 0. Replacement is detected by device and
/// inode, so a replacement of any size is caught. Known limit: if the
/// filesystem reuses the old inode for the new file, the replacement is missed.
#[derive(Debug)]
pub struct Tailer {
    path: PathBuf,
    off: u64,
    /// File read last; None before the first read.
    id: Option<Metadata>,
    restarted: bool,
}

impl Tailer {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Tailer {
            path: path.into(),
            off: 0,
            id: None,
            restarted: false,
        }
    }

    /// Whether the last `next` started over at offset 0 because the file was
    /// truncated or replaced after earlier reads.
    pub fn restarted(&self) -> bool {
        self.restarted
    }

    /// Modification time of the file read last; None before the first read.
    pub fn mod_time(&self) -> Option<SystemTime> {
        self.id.as_ref().and_then(|m| m.modified().ok())
    }

    /// Complete lines appended since the previous call. A missing file yields
    /// no lines and no error.
    pub fn read_new(&mut self) -> io::Result<Vec<Vec<u8>>> {
        self.restarted = false;
        let mut f = match File::open(&self.path) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let st = f.metadata()?;
        if self.off > 0 && (st.len() < self.off || !same_file(self.id.as_ref(), &st)) {
            self.off = 0;
            self.restarted = true;
        }
        self.id = Some(st);
        f.seek(SeekFrom::Start(self.off))?;
        let mut buf = Vec::new();
        f.read_to_end(&mut buf)?;
        let Some(end) = buf.iter().rposition(|&b| b == b'\n') else {
            return Ok(Vec::new());
        };
        self.off += end as u64 + 1;
        Ok(buf[..end]
            .split(|&b| b == b'\n')
            .map(<[u8]>::to_vec)
            .collect())
    }
}

fn same_file(prev: Option<&Metadata>, now: &Metadata) -> bool {
    prev.is_some_and(|p| p.dev() == now.dev() && p.ino() == now.ino())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write as _;

    fn append(path: &std::path::Path, s: &str) {
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .unwrap();
        f.write_all(s.as_bytes()).unwrap();
    }

    fn lines(t: &mut Tailer) -> Vec<String> {
        t.read_new()
            .unwrap()
            .into_iter()
            .map(|l| String::from_utf8(l).unwrap())
            .collect()
    }

    #[test]
    fn partial_line_is_held_until_newline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log.jsonl");
        append(&path, "a\nb");
        let mut t = Tailer::new(&path);
        assert_eq!(lines(&mut t), ["a"]);
        assert!(lines(&mut t).is_empty());
        append(&path, "c\nd\n");
        assert_eq!(lines(&mut t), ["bc", "d"]);
    }

    #[test]
    fn truncation_restarts_at_zero() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log.jsonl");
        append(&path, "one\ntwo\n");
        let mut t = Tailer::new(&path);
        assert_eq!(lines(&mut t).len(), 2);
        fs::write(&path, "x\n").unwrap();
        assert_eq!(lines(&mut t), ["x"]);
        assert!(t.restarted());
    }

    #[test]
    fn replacement_of_any_size_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log.jsonl");
        append(&path, "old line that is long\n");
        let mut t = Tailer::new(&path);
        assert_eq!(lines(&mut t).len(), 1);
        fs::remove_file(&path).unwrap();
        append(&path, "a much longer replacement line here\n");
        assert_eq!(lines(&mut t), ["a much longer replacement line here"]);
        assert!(t.restarted());
    }
}
