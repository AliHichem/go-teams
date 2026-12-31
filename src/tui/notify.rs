//! Linux desktop notifications when an agent finishes, sent with
//! `notify-send` (libnotify). Opt-in: the caller decides whether they fire
//! at all. A missing `notify-send` is silently ignored, and spawning it
//! never blocks the caller.

use std::collections::HashSet;
use std::process::{Command, Stdio};

use crate::model::Agent;

/// One desktop notification to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: String,
}

/// Notifications for the change from `prev` to `next` agents, matched by
/// [`Agent::key`]: an agent known before that is now gone (done). Nothing
/// else notifies — in particular not an agent starting to wait, and not
/// agents that appear for the first time, so the first poll after launch
/// stays quiet.
pub fn transitions(prev: &[Agent], next: &[Agent]) -> Vec<Notice> {
    let next_keys: HashSet<&str> = next.iter().map(|a| a.key.as_str()).collect();
    prev.iter()
        .filter(|ag| !next_keys.contains(ag.key.as_str()))
        .map(|ag| Notice {
            title: format!("{} is done", label(ag)),
            body: ag.cwd.clone(),
        })
        .collect()
}

fn label(ag: &Agent) -> String {
    if ag.name.is_empty() {
        ag.key.clone()
    } else {
        ag.name.clone()
    }
}

/// The `notify-send --icon` value for a binary in `bin_dir`: the installed
/// PNG icon (`<prefix>/share/icons/hicolor/512x512/apps/go-teams.png`, next
/// to the prefix's `bin/`) when it exists — some notification daemons will
/// not render an SVG `image-path`, but PNG is universal — else the
/// installed SVG, else the theme name `go-teams`, which the installer's
/// icon satisfies when the binary runs from `target/`.
fn icon_for(bin_dir: &std::path::Path) -> String {
    for rel in [
        "../share/icons/hicolor/512x512/apps/go-teams.png",
        "../share/icons/hicolor/scalable/apps/go-teams.svg",
    ] {
        let installed = bin_dir.join(rel);
        if installed.exists() {
            return installed.to_string_lossy().into_owned();
        }
    }
    "go-teams".to_string()
}

/// Shows `notice` via `notify-send`, without waiting for it to exit.
/// Any failure (no binary, no notification daemon) is ignored.
pub fn send(notice: &Notice) {
    #[cfg(target_os = "linux")]
    {
        let icon = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|d| icon_for(d)))
            .unwrap_or_else(|| "go-teams".to_string());
        let _ = Command::new("notify-send")
            .args([
                "--app-name=go-teams",
                &format!("--icon={icon}"),
                "--urgency=low",
                &notice.title,
                &notice.body,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = notice;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Kind;
    use crate::status::State;
    use crate::transcript::Session;

    fn agent(key: &str, name: &str, state: State) -> Agent {
        Agent {
            kind: Kind::Omp,
            key: key.into(),
            pid: 0,
            cwd: format!("/work/{name}"),
            name: name.into(),
            model: String::new(),
            state,
            session: Session::default(),
            subs: Vec::new(),
            checkout: None,
        }
    }

    #[test]
    fn waiting_transition_stays_quiet() {
        let prev = vec![agent("omp:1", "proj", State::Working)];
        let next = vec![agent("omp:1", "proj", State::Waiting)];
        assert!(transitions(&prev, &next).is_empty());
        assert!(transitions(&next, &next).is_empty());
        // First seen already waiting: also quiet.
        assert!(transitions(&[], &next).is_empty());
    }

    #[test]
    fn disappeared_agent_is_done() {
        let prev = vec![agent("omp:1", "proj", State::Working)];
        let got = transitions(&prev, &[]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].title, "proj is done");
        assert_eq!(got[0].body, "/work/proj");
    }

    #[test]
    fn icon_prefers_installed_png_then_svg_then_theme_name() {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        assert_eq!(icon_for(&bin), "go-teams");
        let apps = root.path().join("share/icons/hicolor/scalable/apps");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::write(apps.join("go-teams.svg"), "<svg/>").unwrap();
        let got = icon_for(&bin);
        assert!(
            got.ends_with("share/icons/hicolor/scalable/apps/go-teams.svg"),
            "{got}"
        );
        let png_dir = root.path().join("share/icons/hicolor/512x512/apps");
        std::fs::create_dir_all(&png_dir).unwrap();
        std::fs::write(png_dir.join("go-teams.png"), "png").unwrap();
        let got = icon_for(&bin);
        assert!(
            got.ends_with("share/icons/hicolor/512x512/apps/go-teams.png"),
            "{got}"
        );
    }

    #[test]
    fn working_and_idle_transitions_stay_quiet() {
        let prev = vec![agent("omp:1", "proj", State::Working)];
        let next = vec![agent("omp:1", "proj", State::Idle)];
        assert!(transitions(&prev, &next).is_empty());
        assert!(transitions(&next, &next).is_empty());
    }
}
