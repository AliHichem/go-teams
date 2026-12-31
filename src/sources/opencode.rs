//! The OpenCode source: sessions from OpenCode's SQLite database
//! (`~/.local/share/opencode/opencode.db`, v2 tables `session_v2`/
//! `session_message`/`session_part`), verified against OpenCode v2.6.6.
//! The pre-v2 `session`/`message`/`part` tables are stale leftovers and
//! are ignored.
//!
//! Unlike omp/Claude there is no pid→transcript binding: a server holds
//! every session and TUIs merely attach. Discovery is therefore
//! claim-plus-recency (see [`Source::scan`]): each `opencode` process
//! claims the newest unclaimed top-level session in its working
//! directory, and any other session updated within [`LIVE_WINDOW`] also
//! shows. Sessions are current while their own TUI is open no matter how
//! idle; a session whose TUI closed disappears once it goes stale.
//!
//! A session's transcript "path" throughout the feed/model is its session
//! ID; `parent_session` is `parent_id`, so the subagent tree links exactly
//! as for file sources. The reader is database-backed (the trait's
//! `load`/`label` defaults work unchanged). Read-only: the connection is
//! opened read-only.

use std::collections::{HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, FixedOffset};
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;

use crate::source::{base, procs, Discovered, Kind, Source};
use crate::transcript::{Earlier, Record, State, TranscriptReader, Turn};

/// How recently a session must have been updated to count as live without
/// an `opencode` process claiming it.
const LIVE_WINDOW_MS: i64 = 15 * 60 * 1000;

/// The OpenCode source, configured with the database and process root.
pub struct OpenCode {
    /// OpenCode's database (normally `~/.local/share/opencode/opencode.db`).
    db: PathBuf,
    /// Process table root (normally `/proc`).
    proc_root: PathBuf,
}

impl OpenCode {
    pub fn new(db: impl Into<PathBuf>, proc_root: impl Into<PathBuf>) -> Self {
        OpenCode {
            db: db.into(),
            proc_root: proc_root.into(),
        }
    }

    fn open(&self) -> io::Result<Option<Connection>> {
        open_readonly(&self.db)
    }

    /// Top-level sessions for `directory`, newest update first.
    fn sessions_in(&self, conn: &Connection, directory: &str) -> io::Result<Vec<SessionRow>> {
        let mut stmt = conn
            .prepare(
                "SELECT id, directory, time_created, time_updated FROM session_v2 \
                 WHERE parent_id IS NULL AND time_archived IS NULL AND directory = ?1 \
                 ORDER BY time_updated DESC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([directory], |r| {
                Ok(SessionRow {
                    id: r.get(0)?,
                    directory: r.get(1)?,
                    created: r.get(2)?,
                    updated: r.get(3)?,
                })
            })
            .map_err(db_err)?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(db_err)?);
        }
        Ok(out)
    }
}

struct SessionRow {
    id: String,
    directory: String,
    created: i64,
    updated: i64,
}

fn db_err(e: rusqlite::Error) -> io::Error {
    io::Error::new(io::ErrorKind::Other, e.to_string())
}

