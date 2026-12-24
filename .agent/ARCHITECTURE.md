# Architecture (Go)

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
- **`internal/tui`** views (board default, list on Tab), panes, chat bubbles, avatars, colours. Pictures use the Kitty graphics protocol when the host is kitty or Ghostty (TERM, TERM_PROGRAM, LC_TERMINAL, or KITTY_WINDOW_ID / GHOSTTY_RESOURCES_DIR), otherwise Bubble Tea's auto-detection. `GO_TEAMS_IMAGES=kitty` forces Kitty as a last resort.

## Data flow

```
/proc/<pid>/{cmdline,cwd} --► discover --► feed --► model.Fold --► board --► tui
transcript (terminal map, else --restore path) --► sessions --► feed
last turn --► status.Classify --► model.Fold
```

Target: `agent://peers?all&json` replaces the process scan once omp exposes it outside its runtime. See `.agent/context/MIGRATION-PEERS.md`.
