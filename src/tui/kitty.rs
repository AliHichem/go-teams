//! Kitty graphics protocol output: uploads each avatar once and places it at
//! the cells the view reserved. Used when the host is kitty or Ghostty.

use std::io::{self, Write};

use base64::Engine;

use super::avatar::{Avatar, Placement};

/// Max base64 characters per escape sequence, per the Kitty graphics protocol.
/// Every chunk but the last is a multiple of 4 characters (3072 bytes).
pub const CHUNK: usize = 4096;

/// Reports whether the Kitty graphics protocol is used. GO_TEAMS_IMAGES=kitty
/// forces it; use it only as a last resort. Otherwise Kitty is used when the
/// host is kitty or Ghostty, told by TERM, TERM_PROGRAM, LC_TERMINAL, or the
/// window variables kitty and Ghostty set in every shell (KITTY_WINDOW_ID,
/// GHOSTTY_RESOURCES_DIR). The window variables survive a TERM override, as in
/// ssh sessions. Inside tmux or GNU screen the outer terminal isn't the one we
/// talk to, so detection stays automatic.
pub fn use_kitty() -> bool {
    kitty_enabled(|k| std::env::var(k).ok())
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

    /// Uploads every picture once, before the first placement.
    pub fn upload(&mut self, pics: &[Avatar]) -> io::Result<()> {
        if !self.enabled {
            return Ok(());
        }
        self.ids = pics.iter().map(|p| p.id).collect();
        let mut out = io::stdout().lock();
        for p in pics {
            out.write_all(upload_escape(p).as_bytes())?;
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

    /// Whether the last placement set is still valid; call it on a terminal
    /// resize so the pictures are written again.
    pub fn forget(&mut self) {
        self.last.clear();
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
        assert!(kitty_enabled(env(&[("TERM", "xterm-256color"), ("KITTY_WINDOW_ID", "1")])));
        assert!(kitty_enabled(env(&[("TERM", "xterm-256color"), ("GHOSTTY_RESOURCES_DIR", "/x")])));
        assert!(kitty_enabled(env(&[("TERM", "xterm-kitty")])));
        assert!(kitty_enabled(env(&[("TERM_PROGRAM", "ghostty")])));
    }

    #[test]
    fn tmux_and_screen_disable_detection_unless_forced() {
        assert!(!kitty_enabled(env(&[("TERM", "xterm-kitty"), ("TMUX", "1")])));
        assert!(!kitty_enabled(env(&[("TERM", "xterm-kitty"), ("STY", "1")])));
        assert!(kitty_enabled(env(&[("GO_TEAMS_IMAGES", "kitty"), ("TMUX", "1")])));
        assert!(!kitty_enabled(env(&[("TERM", "xterm-256color")])));
    }

    #[test]
    fn upload_chunks_follow_the_protocol() {
        let pic = Avatar {
            name: "jon",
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
    fn place_escape_is_one_based() {
        assert_eq!(
            place_escape(7, 1, 10, 4, 2),
            "\x1b[11;2H\x1b_Ga=p,i=7,c=4,r=2,q=2\x1b\\"
        );
        assert_eq!(clear_placements_escape(7), "\x1b_Ga=d,d=a,i=7,q=2\x1b\\");
        assert_eq!(delete_escape(7), "\x1b_Ga=d,d=I,i=7,q=2\x1b\\");
    }
}