/// Read-only connection, or None when the database does not exist yet
/// (OpenCode never ran here).
fn open_readonly(db: &Path) -> io::Result<Option<Connection>> {
    if !db.exists() {
        return Ok(None);
    }
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(db_err)?;
    conn.busy_timeout(Duration::from_secs(2)).map_err(db_err)?;
    Ok(Some(conn))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn dt(ms: i64) -> Option<DateTime<FixedOffset>> {
    DateTime::from_timestamp_millis(ms).map(|t| t.fixed_offset())
}

fn systime(ms: i64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_millis(ms.max(0) as u64)
}

impl Source for OpenCode {
    fn kind(&self) -> Kind {
        Kind::OpenCode
    }

    /// Live sessions, newest update first: each `opencode` process (pid
    /// order) claims the newest unclaimed top-level session in its cwd,
    /// then every remaining session updated within [`LIVE_WINDOW_MS`]
    /// shows under the first opencode pid (0 when none runs).
    fn scan(&self) -> io::Result<Vec<Discovered>> {
        let Some(conn) = self.open()? else {
            return Ok(Vec::new());
        };
        let mut stmt = conn
            .prepare(
                "SELECT id, directory, time_created, time_updated FROM session_v2 \
                 WHERE parent_id IS NULL AND time_archived IS NULL \
                 ORDER BY time_updated DESC",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(SessionRow {
                    id: r.get(0)?,
                    directory: r.get(1)?,
                    created: r.get(2)?,
                    updated: r.get(3)?,
                })
            })
            .map_err(db_err)?;
        let mut sessions: Vec<SessionRow> = Vec::new();
        for r in rows {
            sessions.push(r.map_err(db_err)?);
        }
        drop(stmt);

        let procs: Vec<_> = procs(&self.proc_root)?
            .into_iter()
            .filter(|p| p.args.first().map(|a| base(a)) == Some("opencode"))
            .collect();
        let now = now_ms();
        let mut claimed: HashSet<&str> = HashSet::new();
        let mut out: Vec<(i64, Discovered)> = Vec::new();
        for p in &procs {
            if let Some(s) = sessions
                .iter()
                .find(|s| s.directory == p.cwd && !claimed.contains(s.id.as_str()))
            {
                claimed.insert(&s.id);
                out.push((
                    s.updated,
                    Discovered {
                        kind: Kind::OpenCode,
                        pid: p.pid,
                        cwd: s.directory.clone(),
                        path: s.id.clone(),
                    },
                ));
            }
        }
        let fallback_pid = procs.first().map(|p| p.pid).unwrap_or(0);
        for s in &sessions {
            if claimed.contains(s.id.as_str()) || now - s.updated > LIVE_WINDOW_MS {
                continue;
            }
            claimed.insert(&s.id);
            out.push((
                s.updated,
                Discovered {
                    kind: Kind::OpenCode,
                    pid: fallback_pid,
                    cwd: s.directory.clone(),
                    path: s.id.clone(),
                },
            ));
        }
        out.sort_by_key(|(updated, _)| std::cmp::Reverse(*updated));
        Ok(out.into_iter().map(|(_, d)| d).collect())
    }

    fn reader(&self, path: &str) -> Box<dyn TranscriptReader> {
        Box::new(DbReader::new(&self.db, path.to_string()))
    }

    fn earlier(&self, cwd: &str, current: &str) -> Vec<Earlier> {
        let Ok(Some(conn)) = self.open() else {
            return Vec::new();
        };
        let Ok(rows) = self.sessions_in(&conn, cwd) else {
            return Vec::new();
        };
        rows.into_iter()
            .filter(|s| s.id != current)
            .map(|s| Earlier {
                id: s.id.chars().take(8).collect(),
                path: s.id,
                started: dt(s.created),
            })
            .collect()
    }

    fn subagent_paths(&self, parents: &[String]) -> HashMap<String, Vec<String>> {
        let Ok(Some(conn)) = self.open() else {
            return HashMap::new();
        };
        let mut out = HashMap::new();
        for parent in parents {
            if parent.is_empty() {
                continue;
            }
            let mut stmt = match conn
                .prepare("SELECT id FROM session_v2 WHERE parent_id = ?1 ORDER BY time_created")
            {
                Ok(s) => s,
                Err(_) => continue,
            };
            let Ok(rows) = stmt.query_map([parent], |r| r.get::<_, String>(0)) else {
                continue;
            };
            let children: Vec<String> = rows.flatten().collect();
            if !children.is_empty() {
                out.insert(parent.clone(), children);
            }
        }
        out
    }
}

/// Incremental reader over one session's messages in the database.
/// A cursor on the per-session `seq` (monotonic in `session_message`)
/// makes each poll read only new messages; the first read returns the
/// whole transcript. Non-conversation message types (idle, system,
/// model-switched, …) advance the cursor and are otherwise skipped.
struct DbReader {
    db: PathBuf,
    session_id: String,
    st: State,
    conn: Option<Connection>,
    cursor: i64,
}

impl DbReader {
    fn new(db: &Path, session_id: String) -> Self {
        DbReader {
            db: db.to_path_buf(),
            session_id,
            st: State::default(),
            conn: None,
            cursor: 0,
        }
    }

