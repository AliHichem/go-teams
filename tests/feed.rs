//! Feed integration: a fake `/proc` tree and tempdir transcripts driven
//! through the real `Feed::poll` → `model::fold` path. Covers discovery,
//! incremental re-reads, the subagent walk (including a grandchild),
//! snapshot immutability, process exit, and the feed's delegation to the
//! selected agent's source (`earlier`/`load`/`label`).

use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use go_teams::feed::Feed;
use go_teams::model;
use go_teams::source::Kind;
use go_teams::sources::{Claude, Codex, Cursor, Omp, OpenCode};
use go_teams::status::State;

fn fake_proc(root: &Path, pid: u32, argv: &[&str], cwd: &str) -> PathBuf {
    let dir = root.join(pid.to_string());
    fs::create_dir_all(&dir).unwrap();
    let mut raw = argv.join("\0");
    raw.push('\0');
    fs::write(dir.join("cmdline"), raw).unwrap();
    symlink(cwd, dir.join("cwd")).unwrap();
    dir
}

fn write(path: &Path, lines: &[String]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut f = fs::File::create(path).unwrap();
    for l in lines {
        writeln!(f, "{l}").unwrap();
    }
}

fn append(path: &Path, line: &str) {
    // The subagent walk skips unchanged files by mtime; make the append
    // land in a later mtime tick.
    std::thread::sleep(Duration::from_millis(5));
    let mut f = fs::OpenOptions::new().append(true).open(path).unwrap();
    writeln!(f, "{line}").unwrap();
}

fn session_line(id: &str, cwd: &str, parent: Option<&str>) -> String {
    match parent {
        Some(p) => format!(
            r#"{{"type":"session","id":"{id}","cwd":"{cwd}","parentSession":"{p}","timestamp":"2026-12-24T00:00:00Z"}}"#
        ),
        None => format!(
            r#"{{"type":"session","id":"{id}","cwd":"{cwd}","timestamp":"2026-12-24T00:00:00Z"}}"#
        ),
    }
}

fn msg(role: &str, content: &str) -> String {
    format!(
        r#"{{"type":"message","message":{{"role":"{role}","content":"{content}","timestamp":"2026-12-24T00:01:00Z"}}}}"#
    )
}

/// A world with one omp session (plus subagent and grandchild transcripts)
/// and one bare omp process with no transcript.
struct World {
    _root: tempfile::TempDir,
    sessions: PathBuf,
    proc: PathBuf,
    omp_dir: PathBuf,
    parent: PathBuf,
    sub: PathBuf,
    leaf: PathBuf,
    bare_dir: PathBuf,
    cwd: String,
}

fn world() -> World {
    let root = tempfile::tempdir().unwrap();
    let base = root.path();
    let cwd = "/app/x".to_string();
    let trs = base.join("transcripts");
    let parent = trs.join("sess1.jsonl");
    let sub = trs.join("sess1/Sub.jsonl");
    let leaf = trs.join("sess1/Sub/Leaf.jsonl");

    write(
        &parent,
        &[
            session_line("s1", &cwd, None),
            msg("user", "hi"),
            r#"{"type":"message","message":{"role":"assistant","model":"m1","content":[{"type":"text","text":"hello"}],"usage":{"totalTokens":7},"timestamp":"2026-12-24T00:02:00Z"}}"#.into(),
        ],
    );
    write(
        &sub,
        &[
            session_line("sub1", &cwd, Some(&parent.to_string_lossy())),
            msg("user", "look into it"),
        ],
    );
    write(
        &leaf,
        &[
            session_line("leaf1", &cwd, Some(&sub.to_string_lossy())),
            msg("user", "deeper"),
        ],
    );

    // An earlier session in the same worktree (slug dir), labelled by title.
    let sessions = base.join("sessions");
    let earlier = sessions
        .join("--app-x--")
        .join("2026-12-23T00-00-00-000Z_eeeeeeee-1.jsonl");
    write(
        &earlier,
        &[
            session_line("eeeeeeee-1", &cwd, None),
            r#"{"type":"title","title":"Old work"}"#.into(),
            msg("user", "earlier hi"),
        ],
    );

    let proc = base.join("proc");
    let omp_dir = fake_proc(
        &proc,
        237760,
        &["omp", "--restore", &parent.to_string_lossy()],
        &cwd,
    );
    let bare_dir = fake_proc(&proc, 239518, &["omp"], "/app/bare");

    World {
        _root: root,
        sessions,
        proc,
        omp_dir,
        parent,
        sub,
        leaf,
        bare_dir,
        cwd,
    }
}

