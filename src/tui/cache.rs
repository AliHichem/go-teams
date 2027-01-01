//! The kanban persistence cache: closed tickets (tombstones plus seeded
//! earlier closures), kept as light cards in go-teams' own state file so
//! they survive a restart. This is
//! the one file go-teams writes — never transcripts, the work log, or omp
//! state. I/O failures are silent (a read-only viewer must not break);
//! the file is replaced atomically.

use std::path::PathBuf;
use std::time::SystemTime;

use chrono::{DateTime, FixedOffset, Utc};
use serde::{Deserialize, Serialize};

use super::kanban::{Status, Ticket};
use crate::source::Kind;

/// Cache file name under the state directory.
const FILE_NAME: &str = "kanban-cache.json";
/// Most tickets kept on disk, newest first.
pub(super) const MAX_TICKETS: usize = 500;

/// On-disk shape: one Closed ticket, timestamps as RFC 3339 strings.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredTicket {
    id: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    agent: String,
    kind: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    project: String,
    #[serde(default)]
    cwd: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    started: Option<String>,
    #[serde(default)]
    closed_at: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct CacheFile {
    version: u32,
    #[serde(default)]
    tickets: Vec<StoredTicket>,
}

fn kind_named(name: &str) -> Option<Kind> {
    match name {
        "omp" => Some(Kind::Omp),
        "claude" => Some(Kind::Claude),
        "gemini" => Some(Kind::Gemini),
        "codex" => Some(Kind::Codex),
        "cursor" => Some(Kind::Cursor),
        "opencode" => Some(Kind::OpenCode),
        _ => None,
    }
}

fn parse_started(s: &Option<String>) -> Option<DateTime<FixedOffset>> {
    s.as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
}

fn parse_closed(s: &Option<String>) -> Option<SystemTime> {
    s.as_deref()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.with_timezone(&Utc).into())
}

impl From<&Ticket> for StoredTicket {
    fn from(t: &Ticket) -> StoredTicket {
        StoredTicket {
            id: t.id.clone(),
            key: t.key.clone(),
            agent: t.agent.clone(),
            kind: t.kind.as_str().to_string(),
            title: t.title.clone(),
            model: t.model.clone(),
            project: t.project.clone(),
            cwd: t.cwd.clone(),
            path: t.path.clone(),
            started: t.started.map(|d| d.to_rfc3339()),
            closed_at: t.closed_at.map(|at| DateTime::<Utc>::from(at).to_rfc3339()),
        }
    }
}

impl StoredTicket {
    fn into_ticket(self) -> Option<Ticket> {
        Some(Ticket {
            id: self.id,
            key: self.key,
            agent: self.agent,
            kind: kind_named(&self.kind)?,
            title: self.title,
            model: self.model,
            project: self.project,
            cwd: self.cwd,
            path: self.path,
            status: Status::Closed,
            started: parse_started(&self.started),
            closed_at: parse_closed(&self.closed_at),
        })
    }
}

/// Tickets newest-closed first, deduped by identity, capped.
fn newest(mut tickets: Vec<Ticket>) -> Vec<Ticket> {
    tickets.sort_by_key(|t| std::cmp::Reverse(t.closed_at));
    let mut seen = std::collections::HashSet::new();
    tickets.retain(|t| seen.insert(t.id.clone()));
    tickets.truncate(MAX_TICKETS);
    tickets
}

/// The cache path for a state dir and home dir.
fn path_for(state: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    if let Some(d) = state.filter(|d| !d.as_os_str().is_empty()) {
        return Some(d.join("go-teams").join(FILE_NAME));
    }
    home.filter(|h| !h.as_os_str().is_empty())
        .map(|h| h.join(".local/state/go-teams").join(FILE_NAME))
}

/// The cache path: `$GO_TEAMS_KANBAN_CACHE` overrides (empty disables),
/// else `$XDG_STATE_HOME/go-teams/…`, else `~/.local/state/go-teams/…`.
/// None when no home is known.
pub(super) fn default_path() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os("GO_TEAMS_KANBAN_CACHE") {
        return if v.is_empty() {
            None
        } else {
            Some(PathBuf::from(v))
        };
    }
    path_for(
        std::env::var_os("XDG_STATE_HOME").map(PathBuf::from),
        std::env::var_os("HOME").map(PathBuf::from),
    )
}