    fn conn(&mut self) -> io::Result<&Connection> {
        if self.conn.is_none() {
            self.conn = open_readonly(&self.db)?;
        }
        self.conn
            .as_ref()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "opencode database not found"))
    }

    /// Refreshes cumulative state from the session row. False when the
    /// session no longer exists.
    fn refresh_session(&mut self) -> io::Result<bool> {
        let sid = self.session_id.clone();
        let row = {
            let conn = self.conn()?;
            conn.query_row(
                "SELECT directory, COALESCE(title,''), parent_id, time_created, time_updated, time_archived \
                 FROM session_v2 WHERE id = ?1",
                [&sid],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, Option<i64>>(5)?,
                    ))
                },
            )
        };
        match row {
            Ok((directory, title, parent, created, updated, archived)) => {
                self.st.id = sid;
                self.st.cwd = directory;
                self.st.title = title;
                self.st.parent_session = parent.unwrap_or_default();
                self.st.started = dt(created);
                self.st.modified = Some(systime(updated));
                self.st.exited = archived.is_some();
                Ok(true)
            }
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(false),
            Err(e) => Err(db_err(e)),
        }
    }
}

#[derive(Deserialize)]
struct MsgData {
    /// User message text, inline in v2 (assistant text is in parts).
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    model: Option<MsgModel>,
    #[serde(default)]
    tokens: Option<MsgTokens>,
}

#[derive(Deserialize)]
struct MsgModel {
    #[serde(default)]
    id: String,
}

#[derive(Deserialize)]
struct MsgTokens {
    #[serde(default)]
    total: Option<u64>,
    #[serde(default)]
    input: Option<u64>,
    #[serde(default)]
    output: Option<u64>,
    #[serde(default)]
    reasoning: Option<u64>,
    #[serde(default)]
    cache: Option<MsgCache>,
}

#[derive(Deserialize)]
struct MsgCache {
    #[serde(default)]
    read: Option<u64>,
    #[serde(default)]
    write: Option<u64>,
}

impl MsgTokens {
    fn total(&self) -> u64 {
        match self.total {
            Some(t) => t,
            None => {
                self.input.unwrap_or(0)
                    + self.output.unwrap_or(0)
                    + self.reasoning.unwrap_or(0)
                    + self
                        .cache
                        .as_ref()
                        .map(|c| c.read.unwrap_or(0) + c.write.unwrap_or(0))
                        .unwrap_or(0)
            }
        }
    }
}

#[derive(Deserialize)]
struct PartData {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    text: Option<String>,
}

impl TranscriptReader for DbReader {
    fn read_new(&mut self) -> io::Result<Vec<Record>> {
        if !self.refresh_session()? {
            return Ok(Vec::new());
        }
        // Collect messages and their parts first (owned), so the state
        // updates below do not borrow the connection.
        let sid = self.session_id.clone();
        let cursor = self.cursor;
        let msgs: Vec<(String, i64, i64, String, String, Vec<PartData>)> = {
            let conn = self.conn()?;
            let mut stmt = conn
                .prepare(
                    "SELECT id, seq, time_created, type, data FROM session_message \
                     WHERE session_id = ?1 AND seq > ?2 ORDER BY seq LIMIT 1000",
                )
                .map_err(db_err)?;
            let rows = stmt
                .query_map(rusqlite::params![sid, cursor], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                })
                .map_err(db_err)?;
            let raw: Vec<(String, i64, i64, String, String)> =
                rows.collect::<Result<_, _>>().map_err(db_err)?;
            drop(stmt);
            let mut collected = Vec::with_capacity(raw.len());
            for (msg_id, seq, created, kind, data) in raw {
                let mut pst = conn
                    .prepare("SELECT data FROM session_part WHERE message_id = ?1 ORDER BY ordinal")
                    .map_err(db_err)?;
                let parts: Vec<PartData> = pst
                    .query_map([&msg_id], |r| r.get::<_, String>(0))
                    .map_err(db_err)?
                    .flatten()
                    .filter_map(|d| serde_json::from_str::<PartData>(&d).ok())
                    .collect();
                drop(pst);
                collected.push((msg_id, seq, created, kind, data, parts));
            }
            collected
        };

