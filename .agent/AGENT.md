# go-teams

Read-only terminal UI showing agent team state: Go with Bubble Tea v2 and lipgloss, plus a Rust port in `rust/` with ratatui. Module `go-teams`, Go 1.26.

**Context**: `.agent/ROUTING.md` maps architecture, conventions, data sources and migration. Start there and load only the rows your task matches.

**Status**: the shared work-log input is deprecated. Target input is every running omp session, from the peers registry. Plan: `.agent/context/MIGRATION-PEERS.md`.

**Workflow**

- Before completing: `go vet ./...` and `go test ./internal/<pkg>/...` for each touched package.
- Rust: `just rs-check`, `just rs-build`, `just rs-run` (or `cargo test`, `cargo build --release`, `cargo run -- -print` in `rust/`).
- Snapshot check without the TUI: `go run ./cmd/go-teams -print`.

**Rules**

- Scope: repo root only.
- Read-only: never write to the work log, transcripts, or omp state.
- No commits unless the task asks for one.
- Comments: keep them accurate when the code they describe changes.
- Clean cutover when replacing code: migrate every caller, delete obsolete code, flags and docs. No shims.

**Context maintenance**

- A decision that changes architecture, data sources, packages, flags, lanes or the state model updates the affected `.agent/` files in the same change:
  - `ARCHITECTURE.md`: packages and data flow.
  - `ROUTING.md`: rows for moved, new or deleted files.
  - `CONVENTIONS.md`: new or changed conventions.
  - `context/*.md`: resolve or record open decisions, and tick completed migration steps.
- Record the decision and the rejected alternatives in the matching `context/` file, not in chat or code comments.
- Keep each file to facts a fresh agent needs. Delete what the change made obsolete.
- A context file that contradicts the code is a bug: fix the file in the same change.
