//! Kitty graphics protocol output: detects support, uploads each avatar once
//! and places it at the cells the view reserved.

use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

use base64::Engine;

use super::avatar::{Avatar, Placement};

/// Max base64 characters per escape sequence, per the Kitty graphics protocol.
/// Every chunk but the last is a multiple of 4 characters (3072 bytes).
pub const CHUNK: usize = 4096;

/// The image ID the Kitty graphics query uses. The reply carries it, so it
/// tells our reply apart from others.
pub const QUERY_ID: u32 = 7577;

/// The Kitty graphics query: a no-op 1x1 RGB transmission with QUERY_ID.
const QUERY: &str = "\x1b_Gf=24,i=7577,s=1,v=1,a=q;AAAA\x1b\\";

/// How long to wait for the terminal's answers before falling back.
pub const QUERY_TIMEOUT: Duration = Duration::from_millis(500);

/// Reports whether the environment names the Kitty graphics protocol.
/// GO_TEAMS_IMAGES=kitty forces it; use it only as a last resort. Otherwise
/// Kitty is used when the host is kitty or Ghostty, told by TERM, TERM_PROGRAM,
/// LC_TERMINAL, or the window variables kitty and Ghostty set in every shell
/// (KITTY_WINDOW_ID, GHOSTTY_RESOURCES_DIR). The window variables survive a
/// TERM override, as in ssh sessions. Inside tmux or GNU screen the outer
/// terminal isn't the one we talk to, so environment detection stays automatic.
pub fn use_kitty() -> bool {
    kitty_enabled(|k| std::env::var(k).ok())
}

/// Reports whether the terminal draws Kitty graphics. Environment variables
/// decide when they name kitty or Ghostty; otherwise the terminal is asked
/// with a Kitty graphics query, wrapped for tmux passthrough inside tmux.
/// Requires raw mode on stdin, so call it after the terminal is initialized.
pub fn detect() -> bool {
    if use_kitty() {
        return true;
    }
    // GNU screen is not queried, as in Bubble Tea: the outer terminal is not the
    // one we talk to.
    if std::env::var("STY").is_ok_and(|v| !v.is_empty()) {
        return false;
    }
    let tmux = std::env::var("TMUX").is_ok_and(|v| !v.is_empty());
    query(tmux, QUERY_TIMEOUT)
}

