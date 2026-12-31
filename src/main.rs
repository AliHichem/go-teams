//! Command go-teams shows the running agent sessions and their conversations.
//! Read-only: it reads the process table and the transcripts the sessions
//! name; it never writes to either.

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::SystemTime;

use chrono::{DateTime, FixedOffset};
use go_teams::feed::Feed;
use go_teams::model::{self, Agent};
use go_teams::sources::{Claude, Codex, Cursor, Gemini, Omp, OpenCode};

const USAGE: &str = "usage: go-teams [-print] [-tail N] [-notify] [--version]";

struct Opts {
    print: bool,
    tail: usize,
    version: bool,
    notify: bool,
}

fn parse_args() -> Result<Opts, String> {
    parse(std::env::args().skip(1))
}

fn parse(args: impl Iterator<Item = String>) -> Result<Opts, String> {
    let mut o = Opts {
        print: false,
        tail: 5,
        version: false,
        notify: false,
    };
    let mut args = args;
    while let Some(a) = args.next() {
        match a.as_str() {
            "-print" | "--print" => o.print = true,
            "-notify" | "--notify" => o.notify = true,
            "-version" | "--version" => o.version = true,
            "-tail" | "--tail" => {
                let v = args.next().ok_or("flag needs an argument: -tail")?;
                o.tail = v
                    .parse()
                    .map_err(|_| format!("invalid -tail value {v:?}"))?;
            }
            s if s.starts_with("-tail=") || s.starts_with("--tail=") => {
                let v = s.split_once('=').map_or("", |(_, v)| v);
                o.tail = v
                    .parse()
                    .map_err(|_| format!("invalid -tail value {v:?}"))?;
            }
            other => return Err(format!("unknown flag {other}")),
        }
    }
    Ok(o)
}

fn main() -> ExitCode {
    let opts = match parse_args() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if opts.version {
        println!("go-teams {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if !opts.print {
        return match go_teams::tui::run(new_feed(), opts.notify) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("go-teams: {e}");
                ExitCode::FAILURE
            }
        };
    }
    match run(&mut io::stdout().lock(), opts.tail) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("go-teams: {e}");
            ExitCode::FAILURE
        }
    }
}

/// omp's state directory, ~/.omp/agent.
fn omp_agent_dir() -> PathBuf {
    let home = std::env::var_os("HOME").unwrap_or_default();
    PathBuf::from(home).join(".omp/agent")
}

/// Claude's config directory: $CLAUDE_CONFIG_DIR or ~/.claude.
fn claude_config_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("CLAUDE_CONFIG_DIR") {
        if !d.is_empty() {
            return PathBuf::from(d);
        }
    }
    let home = std::env::var_os("HOME").unwrap_or_default();
    PathBuf::from(home).join(".claude")
}

/// Gemini's home: $GEMINI_CLI_HOME or ~/.gemini.
fn gemini_home_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("GEMINI_CLI_HOME") {
        if !d.is_empty() {
            return PathBuf::from(d);
        }
    }
    let home = std::env::var_os("HOME").unwrap_or_default();
    PathBuf::from(home).join(".gemini")
}

/// Cursor's config directory: $CURSOR_CONFIG_DIR or ~/.cursor.
fn cursor_config_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("CURSOR_CONFIG_DIR") {
        if !d.is_empty() {
            return PathBuf::from(d);
        }
    }
    let home = std::env::var_os("HOME").unwrap_or_default();
    PathBuf::from(home).join(".cursor")
}

/// Cursor's projects directory: $CURSOR_DATA_DIR/projects when
/// $CURSOR_DATA_DIR is set, else under the config directory.
fn cursor_projects_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("CURSOR_DATA_DIR") {
        if !d.is_empty() {
            return PathBuf::from(d).join("projects");
        }
    }
    cursor_config_dir().join("projects")
}

/// Codex's home directory: $CODEX_HOME or ~/.codex.
fn codex_home() -> PathBuf {
    if let Some(d) = std::env::var_os("CODEX_HOME") {
        if !d.is_empty() {
            return PathBuf::from(d);
        }
    }
    let home = std::env::var_os("HOME").unwrap_or_default();
    PathBuf::from(home).join(".codex")
}

