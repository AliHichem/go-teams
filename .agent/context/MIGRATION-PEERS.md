# Migration: work log to live omp sessions

Goal: the TUI shows every running omp session instead of tasks derived from the work log. Read-only throughout. Source details: `.agent/context/SOURCES.md`.

## Open decisions (resolve before coding)
1. **Discovery.** Either shell out to an omp command that prints the peers JSON (confirm one exists), or reconstruct it from `~/.omp/debug/*.ready` plus PID liveness plus a transcript lookup. The second lacks `sessionFile` and needs the cwd-slug mapping. Prefer the first if available.
2. **Lanes.** Derive kanban lanes from `status` working/waiting/idle, not task state.
3. **Identity.** Session ID is the key. Display name is `title`, falling back to the base of `cwd`.

## Steps
1. Add a peers reader and call it on each feed poll. Sessions appearing or exiting must show without a restart.
2. Replace `model.Build` with a session fold. Attach each session's transcript via `sessions.Reader` on `sessionFile`.
3. Delete `internal/worklog`, `model.Task`, `Roster`, `DirOf`, `Newest` and `pick`, along with their tests.
4. Remove the `-worklog` flag and `WORKLOG_FILE`. Update `-print` to render sessions.
5. Update `board` lanes and `tui` panes: task pane becomes session details.
6. Update `.agent/ARCHITECTURE.md` and `.agent/ROUTING.md` once the packages change.

## Done when
- `go vet ./...` and `go test ./...` pass.
- `go run ./cmd/go-teams -print` lists the sessions from `agent://peers?all&json`.