/// Sends the Kitty graphics query and waits for the terminal's reply, up to
/// `timeout`. Returns whether the terminal answered OK. Terminals without
/// Kitty graphics never reply, so they wait the whole timeout.
pub fn query(tmux: bool, timeout: Duration) -> bool {
    let seq = if tmux {
        tmux_passthrough(QUERY)
    } else {
        QUERY.to_string()
    };
    let mut out = io::stdout().lock();
    if out.write_all(seq.as_bytes()).is_err() || out.flush().is_err() {
        return false;
    }

    let deadline = Instant::now() + timeout;
    let mut buf: Vec<u8> = Vec::new();
    let mut stdin = io::stdin();
    while Instant::now() < deadline {
        let ms = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(i32::MAX as u128) as i32;
        if !stdin_readable(ms.max(1)) {
            break;
        }
        let mut chunk = [0u8; 256];
        match stdin.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if let Some(ok) = kitty_answer(&buf) {
                    return ok;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    kitty_answer(&buf) == Some(true)
}

/// Parses the terminal's Kitty graphics query reply from `buf`: `Some(true)`
/// for an OK reply carrying QUERY_ID, `Some(false)` for an error reply
/// carrying it, and `None` when no reply has arrived yet.
pub fn kitty_answer(buf: &[u8]) -> Option<bool> {
    let mut i = 0;
    while i + 3 < buf.len() {
        if buf[i] == 0x1b && buf[i + 1] == b'_' && buf[i + 2] == b'G' {
            let rest = &buf[i + 3..];
            if let Some(end) = rest.windows(2).position(|w| w == b"\x1b\\") {
                let seq = &rest[..end];
                if let Some(semi) = seq.iter().position(|&b| b == b';') {
                    let (keys, payload) = (&seq[..semi], &seq[semi + 1..]);
                    let ours = keys.split(|&b| b == b',').any(|kv| {
                        kv.strip_prefix(b"i=")
                            .and_then(|v| std::str::from_utf8(v).ok())
                            .is_some_and(|v| v == QUERY_ID.to_string())
                    });
                    if ours {
                        return Some(payload == b"OK");
                    }
                }
                i += 3 + end + 2;
                continue;
            }
        }
        i += 1;
    }
    None
}

/// Wraps a sequence for tmux passthrough: ESC P tmux; with every ESC doubled,
/// then ST.
pub fn tmux_passthrough(seq: &str) -> String {
    let mut out = String::from("\x1bPtmux;");
    for c in seq.chars() {
        if c == '\x1b' {
            out.push('\x1b');
        }
        out.push(c);
    }
    out.push_str("\x1b\\");
    out
}

/// Waits up to `timeout_ms` for stdin to become readable.
fn stdin_readable(timeout_ms: i32) -> bool {
    let mut fd = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: poll reads and writes only the single pollfd passed here.
    let n = unsafe { libc::poll(&mut fd, 1, timeout_ms) };
    n > 0 && (fd.revents & libc::POLLIN) != 0
}

/// Pure form of [`use_kitty`], reading environment variables through `get`.
pub fn kitty_enabled(get: impl Fn(&str) -> Option<String>) -> bool {
    let val = |k: &str| get(k).unwrap_or_default();
    if val("GO_TEAMS_IMAGES") == "kitty" {
        return true;
    }
    if !val("TMUX").is_empty() || !val("STY").is_empty() {
        return false;
    }
    if !val("KITTY_WINDOW_ID").is_empty() || !val("GHOSTTY_RESOURCES_DIR").is_empty() {
        return true;
    }
    let name = format!(
        "{} {} {}",
        val("TERM"),
        val("TERM_PROGRAM"),
        val("LC_TERMINAL")
    )
    .to_lowercase();
    name.contains("kitty") || name.contains("ghostty")
}

/// The Kitty escape sequence that uploads one picture directly (no placement),
/// split into protocol chunks.
pub fn upload_escape(pic: &Avatar) -> String {
    let data = base64::engine::general_purpose::STANDARD.encode(&pic.rgba);
    let mut out = String::new();
    let mut first = true;
    let mut rest = data.as_str();
    while !rest.is_empty() {
        let n = rest.len().min(CHUNK);
        // CHUNK is a multiple of 4, so the split never lands inside a base64 quantum.
        let (chunk, tail) = rest.split_at(n);
        let more = if tail.is_empty() { 0 } else { 1 };
        if first {
            out.push_str(&format!(
                "\x1b_Ga=t,f=32,s={},v={},i={},q=2,m={};{}\x1b\\",
                pic.width, pic.height, pic.id, more, chunk
            ));
            first = false;
        } else {
            out.push_str(&format!("\x1b_Gm={};{}\x1b\\", more, chunk));
        }
        rest = tail;
    }
    out
}

/// The escape sequence that places an uploaded picture at a cell, `cols` x
/// `rows` cells in size.
pub fn place_escape(id: u32, col: u16, row: u16, cols: u16, rows: u16) -> String {
    format!(
        "\x1b[{};{}H\x1b_Ga=p,i={},c={},r={},q=2\x1b\\",
        row + 1,
        col + 1,
        id,
        cols,
        rows
    )
}

/// Deletes all placements of one uploaded picture, keeping its data.
pub fn clear_placements_escape(id: u32) -> String {
    format!("\x1b_Ga=d,d=a,i={id},q=2\x1b\\")
}

/// Deletes one uploaded picture, its placements and its data.
pub fn delete_escape(id: u32) -> String {
    format!("\x1b_Ga=d,d=I,i={id},q=2\x1b\\")
}

/// Writes Kitty graphics sequences to stdout.
pub struct Writer {
    enabled: bool,
    /// The placements written last; unchanged placements are not rewritten.
    last: Vec<Placement>,
    /// Image IDs uploaded so far.
    ids: Vec<u32>,
}

impl Writer {
    pub fn new(enabled: bool) -> Self {
        Writer {
            enabled,
            last: Vec::new(),
            ids: Vec::new(),
        }
    }

    /// Uploads every picture not uploaded yet. New agents appear between
    /// polls, so this runs each frame and sends only the new pictures.
    pub fn upload(&mut self, pics: &[Avatar]) -> io::Result<()> {
        if !self.enabled {
            return Ok(());
        }
        let mut out = io::stdout().lock();
        for p in pics {
            if self.ids.contains(&p.id) {
                continue;
            }
            out.write_all(upload_escape(p).as_bytes())?;
            self.ids.push(p.id);
        }
        out.flush()
    }

    /// Places the frame's pictures. Unchanged placements are skipped; when
    /// they change, the previous placements are cleared first.
    pub fn place(&mut self, placements: &[Placement], pics: &[Avatar]) -> io::Result<()> {
        if !self.enabled || self.last.as_slice() == placements {
            return Ok(());
        }
        let mut seq = String::new();
        for id in &self.ids {
            seq.push_str(&clear_placements_escape(*id));
        }
        for p in placements {
            if let Some(pic) = pics.iter().find(|a| a.name == p.name) {
                seq.push_str(&place_escape(pic.id, p.col, p.row, p.cols, p.rows));
            }
        }
        let mut out = io::stdout().lock();
        out.write_all(seq.as_bytes())?;
        out.flush()?;
        self.last = placements.to_vec();
        Ok(())
    }

    /// Forgets placements and uploads; call it on a terminal resize. Hosts
    /// drop both on resize, so the next frame must re-upload the picture
    /// data (`a=t`) as well as re-place it (`a=p`): placing an image ID the
    /// host no longer has draws nothing, which read as vanishing avatars.
    pub fn forget(&mut self) {
        self.last.clear();
        self.ids.clear();
    }

    /// Deletes every picture uploaded by this process from the terminal.
    pub fn clear(&mut self) {
        if !self.enabled {
            return;
        }
        let mut seq = String::new();
        for id in &self.ids {
            seq.push_str(&delete_escape(*id));
        }
        let mut out = io::stdout().lock();
        let _ = out.write_all(seq.as_bytes());
        let _ = out.flush();
        self.ids.clear();
        self.last.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| {
            pairs
                .iter()
                .find(|(name, _)| *name == k)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn window_variables_survive_a_term_override() {
        assert!(kitty_enabled(env(&[
            ("TERM", "xterm-256color"),
            ("KITTY_WINDOW_ID", "1")
        ])));
        assert!(kitty_enabled(env(&[
            ("TERM", "xterm-256color"),
            ("GHOSTTY_RESOURCES_DIR", "/x")
        ])));
        assert!(kitty_enabled(env(&[("TERM", "xterm-kitty")])));
        assert!(kitty_enabled(env(&[("TERM_PROGRAM", "ghostty")])));
    }

    #[test]
    fn tmux_and_screen_disable_detection_unless_forced() {
        assert!(!kitty_enabled(env(&[
            ("TERM", "xterm-kitty"),
            ("TMUX", "1")
        ])));
        assert!(!kitty_enabled(env(&[
            ("TERM", "xterm-kitty"),
            ("STY", "1")
        ])));
        assert!(kitty_enabled(env(&[
            ("GO_TEAMS_IMAGES", "kitty"),
            ("TMUX", "1")
        ])));
        assert!(!kitty_enabled(env(&[("TERM", "xterm-256color")])));
    }

    #[test]
    fn upload_chunks_follow_the_protocol() {
        let pic = Avatar {
            name: "jon".into(),
            id: 7,
            width: 2,
            height: 1,
            rgba: vec![0u8; 4 * 4096],
        };
        let seq = upload_escape(&pic);
        // 16384 bytes -> 21848 base64 chars -> 6 chunks of at most CHUNK.
        assert!(seq.starts_with("\x1b_Ga=t,f=32,s=2,v=1,i=7,q=2,m=1;"));
        assert!(seq.ends_with("\x1b\\"));
        assert!(seq.contains("\x1b_Gm=0;"));
        for part in seq.split("\x1b\\").filter(|s| !s.is_empty()) {
            assert!(part.len() <= "\x1b_G".len() + 128 + CHUNK);
        }
    }

    #[test]
    fn kitty_answer_is_matched_by_id_and_status() {
        assert_eq!(kitty_answer(b"\x1b_Gi=7577;OK\x1b\\"), Some(true));
        assert_eq!(kitty_answer(b"noise\x1b_Gi=7577;OK\x1b\\more"), Some(true));
        assert_eq!(kitty_answer(b"\x1b_Ga=q,i=7577;OK\x1b\\"), Some(true));
        assert_eq!(
            kitty_answer(b"\x1b_Gi=7577;ENOTSUPPORTED\x1b\\"),
            Some(false)
        );
        assert_eq!(kitty_answer(b"\x1b_Gi=7578;OK\x1b\\"), None);
        assert_eq!(kitty_answer(b"\x1b_Gi=7577;OK"), None);
        assert_eq!(kitty_answer(b""), None);
    }

    #[test]
    fn tmux_passthrough_doubles_escapes() {
        let wrapped = tmux_passthrough("\x1b[c");
        assert!(wrapped.starts_with("\x1bPtmux;"));
        assert!(wrapped.ends_with("\x1b\\"));
        assert!(wrapped.contains("\x1b\x1b[c"));
    }

    #[test]
    fn place_escape_is_one_based() {
        assert_eq!(
            place_escape(7, 1, 10, 4, 2),
            "\x1b[11;2H\x1b_Ga=p,i=7,c=4,r=2,q=2\x1b\\"
        );
        assert_eq!(clear_placements_escape(7), "\x1b_Ga=d,d=a,i=7,q=2\x1b\\");
        assert_eq!(delete_escape(7), "\x1b_Ga=d,d=I,i=7,q=2\x1b\\");
    }
}
