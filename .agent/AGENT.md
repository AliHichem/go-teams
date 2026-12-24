# go-teams

Read-only Go terminal UI (Bubble Tea v2, lipgloss) showing agent team state. Module `go-teams`, Go 1.26.

**Context**: `.agent/ROUTING.md` maps architecture, conventions, data sources and migration. Start there and load only the rows your task matches.

**Status**: the shared work-log input is deprecated. Target input is every running omp session, from the peers registry. Plan: `.agent/context/MIGRATION-PEERS.md`.

**Workflow**

- Before completing: `go vet ./...` and `go test ./internal/<pkg>/...` for each touched package.
- Snapshot check without the TUI: `go run ./cmd/go-teams -print`.

**Rules**

- Scope: repo root only.
- Read-only: never write to the work log, transcripts, or omp state.
- No commits unless the task asks for one.
- Comments: keep them accurate when the code they describe changes.
- Clean cutover when replacing code: migrate every caller, delete obsolete code, flags and docs. No shims.