/// Loads cached closed tickets; a missing or corrupt file yields none.
pub(super) fn load(path: &std::path::Path) -> Vec<Ticket> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(file) = serde_json::from_str::<CacheFile>(&text) else {
        return Vec::new();
    };
    let tickets: Vec<Ticket> = file
        .tickets
        .into_iter()
        .filter_map(StoredTicket::into_ticket)
        .collect();
    newest(tickets)
}

/// Stores `tickets` (Closed only) atomically: temp file, then rename.
pub(super) fn store(path: &std::path::Path, tickets: &[Ticket]) -> std::io::Result<()> {
    let stored: Vec<StoredTicket> = newest(
        tickets
            .iter()
            .filter(|t| t.status == Status::Closed)
            .cloned()
            .collect(),
    )
    .iter()
    .map(StoredTicket::from)
    .collect();
    let file = CacheFile {
        version: 1,
        tickets: stored,
    };
    let text = serde_json::to_string_pretty(&file)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn ticket(id: &str, closed_at: SystemTime) -> Ticket {
        Ticket {
            id: id.into(),
            key: id.into(),
            agent: "someone".into(),
            kind: Kind::Omp,
            title: "card".into(),
            model: "muse".into(),
            project: "/app/x".into(),
            cwd: "/app/x".into(),
            path: format!("/{id}.jsonl"),
            status: Status::Closed,
            started: Some(
                Utc.with_ymd_and_hms(2026, 12, 30, 1, 2, 3)
                    .unwrap()
                    .fixed_offset(),
            ),
            closed_at: Some(closed_at),
        }
    }

    #[test]
    fn roundtrip_survives_restart_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let t0 = SystemTime::UNIX_EPOCH;
        let t1 = t0 + std::time::Duration::from_secs(60);
        store(&path, &[ticket("a", t0), ticket("b", t1)]).unwrap();
        let loaded = load(&path);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].id, "b");
        assert_eq!(loaded[1].id, "a");
        assert_eq!(loaded[0].closed_at, Some(t1));
        assert_eq!(loaded[0].kind, Kind::Omp);
        assert_eq!(loaded[0].model, "muse");
        assert_eq!(loaded[0].agent, "someone");
        assert!(loaded[0].started.is_some());
    }

    #[test]
    fn missing_or_corrupt_file_loads_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(&dir.path().join("nope.json")).is_empty());
        let path = dir.path().join(FILE_NAME);
        std::fs::write(&path, "{not json").unwrap();
        assert!(load(&path).is_empty());
        std::fs::write(
            &path,
            r#"{"version":1,"tickets":[{"id":"x","kind":"bogus"}]}"#,
        )
        .unwrap();
        assert!(load(&path).is_empty());
    }

    #[test]
    fn store_caps_at_max_and_keeps_newest() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let base = SystemTime::UNIX_EPOCH;
        let many: Vec<Ticket> = (0..MAX_TICKETS + 10)
            .map(|i| {
                ticket(
                    &format!("t{i}"),
                    base + std::time::Duration::from_secs(i as u64),
                )
            })
            .collect();
        store(&path, &many).unwrap();
        let loaded = load(&path);
        assert_eq!(loaded.len(), MAX_TICKETS);
        assert_eq!(loaded[0].id, format!("t{}", MAX_TICKETS + 9));
    }

    #[test]
    fn path_for_prefers_state_then_home() {
        assert_eq!(
            path_for(Some(PathBuf::from("/s")), Some(PathBuf::from("/h"))),
            Some(PathBuf::from("/s/go-teams/kanban-cache.json"))
        );
        assert_eq!(
            path_for(None, Some(PathBuf::from("/h"))),
            Some(PathBuf::from("/h/.local/state/go-teams/kanban-cache.json"))
        );
        assert_eq!(path_for(None, None), None);
    }
}
