# Migration: work log to live omp sessions

Goal: the TUI shows every running omp session instead of tasks derived from the work log. Read-only throughout. Source details: `.agent/context/SOURCES.md`.

## Open decisions (resolve before coding)
1. **Discovery (decided: interim process scan).** Each poll lists live `omp` processes from `/proc/<pid>/cmdline` and `/proc/<pid>/cwd`. The transcript path comes from the `--restore <path>` argument. A bare `omp` with no path is shown as unattributed (PID and cwd only); never guess its transcript. Check PID reuse by matching the transcript's `Started` against the process start time. Session state comes from the transcript (`status.Classify`), not the peers `status` field, which is always `running`. Permanent source: `omp peers --json` once omp ships it. Status: blocked, not in omp v19.8.12. Rejected: `~/.omp/debug/*.ready` (PID and `startedAt` only, no `sessionFile`), `agent.db` (no registry), `terminal-sessions/` (stale, not a liveness signal).
2. **Lanes.** Derive kanban lanes from `status` working/waiting/idle, not task state.
3. **Identity.** Session ID is the key. Display name is `title`, falling back to the base of `cwd`.

## Steps
1. Add a discovery reader: process scan on each feed poll, one `sessions.Reader` per live PID that has a transcript path. Sessions appearing or exiting must show without a restart. Replace the scan with `omp peers --json --all` when it ships.
2. Replace `model.Build` with a session fold. Attach each session's transcript via `sessions.Reader` on `sessionFile`.
3. Delete `internal/worklog`, `model.Task`, `Roster`, `DirOf`, `Newest` and `pick`, along with their tests.
4. Remove the `-worklog` flag and `WORKLOG_FILE`. Update `-print` to render sessions.
5. Update `board` lanes and `tui` panes: task pane becomes session details.
6. Update `.agent/ARCHITECTURE.md` and `.agent/ROUTING.md` once the packages change.

## Done when
- `go vet ./...` and `go test ./...` pass.
- `go run ./cmd/go-teams -print` lists the sessions found by the process scan.