fn feed(w: &World) -> Feed {
    Feed::new(vec![Box::new(Omp::new(&w.proc, "", &w.sessions))])
}

#[test]
fn poll_binds_transcripts_walks_subs_and_folds_agents() {
    let w = world();
    let mut f = feed(&w);
    f.poll().unwrap();

    let live = f.live();
    assert_eq!(live.len(), 2);
    let (s1, bare) = (&live[0], &live[1]);
    assert_eq!(s1.kind, Kind::Omp);
    assert_eq!(s1.pid, 237760);
    assert_eq!(s1.cwd, w.cwd);
    assert_eq!(s1.path, w.parent.to_string_lossy());
    assert_eq!(s1.session.id, "s1");
    assert_eq!(s1.session.model, "m1");
    assert_eq!(s1.session.model_tokens["m1"], 7);
    let texts: Vec<&str> = s1.session.records.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, ["hi", "hello"]);
    assert_eq!(s1.session.last.role, "assistant");

    // Bare omp: no transcript, shown by pid only.
    assert!(bare.path.is_empty());
    assert!(bare.session.id.is_empty());
    assert!(bare.session.records.is_empty());

    // Subagent walk: child and grandchild, linked by parentSession.
    let subs = f.subs();
    assert_eq!(subs.len(), 2);
    assert_eq!(
        subs[w.sub.to_str().unwrap()].parent_session,
        w.parent.to_string_lossy()
    );
    assert_eq!(
        subs[w.leaf.to_str().unwrap()].parent_session,
        w.sub.to_string_lossy()
    );

    // Fold: namespaced keys, subagent tree with the grandchild nested.
    let agents = model::fold_with(live, subs, SystemTime::now());
    assert_eq!(agents[0].key, "omp:s1");
    assert_eq!(agents[0].name, "x");
    assert_eq!(agents[0].state, State::Waiting);
    assert_eq!(agents[1].key, "omp:pid:239518");
    assert_eq!(agents[0].subs.len(), 1);
    assert_eq!(agents[0].subs[0].name, "Sub");
    assert_eq!(agents[0].subs[0].state, State::Working);
    assert_eq!(agents[0].subs[0].subs.len(), 1);
    assert_eq!(agents[0].subs[0].subs[0].name, "Leaf");

    // Delegation: earlier list, load and label through the feed by kind.
    let earlier = f.earlier(Kind::Omp, &w.cwd, &s1.path);
    assert_eq!(earlier.len(), 1);
    assert_eq!(earlier[0].id, "eeeeeeee");
    assert!(earlier[0].path.ends_with("eeeeeeee-1.jsonl"));
    assert_eq!(f.label(Kind::Omp, Path::new(&earlier[0].path)), "Old work");
    let loaded = f.load(Kind::Omp, Path::new(&earlier[0].path)).unwrap();
    assert_eq!(loaded.id, "eeeeeeee-1");
    assert_eq!(loaded.records.len(), 1);
}

#[test]
fn appends_are_picked_up_without_mutating_prior_snapshots() {
    let w = world();
    let mut f = feed(&w);
    f.poll().unwrap();
    let before = f.live()[0].session.clone();
    assert_eq!(before.records.len(), 2);

    append(
        &w.parent,
        r#"{"type":"message","message":{"role":"assistant","model":"m1","content":[{"type":"toolCall","name":"read"}],"timestamp":"2026-12-24T00:03:00Z"}}"#,
    );
    append(&w.sub, &msg("assistant", "sub answer"));
    f.poll().unwrap();

    let after = &f.live()[0];
    // The snapshot handed out before the append is unchanged.
    assert_eq!(before.records.len(), 2);
    assert_eq!(before.last.tool_calls, false);
    // The new poll sees the tool call and counts the extra assistant message.
    assert_eq!(after.session.last.role, "assistant");
    assert!(after.session.last.tool_calls);
    assert_eq!(after.session.model_msgs["m1"], 2);
    assert_eq!(after.session.records.len(), 2); // tool-call turn has no text

    // The subagent's append was re-read (mtime changed) and it now reads Done.
    let subs = f.subs();
    let sub = &subs[w.sub.to_str().unwrap()];
    assert_eq!(sub.records.len(), 2);
    let agents = model::fold_with(f.live(), subs, SystemTime::now());
    assert_eq!(agents[0].subs[0].state, State::Done);
}

