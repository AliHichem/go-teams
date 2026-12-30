//! Notifications end to end: a fake `/proc` omp session driven through
//! `App::refresh` with a logging fake `notify-send` first on `PATH`.
//! Covers: quiet first poll, entering waiting staying quiet, and the
//! process exiting firing done.

use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::time::{Duration, Instant};

use go_teams::feed::Feed;
use go_teams::sources::Omp;
use go_teams::tui::App;

fn write(path: &Path, lines: &[String]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut f = fs::File::create(path).unwrap();
    for l in lines {
        writeln!(f, "{l}").unwrap();
    }
}

fn append(path: &Path, line: &str) {
    std::thread::sleep(Duration::from_millis(5));
    let mut f = fs::OpenOptions::new().append(true).open(path).unwrap();
    writeln!(f, "{line}").unwrap();
}

fn wait_log(log: &Path, needle: &str) {
    let start = Instant::now();
    loop {
        let text = fs::read_to_string(log).unwrap_or_default();
        if text.contains(needle) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "no notification containing {needle:?}; log so far: {text:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn done_notifies_waiting_stays_quiet() {
    let root = tempfile::tempdir().unwrap();
    let base = root.path();
    let cwd = "/app/x";

    // Fake notify-send that appends its argv (one per line, --- between
    // calls) to a log file.
    let log = base.join("notify.log");
    let bin = base.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let script = bin.join("notify-send");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{}'\necho --- >> '{}'\n",
            log.display(),
            log.display()
        ),
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let old_path = std::env::var("PATH").unwrap_or_default();
    std::env::set_var("PATH", format!("{}:{old_path}", bin.display()));

    // One omp process whose transcript starts with a user turn (working).
    let transcript = base.join("sess1.jsonl");
    let user = r#"{"type":"message","message":{"role":"user","content":"hi","timestamp":"2026-12-24T00:01:00Z"}}"#;
    let answer = r#"{"type":"message","message":{"role":"assistant","model":"m1","content":[{"type":"text","text":"all done, your call"}],"timestamp":"2026-12-24T00:02:00Z"}}"#;
    write(
        &transcript,
        &[
            format!(
                r#"{{"type":"session","id":"s1","cwd":"{cwd}","timestamp":"2026-12-24T00:00:00Z"}}"#
            ),
            user.into(),
        ],
    );
    let proc = base.join("proc");
    let pid_dir = proc.join("237760");
    fs::create_dir_all(&pid_dir).unwrap();
    fs::write(
        pid_dir.join("cmdline"),
        format!("omp\0--restore\0{}\0", transcript.display()),
    )
    .unwrap();
    symlink(cwd, pid_dir.join("cwd")).unwrap();

    let feed = Feed::new(vec![Box::new(Omp::new(&proc, "", base))]);
    let mut app = App::new(feed, true);

    // First poll is the baseline: working, and nothing fires.
    app.refresh();
    std::thread::sleep(Duration::from_millis(100));
    assert!(!log.exists(), "first poll must stay quiet");

    // Assistant answer with no tool calls -> waiting: stays quiet.
    // (Notifications fire on done only.)
    append(&transcript, answer);
    app.refresh();
    app.refresh();
    std::thread::sleep(Duration::from_millis(100));
    assert!(!log.exists(), "waiting must stay quiet");

    // Process exits -> done: fires once, with the icon argument.
    fs::remove_dir_all(&pid_dir).unwrap();
    app.refresh();
    wait_log(&log, "--icon=go-teams");
    wait_log(&log, "is done");
    let text = fs::read_to_string(&log).unwrap();
    assert_eq!(text.matches("is done").count(), 1, "log: {text}");
    assert!(!text.contains("is waiting"), "log: {text}");
}
