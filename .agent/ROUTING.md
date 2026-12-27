# Routing

ARCHITECTURE | .agent/ARCHITECTURE.md (modules, data flow, archive)
CONVENTIONS | .agent/CONVENTIONS.md (style, checks)
ENTRY | src/main.rs (flags, -print snapshot, launch tui::run)
BUILD | justfile (build, run, check, rebase, integrate -> target/release/go-teams) ; scripts/git/integrate-worktrees.sh (worktree merge + rebase)
SKILLS | .agent/skills/ (discovered via .omp/skills symlink) ; integrate/SKILL.md (master-only worktree integration)
DISCOVERY | src/discover.rs (process scan, terminal map, --restore argv fallback) ; polling in src/feed.rs
CHECKOUT | src/checkout.rs (git checkout of an agent's cwd: master vs linked worktree, read from .git)
SOURCES | .agent/context/SOURCES.md (process scan, transcripts, peers registry, dead ends) ; only when editing src/discover.rs, src/feed.rs, src/sessions.rs or peers code
MIGRATION | .agent/context/MIGRATION-PEERS.md (decisions, steps) ; only when replacing the process scan with the peers registry
MODEL | src/model.rs (fold: agent keys, names)
STATE | src/status.rs (working / waiting / idle)
TUI | src/tui/mod.rs package doc (state, keys, poll loop, run) ; then src/tui/view.rs for layout, agent cards, chat and details
TEXT | src/tui/text.rs (clip, one_line, preview, stamp, wrap, fnv1a)
AVATARS | src/tui/avatar.rs (procedural generator, placement, half blocks)
KITTY | src/tui/kitty.rs (env detection, runtime Kitty query, upload, placement, cleanup)
DECISIONS | .agent/context/RUST.md (stack, layout parity, Kitty placement, fallbacks, colour policy)
TESTS | src/**/*.rs `#[cfg(test)]` modules: tail, status, discover, text, kitty, tui
ARCHIVE | archive/go/ (original Go module: cmd/, internal/, go.mod, go.sum; not built by default)
NOTES | README.md (usage, flags, keys, env, data sources, troubleshooting)