#[test]
fn exited_processes_leave_the_feed() {
    let w = world();
    let mut f = feed(&w);
    f.poll().unwrap();
    assert_eq!(f.live().len(), 2);
    assert_eq!(f.subs().len(), 2);

    fs::remove_dir_all(&w.omp_dir).unwrap();
    fs::remove_dir_all(&w.bare_dir).unwrap();
    f.poll().unwrap();

    assert!(f.live().is_empty());
    assert!(f.subs().is_empty());
}

/// Two registered sources polled by one feed: omp (pid-only bare process
/// plus the session world above) and Claude (slug-dir transcript). Kinds,
/// keys and states stay separate; appends to the Claude transcript are
/// picked up on the next poll.
#[test]
fn poll_mixes_sources_with_distinct_kinds() {
    let w = world();
    let croot = tempfile::tempdir().unwrap();
    let projects = croot.path().join("projects");
    let cfile = projects
        .join("-app-y")
        .join("33333333-3333-3333-3333-333333333333.jsonl");
    write(
        &cfile,
        &[
            r#"{"type":"mode","sessionId":"33333333-3333-3333-3333-333333333333"}"#.into(),
            r#"{"type":"user","cwd":"/app/y","sessionId":"33333333-3333-3333-3333-333333333333","message":{"role":"user","content":"claude hi"},"timestamp":"2026-12-24T00:01:00Z"}"#.into(),
            r#"{"type":"assistant","message":{"role":"assistant","model":"claude-x","content":[{"type":"text","text":"claude hello"}],"usage":{"input_tokens":4,"output_tokens":6},"timestamp":"2026-12-24T00:02:00Z"}}"#.into(),
        ],
    );
    let cproc = croot.path().join("proc");
    fake_proc(&cproc, 4242, &["claude"], "/app/y");

    let mut f = Feed::new(vec![
        Box::new(Omp::new(&w.proc, "", &w.sessions)),
        Box::new(Claude::new(&cproc, &projects)),
    ]);
    f.poll().unwrap();

    let live = f.live();
    assert_eq!(live.len(), 3);
    let kinds: Vec<Kind> = live.iter().map(|l| l.kind).collect();
    assert_eq!(kinds, [Kind::Omp, Kind::Omp, Kind::Claude]);
    let claude = &live[2];
    assert_eq!(claude.pid, 4242);
    assert_eq!(claude.session.id, "33333333-3333-3333-3333-333333333333");
    assert_eq!(claude.session.model_tokens["claude-x"], 10);
    assert_eq!(claude.session.records.len(), 2);

    let agents = model::fold_with(live, f.subs(), SystemTime::now());
    let keys: Vec<&str> = agents.iter().map(|a| a.key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "omp:s1",
            "omp:pid:239518",
            "claude:33333333-3333-3333-3333-333333333333"
        ]
    );
    assert_eq!(agents[2].state, State::Waiting);

    append(
        &cfile,
        r#"{"type":"user","message":{"role":"user","content":"again"},"timestamp":"2026-12-24T00:03:00Z"}"#,
    );
    f.poll().unwrap();
    assert_eq!(f.live()[2].session.records.len(), 3);
    assert_eq!(f.live()[2].session.last.role, "user");
}

