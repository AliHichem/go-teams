//! Which git checkout a working directory is in. The master checkout has `.git`
//! as a directory; a linked worktree has a `.git` file naming
//! `<master>/.git/worktrees/<name>`. Read-only: stats and one small file read.

use std::ffi::OsStr;
use std::fs;
use std::path::Path;

/// The checkout holding a working directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    /// Root of the worktree that holds the directory.
    pub top: String,
    /// Root of the master checkout that owns the worktree; equal to `top` for the master itself.
    pub main: String,
}

impl Checkout {
    pub fn is_master(&self) -> bool {
        self.top == self.main
    }
}

/// The checkout holding `cwd`: the nearest ancestor-or-self with a `.git`.
/// None when `cwd` is outside a git checkout or its `.git` file is broken.
pub fn of(cwd: &Path) -> Option<Checkout> {
    for dir in cwd.ancestors() {
        let dot = dir.join(".git");
        let Ok(meta) = fs::metadata(&dot) else {
            continue;
        };
        let top = dir.to_string_lossy().into_owned();
        if meta.is_dir() {
            return Some(Checkout {
                main: top.clone(),
                top,
            });
        }
        let raw = fs::read_to_string(&dot).ok()?;
        let target = raw.trim_end().strip_prefix("gitdir:")?.trim();
        // Git may write the path relative to the worktree; canonical so it
        // compares equal to the master's own root.
        let gitdir = fs::canonicalize(dir.join(target)).ok()?;
        let linked = gitdir.parent().and_then(Path::file_name) == Some(OsStr::new("worktrees"));
        let main = if linked {
            // <master>/.git/worktrees/<name>
            gitdir.ancestors().nth(3)?.to_string_lossy().into_owned()
        } else {
            // A submodule or other gitdir layout: the directory is its own checkout.
            top.clone()
        };
        return Some(Checkout { top, main });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn master_and_linked_worktree_share_a_main() {
        let root = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(root.path()).unwrap();
        let master = root.join("repo");
        fs::create_dir_all(master.join(".git/worktrees/jon")).unwrap();
        fs::create_dir_all(master.join("sub")).unwrap();
        let wt = root.join("ai/jon");
        fs::create_dir_all(wt.join("src")).unwrap();
        fs::write(
            wt.join(".git"),
            format!("gitdir: {}\n", master.join(".git/worktrees/jon").display()),
        )
        .unwrap();

        let m = of(&master.join("sub")).unwrap();
        assert_eq!(m.top, master.to_string_lossy());
        assert!(m.is_master());

        let w = of(&wt.join("src")).unwrap();
        assert_eq!(w.top, wt.to_string_lossy());
        assert_eq!(w.main, master.to_string_lossy());
        assert!(!w.is_master());
    }

    #[test]
    fn relative_gitdir_resolves_from_the_worktree() {
        let root = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(root.path()).unwrap();
        fs::create_dir_all(root.join("repo/.git/worktrees/lili")).unwrap();
        let wt = root.join("repo-lili");
        fs::create_dir_all(&wt).unwrap();
        fs::write(wt.join(".git"), "gitdir: ../repo/.git/worktrees/lili\n").unwrap();

        let w = of(&wt).unwrap();
        assert_eq!(w.main, root.join("repo").to_string_lossy());
    }

    #[test]
    fn broken_gitdir_is_not_a_checkout() {
        let root = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(root.path()).unwrap();
        let wt = root.join("wt");
        fs::create_dir_all(&wt).unwrap();
        fs::write(wt.join(".git"), "gitdir: /nonexistent/.git/worktrees/x\n").unwrap();
        assert_eq!(of(&wt), None);
    }
}