        let mut out = Vec::new();
        for (_msg_id, seq, created, kind, data, parts) in msgs {
            self.cursor = seq;
            if !matches!(kind.as_str(), "user" | "assistant") {
                continue;
            }
            let Ok(m) = serde_json::from_str::<MsgData>(&data) else {
                continue;
            };
            if kind == "assistant" {
                if let Some(model) = m
                    .model
                    .as_ref()
                    .map(|mm| mm.id.clone())
                    .filter(|id| !id.is_empty())
                {
                    self.st.model = model.clone();
                    *self.st.model_msgs.entry(model.clone()).or_default() += 1;
                    let tokens = m.tokens.as_ref().map(MsgTokens::total).unwrap_or(0);
                    if tokens > 0 {
                        *self.st.model_tokens.entry(model).or_default() += tokens;
                    }
                }
            }
            let mut texts: Vec<String> = Vec::new();
            let mut tools = false;
            for p in parts {
                match p.kind.as_str() {
                    "text" => {
                        if let Some(t) = p.text {
                            if !t.trim().is_empty() {
                                texts.push(t);
                            }
                        }
                    }
                    "tool" => tools = true,
                    _ => {}
                }
            }
            self.st.last = Turn {
                role: kind.clone(),
                tool_calls: tools,
            };
            // User text is inline in the message row; parts are the fallback.
            let text = match (&kind[..], m.text.as_deref()) {
                ("user", Some(t)) if !t.trim().is_empty() => t.to_string(),
                _ => texts.join("\n"),
            };
            if !text.trim().is_empty() {
                out.push(Record {
                    time: dt(created),
                    role: kind,
                    text,
                });
            }
        }
        Ok(out)
    }

    fn restarted(&self) -> bool {
        false
    }

    fn state(&self) -> &State {
        &self.st
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    fn test_db(path: &Path) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "CREATE TABLE session_v2 (id TEXT PRIMARY KEY, parent_id TEXT, directory TEXT NOT NULL, \
             title TEXT, time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL, \
             time_archived INTEGER); \
             CREATE TABLE session_message (id TEXT PRIMARY KEY, session_id TEXT NOT NULL, \
             type TEXT NOT NULL, seq INTEGER NOT NULL, time_created INTEGER NOT NULL, \
             time_updated INTEGER NOT NULL, data TEXT NOT NULL); \
             CREATE TABLE session_part (message_id TEXT NOT NULL, session_id TEXT NOT NULL, \
             ordinal INTEGER NOT NULL, type TEXT NOT NULL, call_id TEXT, \
             time_created INTEGER NOT NULL, time_updated INTEGER NOT NULL, data TEXT NOT NULL, \
             PRIMARY KEY (message_id, ordinal));",
        )
        .unwrap();
    }

    fn add_session(
        conn: &Connection,
        id: &str,
        parent: Option<&str>,
        dir: &str,
        title: &str,
        created: i64,
        updated: i64,
    ) {
        conn.execute(
            "INSERT INTO session_v2 VALUES (?1,?2,?3,?4,?5,?6,NULL)",
            rusqlite::params![id, parent, dir, title, created, updated],
        )
        .unwrap();
    }

    fn add_msg(
        conn: &Connection,
        id: &str,
        sid: &str,
        kind: &str,
        seq: i64,
        t: i64,
        data: &str,
        parts: &[&str],
    ) {
        conn.execute(
            "INSERT INTO session_message VALUES (?1,?2,?3,?4,?5,?5,?6)",
            rusqlite::params![id, sid, kind, seq, t, data],
        )
        .unwrap();
        for (i, p) in parts.iter().enumerate() {
            let ptype = if p.contains("\"tool\"") {
                "tool"
            } else if p.contains("\"reasoning\"") {
                "reasoning"
            } else {
                "text"
            };
            conn.execute(
                "INSERT INTO session_part VALUES (?1,?2,?3,?4,NULL,?5,?5,?6)",
                rusqlite::params![id, sid, i as i64, ptype, t + i as i64, p],
            )
            .unwrap();
        }
    }

    #[test]
    fn reader_loads_transcript_with_roles_tools_and_tokens() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("opencode.db");
        test_db(&db);
        let c = Connection::open(&db).unwrap();
        add_session(
            &c,
            "ses_top",
            None,
            "/app/oc",
            "Top title",
            1_700_000_000_000,
            1_700_000_100_000,
        );
        add_msg(
            &c,
            "msg_u1",
            "ses_top",
            "user",
            1,
            1_700_000_001_000,
            r#"{"text":"hi there"}"#,
            &[],
        );
        add_msg(
            &c,
            "msg_a1",
            "ses_top",
            "assistant",
            2,
            1_700_000_002_000,
            r#"{"model":{"id":"m-x"},"tokens":{"input":10,"output":5,"cache":{"read":2,"write":3}}}"#,
            &[
                r#"{"type":"reasoning","text":"secret"}"#,
                r#"{"type":"text","text":"hello"}"#,
                r#"{"type":"tool","tool":"bash","state":{"status":"running"}}"#,
            ],
        );
        drop(c);

        let src = OpenCode::new(&db, dir.path().join("proc"));
        let s = src.load(Path::new("ses_top")).unwrap();
        assert_eq!(s.id, "ses_top");
        assert_eq!(s.cwd, "/app/oc");
        assert_eq!(s.title, "Top title");
        assert_eq!(s.model, "m-x");
        assert_eq!(s.model_tokens["m-x"], 20);
        assert_eq!(s.model_msgs["m-x"], 1);
        let texts: Vec<&str> = s.records.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, ["hi there", "hello"]);
        assert_eq!(s.records[0].role, "user");
        assert_eq!(s.last.role, "assistant");
        assert!(s.last.tool_calls);
        assert_eq!(src.label(Path::new("ses_top")), "Top title");
    }

    fn fake_opencode(root: &Path, pid: u32, cwd: &str) {
        let dir = root.join(pid.to_string());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("cmdline"), b"opencode\0").unwrap();
        symlink(cwd, dir.join("cwd")).unwrap();
    }

    #[test]
    fn scan_claims_by_process_cwd_then_recent_window() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("opencode.db");
        test_db(&db);
        let now = now_ms();
        let c = Connection::open(&db).unwrap();
        // Old session in the TUI's cwd (claimed regardless of age), a fresh
        // session elsewhere (window), a stale one in a third cwd (absent),
        // and a child session (never top-level).
        add_session(
            &c,
            "ses_old",
            None,
            "/app/oc",
            "Old",
            now - 90 * 60_000,
            now - 90 * 60_000,
        );
        add_session(
            &c,
            "ses_new",
            None,
            "/app/other",
            "New",
            now - 5_000,
            now - 4_000,
        );
        add_session(
            &c,
            "ses_stale",
            None,
            "/app/stale",
            "Stale",
            now - 90 * 60_000,
            now - 90 * 60_000,
        );
        add_session(
            &c,
            "ses_child",
            Some("ses_old"),
            "/app/oc",
            "Child",
            now - 80_000,
            now - 90_000,
        );
        drop(c);
        let proc = dir.path().join("proc");
        fake_opencode(&proc, 555, "/app/oc");

        let src = OpenCode::new(&db, &proc);
        let got = src.scan().unwrap();
        let ids: Vec<&str> = got.iter().map(|d| d.path.as_str()).collect();
        assert_eq!(ids, ["ses_new", "ses_old"]);
        assert_eq!(got[1].pid, 555);
        assert_eq!(got[0].pid, 555); // fallback: first opencode pid
        assert!(got.iter().all(|d| d.kind == Kind::OpenCode));

        // Subagent listing and earlier sessions by directory.
        let kids = src.subagent_paths(&["ses_old".into(), "ses_new".into()]);
        assert_eq!(kids["ses_old"], ["ses_child"]);
        let earlier = src.earlier("/app/oc", "ses_old");
        assert!(earlier.is_empty());
        let earlier = src.earlier("/app/other", "");
        assert_eq!(earlier.len(), 1);
        assert_eq!(earlier[0].id, "ses_new");
    }

    #[test]
    fn missing_database_scans_empty_and_load_errors() {
        let dir = tempfile::tempdir().unwrap();
        let src = OpenCode::new(dir.path().join("nope.db"), dir.path().join("proc"));
        fs::create_dir_all(dir.path().join("proc")).unwrap();
        assert!(src.scan().unwrap().is_empty());
        assert!(src.load(Path::new("ses_x")).is_err());
    }
}
