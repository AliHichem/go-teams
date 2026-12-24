# Routing

ARCHITECTURE | .agent/ARCHITECTURE.md (packages, data flow)
CONVENTIONS | .agent/CONVENTIONS.md (Go style, checks)
ENTRY | cmd/go-teams/main.go (flags, -print mode)
BUILD | justfile (Go: build, run, check -> bin/go-teams; Rust: rs-build, rs-run, rs-check -> rust/target/release/go-teams)
DISCOVERY | internal/discover/discover.go (process scan, terminal map, --restore argv fallback) ; polling in internal/feed/feed.go
SOURCES | .agent/context/SOURCES.md (process scan, transcripts, peers registry, dead ends) ; only when editing internal/discover, internal/feed, internal/sessions or peers code
MIGRATION | .agent/context/MIGRATION-PEERS.md (decisions, steps) ; only when replacing the process scan with the peers registry
MODEL | internal/model/model.go (Fold: agent keys, names)
STATE | internal/status/status.go (working / waiting / idle)
TUI | internal/tui/tui.go package doc (layout, keys) ; then the function you edit
LANES | internal/board/board.go
AVATARS | internal/tui/avatars/README.md
RUST-CORE | rust/src/{discover,tail,sessions,feed}.rs (Go port of the data core) ; only when editing the Rust port's data layer
RUST-MODEL | rust/src/{model,status,board}.rs (Fold, state, lanes) ; only when editing the Rust port's model
RUST-TUI | rust/src/tui/mod.rs package doc (state, keys, poll loop, run) ; then rust/src/tui/view.rs for layout and drawing
RUST-AVATARS | rust/src/tui/{avatar,kitty}.rs (pictures, Kitty protocol, half-block fallback) ; artwork in rust/src/tui/avatars/
RUST-TEXT | rust/src/tui/text.rs (clip, one_line, preview, stamp, wrap, fnv1a)
RUST-ENTRY | rust/src/main.rs (flags, -print snapshot, launch tui::run)
RUST-DECISIONS | .agent/context/RUST-PORT.md (stack, Kitty placement, fallback, colour policy)
RUST-TESTS | rust/src/**/*.rs `#[cfg(test)]` modules: tail, status, discover, board, text, kitty, tui
NOTES | README.md is a title only; nothing to route