/// A Codex session flows through the same feed and fold: the process
/// claims the rollout whose session_meta cwd matches, token deltas land
/// on the turn_context model, and earlier/label delegate to the source.
#[test]
fn poll_reads_codex_rollout() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("codex-home");
    let rollout = home
        .join("sessions/2026/12/24")
        .join("rollout-2026-12-24T01-00-00-44444444-4444-4444-4444-444444444444.jsonl");
    write(
        &rollout,
        &[
            r#"{"timestamp":"2026-12-24T00:00:00Z","type":"session_meta","payload":{"id":"44444444-4444-4444-4444-444444444444","cwd":"/app/z"}}"#.into(),
            r#"{"timestamp":"2026-12-24T00:01:00Z","type":"turn_context","payload":{"cwd":"/app/z","model":"gpt-x"}}"#.into(),
            r#"{"timestamp":"2026-12-24T00:01:00Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"codex hi"}]}}"#.into(),
            r#"{"timestamp":"2026-12-24T00:02:00Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"total_tokens":12},"last_token_usage":{"total_tokens":12}}}}"#.into(),
            r#"{"timestamp":"2026-12-24T00:02:00Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"codex hello"}]}}"#.into(),
        ],
    );
    let proc_root = root.path().join("proc");
    fake_proc(&proc_root, 4243, &["codex"], "/app/z");

    let mut f = Feed::new(vec![Box::new(Codex::new(&proc_root, &home))]);
    f.poll().unwrap();

    let live = f.live();
    assert_eq!(live.len(), 1);
    let s = &live[0];
    assert_eq!(s.kind, Kind::Codex);
    assert_eq!(s.pid, 4243);
    assert_eq!(s.session.id, "44444444-4444-4444-4444-444444444444");
    assert_eq!(s.session.model, "gpt-x");
    assert_eq!(s.session.model_tokens["gpt-x"], 12);
    let texts: Vec<&str> = s.session.records.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, ["codex hi", "codex hello"]);

    let agents = model::fold_with(live, f.subs(), SystemTime::now());
    assert_eq!(agents[0].key, "codex:44444444-4444-4444-4444-444444444444");
    assert_eq!(agents[0].state, State::Waiting);
    assert!(f.earlier(Kind::Codex, "/app/z", &s.path).is_empty());
    assert_eq!(f.label(Kind::Codex, &rollout), "codex hi");

    append(
        &rollout,
        r#"{"timestamp":"2026-12-24T00:03:00Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"again"}]}}"#,
    );
    f.poll().unwrap();
    assert_eq!(f.live()[0].session.records.len(), 3);
    assert_eq!(f.live()[0].session.last.role, "user");
}

/// A Cursor Agent CLI session flows through the same feed and fold: the
/// `agent` process claims the newest mirror in its slug directory, the
/// prompt envelope is unwrapped, and appends arrive on the next poll.
#[test]
fn poll_reads_cursor_transcript() {
    let root = tempfile::tempdir().unwrap();
    let projects = root.path().join("projects");
    let chats = root.path().join("chats");
    let id = "66666666-6666-6666-6666-666666666666";
    let file = projects
        .join("app-z")
        .join("agent-transcripts")
        .join(id)
        .join(format!("{id}.jsonl"));
    write(
        &file,
        &[
            r#"{"role":"user","message":{"content":[{"type":"text","text":"<timestamp>Thursday, Sep 3, 2026, 6:52 AM (UTC-7)</timestamp><user_query>cursor hi</user_query>"}]}}"#.into(),
            r#"{"role":"assistant","message":{"content":[{"type":"text","text":"cursor hello"}]}}"#.into(),
            r#"{"type":"turn_ended"}"#.into(),
        ],
    );
    let proc_root = root.path().join("proc");
    fake_proc(&proc_root, 4244, &["agent"], "/app/z");

    let mut f = Feed::new(vec![Box::new(Cursor::new(&proc_root, &projects, &chats))]);
    f.poll().unwrap();

    let live = f.live();
    assert_eq!(live.len(), 1);
    let s = &live[0];
    assert_eq!(s.kind, Kind::Cursor);
    assert_eq!(s.pid, 4244);
    assert_eq!(s.session.id, id);
    let texts: Vec<&str> = s.session.records.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, ["cursor hi", "cursor hello"]);
    assert_eq!(
        s.session.records[0].time.map(|t| t.to_rfc3339()),
        Some("2026-09-03T06:52:00-07:00".into())
    );

    let agents = model::fold_with(live, f.subs(), SystemTime::now());
    assert_eq!(agents[0].key, format!("cursor:{id}"));
    assert_eq!(agents[0].state, State::Waiting);
    assert_eq!(f.label(Kind::Cursor, &file), "cursor hi");

    append(
        &file,
        r#"{"role":"assistant","message":{"content":[{"type":"tool_use","name":"Shell","input":{"command":"ls"}}]}}"#,
    );
    f.poll().unwrap();
    assert_eq!(f.live()[0].session.last.role, "assistant");
    assert!(f.live()[0].session.last.tool_calls);
}

