# Conventions

## General

- Every package has a doc comment; keep it accurate. It is the cheapest context for the next reader.
- Folding and state logic stays pure. I/O lives at the `feed`, `sessions` and `discover` edges.
- Tests are colocated as `*_test.go`.
- Read-only sources: no write calls against transcripts or omp state.

## Go

- Poll errors reach the TUI status line (`errLine` in `internal/tui`). Do not swallow them in `feed`.

## Rust

- Layout mirrors Go under `rust/src/`: data core at the crate root, the UI in `tui/{mod,view,text,avatar,kitty}.rs`.
- Views take `&App` and return the frame's `Vec<Placement>`; only `App::draw` updates the app's stored placements.
- Text helpers in `tui/text.rs` match lipgloss: word wrap at `width - padding`, `clip` by display columns, `one_line` truncation with `…`.
- Styles are gated by `colour_for` (`NO_COLOR`, `TERM=dumb`); tests force `Styles::new(true)`.
- Kitty escape output writes to stdout only when enabled; tests cover the pure escape builders and detection.

## Checks

- Go: `go vet ./...` and `go test ./internal/<pkg>/...` for touched packages; build, run and check through `justfile` (`just build`, `just run`, `just check`). No other scripts, Makefile or lint config exist. Do not invent them.
- Rust: from the repo root use `just rs-check`, `just rs-build`, `just rs-run` (extra args pass to the binary, e.g. `just rs-run -print`); the binary is `rust/target/release/go-teams`. Direct `cargo` commands in `rust/` are equivalent (add `--offline` when the network is unavailable).
