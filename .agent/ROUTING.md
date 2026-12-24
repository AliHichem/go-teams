# Routing

ARCHITECTURE | .agent/ARCHITECTURE.md (modules, data flow, archive)
CONVENTIONS | .agent/CONVENTIONS.md (style, checks)
ENTRY | src/main.rs (flags, -print snapshot, launch tui::run)
BUILD | justfile (build, run, check -> target/release/go-teams)
DISCOVERY | src/discover.rs (process scan, terminal map, --restore argv fallback) ; polling in src/feed.rs
SOURCES | .agent/context/SOURCES.md (process scan, transcripts, peers registry, dead ends) ; only when editing src/discover.rs, src/feed.rs, src/sessions.rs or peers code
MIGRATION | .agent/context/MIGRATION-PEERS.md (decisions, steps) ; only when replacing the process scan with the peers registry
MODEL | src/model.rs (fold: agent keys, names)
STATE | src/status.rs (working / waiting / idle)
LANES | src/board.rs
TUI | src/tui/mod.rs package doc (state, keys, poll loop, run) ; then src/tui/view.rs for layout and drawing
TEXT | src/tui/text.rs (clip, one_line, preview, stamp, wrap, fnv1a)
AVATARS | src/tui/avatars/README.md ; placement in src/tui/avatar.rs
KITTY | src/tui/kitty.rs (env detection, runtime Kitty query, upload, placement, cleanup)
DECISIONS | .agent/context/RUST.md (stack, layout parity, Kitty placement, fallbacks, colour policy)
TESTS | src/**/*.rs `#[cfg(test)]` modules: tail, status, discover, board, text, kitty, tui
ARCHIVE | archive/go/ (original Go module: cmd/, internal/, go.mod, go.sum; not built by default)
NOTES | README.md is a title only; nothing to route