/// The feed over every supported source. omp: processes under /proc,
/// transcripts resolved through ~/.omp/agent/terminal-sessions, kept
/// under ~/.omp/agent/sessions. Claude: `claude` processes under /proc,
/// transcripts under ~/.claude/projects (see sources::claude). Gemini:
/// `gemini` processes under /proc, chats under ~/.gemini/tmp (see
/// sources::gemini). Codex: `codex` processes under /proc, rollout
/// transcripts under $CODEX_HOME/sessions (see sources::codex). Cursor:
/// `agent`/`cursor-agent` processes under /proc, transcript mirrors under
/// ~/.muse/projects (see sources::cursor). OpenCode: `opencode`
/// processes under /proc, sessions from the SQLite database at
/// $XDG_DATA_HOME/opencode/opencode.db (see sources::opencode).
fn new_feed() -> Feed {
    Feed::new(vec![
        Box::new(Omp::new(
            "/proc",
            omp_agent_dir().join("terminal-sessions"),
            omp_agent_dir().join("sessions"),
        )),
        Box::new(Claude::new("/proc", claude_config_dir().join("projects"))),
        Box::new(Gemini::new("/proc", gemini_home_dir())),
        Box::new(Codex::new("/proc", codex_home())),
        Box::new(Cursor::new(
            "/proc",
            cursor_projects_dir(),
            cursor_config_dir().join("chats"),
        )),
        Box::new(OpenCode::new(opencode_db(), "/proc")),
    ])
}

/// OpenCode's database: $XDG_DATA_HOME/opencode/opencode.db, else
/// ~/.local/share/opencode/opencode.db.
fn opencode_db() -> PathBuf {
    if let Some(d) = std::env::var_os("XDG_DATA_HOME") {
        if !d.is_empty() {
            return PathBuf::from(d).join("opencode").join("opencode.db");
        }
    }
    let home = std::env::var_os("HOME").unwrap_or_default();
    PathBuf::from(home)
        .join(".local")
        .join("share")
        .join("opencode")
        .join("opencode.db")
}

fn run(w: &mut impl Write, tail: usize) -> io::Result<()> {
    let mut f = new_feed();
    f.poll()?;
    render(
        w,
        &model::fold_with(f.live(), f.subs(), SystemTime::now()),
        tail,
    )
}

fn print_subs(w: &mut impl Write, subs: &[model::Sub], depth: usize) -> io::Result<()> {
    for s in subs {
        writeln!(
            w,
            "{}- {} {} {}",
            "  ".repeat(depth + 1),
            s.state.as_str(),
            s.name,
            s.model
        )?;
        print_subs(w, &s.subs, depth + 1)?;
    }
    Ok(())
}

fn render(w: &mut impl Write, agents: &[Agent], tail: usize) -> io::Result<()> {
    writeln!(w, "{} running sessions", agents.len())?;
    for ag in agents {
        writeln!(
            w,
            "\n{:<8} {}  pid {}  {}",
            ag.state.as_str(),
            ag.name,
            ag.pid,
            ag.cwd
        )?;
        writeln!(w, "  key {}", ag.key)?;
        if !ag.session.path.is_empty() {
            writeln!(w, "  transcript {}", ag.session.path)?;
        }
        print_subs(w, &ag.subs, 0)?;
        let recs = &ag.session.records;
        for r in &recs[recs.len().saturating_sub(tail)..] {
            writeln!(
                w,
                "  {} {:<14} {}",
                rfc3339(r.time),
                r.role,
                one_line(&r.text, 120)
            )?;
        }
    }
    Ok(())
}

/// Time in Go's time.RFC3339 form. A missing timestamp prints as Go's zero time.
fn rfc3339(t: Option<DateTime<FixedOffset>>) -> String {
    match t {
        None => "0001-01-01T00:00:00Z".to_string(),
        Some(t) if t.offset().local_minus_utc() == 0 => t.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        Some(t) => t.format("%Y-%m-%dT%H:%M:%S%:z").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_strs(args: &[&str]) -> Result<Opts, String> {
        parse(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn version_flag_parses_both_spellings() {
        for flag in ["-version", "--version"] {
            let o = parse_strs(&[flag]).unwrap();
            assert!(o.version && !o.print);
        }
        let o = parse_strs(&["-print", "-tail=2"]).unwrap();
        assert!(o.print && !o.version && o.tail == 2 && !o.notify);
        for flag in ["-notify", "--notify"] {
            assert!(parse_strs(&[flag]).unwrap().notify);
        }
    }

    #[test]
    fn unknown_flag_still_errors() {
        assert!(parse_strs(&["-bogus"]).is_err());
    }
}

/// Collapses whitespace and truncates to n characters.
fn one_line(s: &str, n: usize) -> String {
    let f = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if f.chars().count() > n {
        format!("{}...", f.chars().take(n).collect::<String>())
    } else {
        f
    }
}
