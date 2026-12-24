# Conventions

## General

- Every package has a doc comment; keep it accurate. It is the cheapest context for the next reader.
- Folding and state logic stays pure. I/O lives at the `feed`, `sessions` and `discover` edges.
- Tests are colocated as `*_test.go`.
- Read-only sources: no write calls against transcripts or omp state.

## Go

- Poll errors reach the TUI status line (`errLine` in `internal/tui`). Do not swallow them in `feed`.

## Checks

- `go vet ./...` and `go test ./internal/<pkg>/...` for touched packages.
- Build, run and check through `justfile` (`just build`, `just run`, `just check`). No other scripts, Makefile or lint config exist. Do not invent them.
