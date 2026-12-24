# Architecture (Go)

Single-process terminal UI. Bubble Tea runs the event loop. `feed` polls the inputs; one poll is in flight at a time.

## Packages

- **`cmd/go-teams`** flags (`-worklog`, `-sessions`, `-tail`, `-print`), snapshot printer, entry to `tui.Run`.
- **`internal/worklog`** work-log JSONL reader. Deprecated input.
- **`internal/sessions`** transcript JSONL reader: `NewReader`, `Next`, `Load`, `Discover`. Keeps `message` and `custom_message` records only.
- **`internal/tail`** follows appended lines once each; reports truncation via `Restarted`.
- **`internal/feed`** polls the work log and every transcript under the sessions root. One poll in flight at a time.
- **`internal/model`** folds events into `Task`; `Roster` fixes agents and worktree dirs; attaches each owner's transcript.
- **`internal/status`** derives an agent's live state from its newest transcript.
- **`internal/board`** groups tasks into kanban lanes.
- **`internal/tui`** views (board default, list on Tab), panes, chat bubbles, avatars, colours.

## Data flow

```
worklog.jsonl ──► worklog ──► feed ──► model.Build ──► board ──► tui
transcripts/* ──► sessions ─┘           (owner, transcript)   status ─┘
```

Target flow: peers registry replaces the work log as the source of cards. See `.agent/context/MIGRATION-PEERS.md`.
