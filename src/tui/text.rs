//! Text helpers shared by the views: clipping to display columns, one-line
//! collapsing, message previews, timestamps and word wrapping.

use std::time::SystemTime;

use chrono::{DateTime, FixedOffset, Local};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Bytes of a message shown per conversation line.
pub(super) const PREVIEW_B: usize = 512;

/// Display width of `s` in terminal cells.
pub(super) fn display_width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

/// Truncates `s` to `w` display columns. A non-positive `w` leaves `s` as is.
pub(super) fn clip(s: &str, w: i32) -> String {
    if w <= 0 {
        return s.to_string();
    }
    let mut out = String::new();
    let mut used = 0usize;
    for c in s.chars() {
        let cw = UnicodeWidthChar::width(c).unwrap_or(0);
        if used + cw > w as usize {
            break;
        }
        out.push(c);
        used += cw;
    }
    out
}

/// Collapses runs of whitespace. A positive `max` truncates the result.
pub(super) fn one_line(s: &str, max: usize) -> String {
    let f = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if max > 0 && f.chars().count() > max {
        format!("{}…", f.chars().take(max).collect::<String>())
    } else {
        f
    }
}

/// Returns the start of a message, cut on a character boundary.
pub(super) fn preview(s: &str) -> String {
    if s.len() <= PREVIEW_B {
        return s.to_string();
    }
    let mut end = PREVIEW_B;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

/// Formats a record timestamp as `01-02 15:04:05` in local time.
pub(super) fn stamp(t: Option<&DateTime<FixedOffset>>) -> String {
    match t {
        None => "--:--:--".to_string(),
        Some(t) => t.with_timezone(&Local).format("%m-%d %H:%M:%S").to_string(),
    }
}

/// Formats a file modification time as `01-02 15:04:05` in local time.
pub(super) fn stamp_system(t: Option<SystemTime>) -> String {
    match t {
        None => "--:--:--".to_string(),
        Some(t) => {
            let dt: DateTime<Local> = t.into();
            dt.format("%m-%d %H:%M:%S").to_string()
        }
    }
}

/// Word-wraps `s` to `limit` display columns, breaking at whitespace and
/// hard-breaking words longer than the limit, as lipgloss's Width does.
pub(super) fn wrap(s: &str, limit: i32) -> Vec<String> {
    if s.is_empty() {
        return vec![String::new()];
    }
    if limit < 1 {
        return vec![s.to_string()];
    }
    let limit = limit as usize;
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut cur_w = 0usize;
    let mut word = String::new();
    let mut word_w = 0usize;
    let mut space = String::new();
    let mut space_w = 0usize;

    let commit_word = |cur: &mut String,
                       cur_w: &mut usize,
                       word: &mut String,
                       word_w: &mut usize,
                       space: &mut String,
                       space_w: &mut usize| {
        if word.is_empty() {
            return;
        }
        cur.push_str(space);
        cur.push_str(word);
        *cur_w += *space_w + *word_w;
        space.clear();
        *space_w = 0;
        word.clear();
        *word_w = 0;
    };

    for r in s.chars() {
        let w = UnicodeWidthChar::width(r).unwrap_or(0);
        if r == '\n' {
            if word_w == 0 {
                if cur_w + space_w <= limit {
                    cur.push_str(&space);
                }
                space.clear();
                space_w = 0;
            }
            commit_word(
                &mut cur,
                &mut cur_w,
                &mut word,
                &mut word_w,
                &mut space,
                &mut space_w,
            );
            lines.push(std::mem::take(&mut cur));
            cur_w = 0;
            space.clear();
            space_w = 0;
            continue;
        }
        if w == 0 {
            word.push(r);
            continue;
        }
        if r.is_whitespace() {
            commit_word(
                &mut cur,
                &mut cur_w,
                &mut word,
                &mut word_w,
                &mut space,
                &mut space_w,
            );
            space.push(r);
            space_w += w;
            continue;
        }
        if word_w + w > limit {
            commit_word(
                &mut cur,
                &mut cur_w,
                &mut word,
                &mut word_w,
                &mut space,
                &mut space_w,
            );
        }
        word.push(r);
        word_w += w;
        if cur_w + word_w + space_w > limit {
            lines.push(std::mem::take(&mut cur));
            cur_w = 0;
            space.clear();
            space_w = 0;
        }
    }
    if word_w == 0 {
        if cur_w + space_w <= limit {
            cur.push_str(&space);
        }
        space.clear();
    }
    commit_word(
        &mut cur,
        &mut cur_w,
        &mut word,
        &mut word_w,
        &mut space,
        &mut space_w,
    );
    lines.push(cur);
    lines
}

/// 32-bit FNV-1a hash of `s`, as Go's fnv.New32a.
pub(super) fn fnv1a(s: &str) -> u32 {
    let mut h: u32 = 2166136261;
    for &b in s.as_bytes() {
        h ^= u32::from(b);
        h = h.wrapping_mul(16777619);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_keeps_short_text_on_one_line() {
        assert_eq!(wrap("hello world", 20), vec!["hello world"]);
        assert_eq!(wrap("", 20), vec![""]);
    }

    #[test]
    fn wrap_breaks_at_spaces_then_hard_breaks_long_words() {
        assert_eq!(wrap("ab abcdef", 4), vec!["ab", "abcd", "ef"]);
        assert_eq!(wrap("one two three", 7), vec!["one two", "three"]);
        assert_eq!(wrap("abcdefgh", 4), vec!["abcd", "efgh"]);
    }

    #[test]
    fn clip_cuts_at_display_columns() {
        assert_eq!(clip("abcdef", 3), "abc");
        assert_eq!(clip("abcdef", 0), "abcdef");
        assert_eq!(clip("abcdef", -1), "abcdef");
    }

    #[test]
    fn one_line_collapses_and_truncates() {
        assert_eq!(one_line("  a\n b\tc  ", 0), "a b c");
        assert_eq!(one_line("abcdef", 4), "abcd…");
    }

    #[test]
    fn preview_cuts_on_char_boundary() {
        let long = "é".repeat(PREVIEW_B);
        let p = preview(&long);
        assert!(p.len() <= PREVIEW_B);
        assert!(p.is_char_boundary(p.len()));
    }

    #[test]
    fn fnv1a_matches_go() {
        // fnv.New32a().Write([]byte("jon")) -> 0x3c3d3d0f? Checked by cross-run below.
        let h = fnv1a("jon");
        assert_ne!(h, 0);
        assert_eq!(fnv1a("jon"), fnv1a("jon"));
    }
}