/// OpenCode: sessions come from a temp SQLite database. The top session is
/// claimed by a fake `opencode` process in its directory; its child
/// session rides the subagent walk and is named by title. Appending a
/// message row is picked up by the next poll.
#[test]
fn poll_reads_opencode_database_sessions() {
    let root = tempfile::tempdir().unwrap();
    let db_path = root.path().join("opencode.db");
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let db = rusqlite::Connection::open(&db_path).unwrap();
    db.execute_batch(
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
    let sess = |id: &str, parent: Option<&str>, title: &str, created: i64| {
        db.execute(
            "INSERT INTO session_v2 VALUES (?1,?2,'/app/oc',?3,?4,?4,NULL)",
            rusqlite::params![id, parent, title, created],
        )
        .unwrap();
    };
    sess("ses_top", None, "OC top", now - 60_000);
    sess("ses_child", Some("ses_top"), "OC child work", now - 30_000);
    sess("ses_old", None, "OC earlier", now - 3_600_000);
    drop(db);
    // Messages need their own connection lifetime below via a reopen.
    let db = rusqlite::Connection::open(&db_path).unwrap();
    db.execute(
        "INSERT INTO session_message VALUES ('msg_u1','ses_top','user',1,?1,?1,'{\"text\":\"oc hi\"}')",
        [now - 50_000],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_message VALUES ('msg_a1','ses_top','assistant',2,?1,?1,'{\"model\":{\"id\":\"oc-m\"},\"tokens\":{\"input\":6,\"output\":5}}')",
        [now - 40_000],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_part VALUES ('msg_a1','ses_top',0,'text',NULL,?1,?1,'{\"type\":\"text\",\"text\":\"oc hello\"}')",
        [now - 40_000],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_part VALUES ('msg_a1','ses_top',1,'tool',NULL,?1,?1,'{\"type\":\"tool\",\"tool\":\"bash\",\"state\":{\"status\":\"completed\"}}')",
        [now - 39_999],
    )
    .unwrap();
    db.execute(
        "INSERT INTO session_message VALUES ('msg_c1','ses_child','user',1,?1,?1,'{\"text\":\"child hi\"}')",
        [now - 20_000],
    )
    .unwrap();
    drop(db);

    let proc = root.path().join("proc");
    fake_proc(&proc, 777, &["opencode"], "/app/oc");
    let mut f = Feed::new(vec![Box::new(OpenCode::new(&db_path, &proc))]);
    f.poll().unwrap();

    let live = f.live();
    assert_eq!(live.len(), 1);
    let top = &live[0];
    assert_eq!(top.kind, Kind::OpenCode);
    assert_eq!(top.pid, 777);
    assert_eq!(top.cwd, "/app/oc");
    assert_eq!(top.path, "ses_top");
    assert_eq!(top.session.id, "ses_top");
    assert_eq!(top.session.title, "OC top");
    assert_eq!(top.session.model_tokens["oc-m"], 11);
    let texts: Vec<&str> = top
        .session
        .records
        .iter()
        .map(|r| r.text.as_str())
        .collect();
    assert_eq!(texts, ["oc hi", "oc hello"]);
    assert!(top.session.last.tool_calls);

    let subs = f.subs();
    assert_eq!(subs.len(), 1);
    assert_eq!(subs["ses_child"].parent_session, "ses_top");

    let agents = model::fold_with(live, subs, SystemTime::now());
    assert_eq!(agents[0].key, "opencode:ses_top");
    assert_eq!(agents[0].kind, Kind::OpenCode);
    assert_eq!(agents[0].subs.len(), 1);
    assert_eq!(agents[0].subs[0].name, "OC child work");

    // Earlier sessions in the directory, labelled by title.
    let earlier = f.earlier(Kind::OpenCode, "/app/oc", "ses_top");
    assert_eq!(earlier.len(), 1);
    assert_eq!(earlier[0].path, "ses_old");
    assert_eq!(f.label(Kind::OpenCode, Path::new("ses_top")), "OC top");

    // A new message row appears on the next poll.
    let db = rusqlite::Connection::open(&db_path).unwrap();
    db.execute(
        "INSERT INTO session_message VALUES ('msg_u2','ses_top','user',3,?1,?1,'{\"text\":\"again\"}')",
        [now + 5_000],
    )
    .unwrap();
    db.execute(
        "UPDATE session_v2 SET time_updated=?1 WHERE id='ses_top'",
        [now + 6_000],
    )
    .unwrap();
    drop(db);
    std::thread::sleep(Duration::from_millis(5));
    f.poll().unwrap();
    assert_eq!(f.live()[0].session.records.len(), 3);
    assert_eq!(f.live()[0].session.last.role, "user");
}
