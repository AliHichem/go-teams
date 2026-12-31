# Routing

ARCHITECTURE | .agent/ARCHITECTURE.md (modules, data flow)
CONVENTIONS | .agent/CONVENTIONS.md (style, checks)
ENTRY | src/main.rs (flags, -print snapshot, launch tui::run)
BUILD | justfile (build, run, test, install, uninstall, dist -> target/release/go-teams, dist/*.tar.gz incl. CHANGELOG.md) ; install.sh (end-user install/uninstall to $PREFIX/bin, default ~/.local/bin) ; scripts/git/integrate-worktrees.sh (worktree merge + rebase) ; CHANGELOG.md (Keep-a-Changelog history, tags v0.1.0–v1.0.0 at release boundaries; bump Cargo.toml [package].version with it)
SKILLS | .agent/skills/ (discovered via .omp/skills symlink) ; integrate/SKILL.md (master-only worktree integration)
DISCOVERY | src/sources/omp.rs (process scan, terminal map, --restore argv fallback) ; polling in src/feed.rs
SOURCE SEAM | src/source.rs (Kind, Source trait: scan/reader/earlier/subagents) ; normalized types in src/transcript.rs ; one impl per agent under src/sources/
CHECKOUT | src/checkout.rs (git checkout of an agent's cwd: master vs linked worktree, read from .git)
SOURCES | .agent/context/SOURCES.md (process scan, transcripts, peers registry, dead ends) ; only when editing src/sources/omp.rs, src/sources/claude.rs, src/sources/gemini.rs, src/sources/codex.rs, src/sources/cursor.rs, src/sources/opencode.rs, src/feed.rs, src/source.rs, src/transcript.rs or peers code
MIGRATION | .agent/context/MIGRATION-PEERS.md (decisions, steps) ; only when replacing the process scan with the peers registry
MODEL | src/model.rs (fold: agent keys, names)
STATE | src/status.rs (working / waiting / idle)
TUI | src/tui/mod.rs package doc (state, keys, poll loop, run) ; then src/tui/view.rs for layout, agent cards, chat and details
NOTIFY | src/tui/notify.rs (done detection, `notify-send` sender)
KANBAN | src/tui/kanban.rs (ticket model: statuses, project grouping, dedupe, caps) ; board rendering in src/tui/view.rs `kanban_pane`, tombstones/ticket rebuild in src/tui/mod.rs `note_gone`/`rebuild_tickets` ; CACHE | src/tui/cache.rs (persisted closed tombstones: `default_path`/`load`/`store`, wire-in `App::load_cache`/`save_cache`)
ICON | assets/go-teams.svg + assets/go-teams.png + assets/go-teams.desktop (installed by install.sh to share/icons + share/applications; notification --icon prefers the PNG)
TEXT | src/tui/text.rs (clip, one_line, preview, stamp, wrap, fnv1a)
AVATARS | src/tui/avatar.rs (procedural generator, placement, half blocks)
ICONS | src/tui/icon.rs (vendor marks rasterized from SVG paths: Claude starburst, omp M, Codex knot, Cursor cube; placement before agent names)
KITTY | src/tui/kitty.rs (env detection, runtime Kitty query, upload, placement, cleanup)
DECISIONS | .agent/context/RUST.md (stack, layout parity, Kitty placement, fallbacks, colour policy)
TESTS | src/**/*.rs `#[cfg(test)]` modules: tail, status, sources/omp, text, kitty, tui ; integration: tests/feed.rs (fake /proc + tempdir transcripts through Feed::poll → model::fold)
NOTES | README.md (usage, flags, keys, env, data sources, troubleshooting)
