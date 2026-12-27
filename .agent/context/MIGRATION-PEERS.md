# Migration: work log to live omp sessions

Goal: the TUI shows every running omp session instead of tasks derived from the work log. Read-only throughout. Source details: `.agent/context/SOURCES.md`.

## Decisions
1. **Discovery (decided: interim process scan).** Each poll lists live `omp` processes from `/proc/<pid>/cmdline` and `/proc/<pid>/cwd`. The transcript path comes from the `--restore <path>` argument. A bare `omp` with no path is shown as unattributed (PID and cwd only); never guess its transcript. Readers are keyed by transcript path and rescanned each poll, so a reused PID shows its current argv; no start-time check. Session state comes from the transcript (`src/status.rs` (`status::classify`)), not the peers `status` field, which is always `running`. Permanent source: a peers registry CLI once omp ships one. Status: blocked; `agent://peers?all&json` resolves only inside the omp runtime, and `omp peers` is not a command in omp v19.8.12. Rejected: `~/.omp/debug/*.ready` (PID and `startedAt` only, no `sessionFile`), `agent.db` (no registry), `terminal-sessions/` (stale, not a liveness signal).
2. **Lanes (done, later removed).** Kanban lanes came from `status` working/waiting/idle, not task state; the board view now uses a flat selectable agent list.
3. **Identity (done).** Session ID is the key, prefixed by source kind (`omp:<id>`); `<kind>:pid:<n>` when there is no transcript. Display name is the short label from `cwd` (base, then parent/base, then base plus key prefix on collision); the transcript `title` is no longer shown on cards.

## Steps
1. Done: the omp source's `scan` runs on each feed poll; `feed::live()` returns each process with its transcript read via `transcript::Reader`. Sessions appearing or exiting show without a restart (`TestLiveSessionsAppearAndExitBetweenPolls`). Replace the scan with the peers registry when omp exposes it.
2. Done: `model::fold` replaces `model::Build`. Transcripts attach through the `--restore` path, not `sessionFile`, because the scan has no `sessionFile`.
3. Done: `internal/worklog` (Go archive), `model.Task`, `Roster`, `DirOf`, `Newest`, `pick` and their tests removed.
4. Done: `-worklog` flag and `WORKLOG_FILE` removed; `-print` lists sessions.
5. Done: board lanes from state (later removed in favour of a flat agent list); task pane replaced by session details.
6. Done: `.agent/ARCHITECTURE.md`, `.agent/ROUTING.md` and the avatars README updated.

## Done when
- `just test` (`cargo test`) and `just build` pass.
- `just run -print` lists the sessions found by the process scan.
- The archived Go module in `archive/go/` still builds and passes `go test ./...` if it is kept in sync.
