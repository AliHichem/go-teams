# Architecture

Single-process Rust terminal UI. Ratatui/crossterm runs the event loop in `src/tui/mod.rs`. `feed` polls the inputs every 500 ms; one poll is in flight at a time.

## Modules (`src/`)

- **`main.rs`** flags (`-print`, `-tail N`), snapshot printer, entry to `tui::run`.
- **`discover.rs`** process scan of `/proc`: omp sessions with cwd and their transcript path, from omp's terminal map (`~/.omp/agent/terminal-sessions`), else the `--restore` argv path.
- **`subagents.rs`** lists a session's subagent transcripts (`<parent-session-stem>/<Name>.jsonl` beside the parent file, `changes.jsonl` excluded); the header's `parentSession` is what `model::tree` links on.
- **`sessions.rs`** transcript JSONL reader: `Reader::read_new`, `restarted`, `load`. Keeps `message` and `custom_message` records only. `earlier` lists the worktree's other transcripts from `sessions/<slug>/` file names (no file reads).
- **`tail.rs`** follows appended lines once each; reports truncation via `restarted`.
- **`feed.rs`** each `poll` rescans processes and reads new transcript lines; `live()` returns the sessions. It owns the transcript records in an `Rc<Vec<Record>>`: it clears the previous poll's sessions before reading, so appends happen in place. It also walks subagent transcripts under each live session (same `Reader` cache; unchanged files skipped by mtime) and exposes them via `subs()`.
- **`checkout.rs`** git checkout of a cwd: the worktree root and its master checkout, read from `.git` (directory for the master, file for a linked worktree). Read-only.
- **`model.rs`** `fold` turns live sessions into `Agent`s: keyed by session ID or `pid:<n>`, named by a short label from cwd (`assign_names`), with their checkout.
- **`status.rs`** classifies an agent's state (working / waiting / idle) from its newest transcript turn.
- **`tui/mod.rs`** `App` state (including pane `Focus` and scroll offsets), key handling, 500 ms poll loop, `run`. One view only; Tab cycles pane focus.
- **`tui/view.rs`** the board view: no top bar; the agents pane (40% of the width, cap 96) title row (`AGENTS [n]`, orange), selectable agent cards (selected card's title in green; state badge then short model after it; each agent's subagents as a subtree under its card, with the subagent's model after its name), one session pane above the chat: earlier-sessions selector and session details in its top band, the conversation below them, chat bubbles, and a bottom row holding the STATS pane (per-model usage shares) beside the borderless TIMELINE.
- **`tui/text.rs`** clipping, one-line collapsing, previews, timestamps, word wrap, FNV-1a.
- **`tui/avatar.rs`** procedurally generated avatars (seeded critter faces, no image files), rounded corners, cell placement, half-block fallback.
- **`tui/kitty.rs`** Kitty detection and graphics protocol: environment check (`TERM`, `TERM_PROGRAM`, `LC_TERMINAL`, `KITTY_WINDOW_ID`, `GHOSTTY_RESOURCES_DIR`, `GO_TEAMS_IMAGES=kitty`, tmux/screen handling), then a runtime Kitty graphics query when the environment names neither kitty nor Ghostty; one raw RGBA upload per picture (`a=t,f=32`), direct placement (`a=p`) after each draw, per-ID cleanup on exit.

Avatars use the Kitty graphics protocol when the environment names kitty or Ghostty, or when the terminal answers the runtime Kitty query OK; otherwise they fall back to half blocks. `GO_TEAMS_IMAGES=kitty` forces Kitty as a last resort.

## Data flow

```
/proc/<pid>/{cmdline,cwd} --► discover --► feed --► model::fold --► board --► tui
transcript (terminal map, else --restore path) --► sessions --► feed
last turn --► status::classify --► model::fold
```

## Archived Go implementation (`archive/go/`)

The original Go module (module `go-teams`, Go 1.26, Bubble Tea v2 and lipgloss) is kept for reference under `archive/go/`: `cmd/go-teams/main.go` and `internal/{discover,sessions,tail,feed,model,status,board,tui}`. It is not built or checked by the default recipes. Decisions on the Rust stack, layout parity, Kitty placement and fallbacks: `.agent/context/RUST.md`.

Target: `agent://peers?all&json` replaces the process scan once omp exposes it outside its runtime. See `.agent/context/MIGRATION-PEERS.md`.
