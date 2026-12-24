# Architecture

Single-process terminal UI. Bubble Tea runs the event loop. `feed` polls the inputs; one poll is in flight at a time, scheduled from `Update`.

## Packages

- **`cmd/go-teams`** flags (`-print`, `-tail N`), snapshot printer, entry to `tui.Run`.
- **`internal/discover`** process scan of `/proc`: omp sessions with cwd and their transcript path, from omp's terminal map (`~/.omp/agent/terminal-sessions`), else the `--restore` argv path.
- **`internal/sessions`** transcript JSONL reader: `NewReader`, `Next`, `Restarted`, `Load`. Keeps `message` and `custom_message` records only.
- **`internal/tail`** follows appended lines once each; reports truncation via `Restarted`.
- **`internal/feed`** each `Poll` rescans processes and reads new transcript lines; `Live()` returns the sessions.
- **`internal/model`** `Fold` turns live sessions into `Agent`s: keyed by session ID or `pid:<n>`, named by title or cwd base.
- **`internal/status`** classifies an agent's state (working / waiting / idle) from its newest transcript turn.
- **`internal/board`** groups agents into state lanes.
- **`internal/tui`** views (board default, list on Tab), panes, chat bubbles, avatars, colours. Pictures use the Kitty graphics protocol when the host is kitty or Ghostty (TERM, TERM_PROGRAM, LC_TERMINAL, or KITTY_WINDOW_ID / GHOSTTY_RESOURCES_DIR), otherwise Bubble Tea's auto-detection (half-block fallback). `GO_TEAMS_IMAGES=kitty` forces Kitty as a last resort.

## Data flow

```
/proc/<pid>/{cmdline,cwd} --► discover --► feed --► model.Fold --► board --► tui
transcript (terminal map, else --restore path) --► sessions --► feed
last turn --► status.Classify --► model.Fold
```

## Rust port (`rust/`)
Crate `go-teams` next to the Go module: the data core, the `-print` snapshot, and the live TUI. Run `cargo test` and `cargo run -- -print` (or without `-print` for the TUI) in `rust/`.
- **Data core** `discover`, `tail`, `sessions`, `feed`, `model`, `status`, `board`: ported from the Go packages; `-print` matches Go byte for byte on the same process table. `feed` owns the transcript records in an `Rc<Vec<Record>>`: it clears the previous poll's sessions before reading, so appends happen in place.
- **`src/tui/mod.rs`** `App` state, key handling, 500ms poll loop, `run`. Same views and keys as Go.
- **`src/tui/view.rs`** board and list views, panes, kanban, chat bubbles, session details, drawn with ratatui.
- **`src/tui/text.rs`** clipping, one-line collapsing, previews, timestamps, word wrap, FNV-1a.
- **`src/tui/avatar.rs`** embedded DiceBear PNGs (same files as Go), rounded corners, cell placement, half-block fallback.
- **`src/tui/kitty.rs`** Kitty detection and graphics protocol: one raw RGBA upload per picture (`a=t,f=32`), direct placement (`a=p`) after each draw, per-ID cleanup on exit.
- **`src/main.rs`** flags (`-print`, `-tail N`), snapshot printer, entry to `tui::run`.
The rendered views match Go line for line on the same fixed data; see `.agent/context/RUST-PORT.md` for the decisions and rejected alternatives.

Target: `agent://peers?all&json` replaces the process scan once omp exposes it outside its runtime. See `.agent/context/MIGRATION-PEERS.md`.
