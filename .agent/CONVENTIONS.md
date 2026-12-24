# Conventions

## General

- Rust is the main implementation at the repo root; the Go implementation is archived under `archive/go/` as read-only reference.
- Every module has a doc comment; keep it accurate. It is the cheapest context for the next reader.
- Folding and state logic stays pure. I/O lives at the `feed`, `sessions` and `discover` edges.
- Tests are colocated as `#[cfg(test)]` modules.
- Read-only sources: no write calls against transcripts or omp state.

## Rust

- Layout: data core at `src/*.rs`, the UI in `src/tui/{mod,view,text,avatar,kitty}.rs`.
- Views take `&App` and return the frame's `Vec<Placement>`; only `App::draw` updates the app's stored placements.
- Text helpers in `src/tui/text.rs` match lipgloss: word wrap at `width - padding`, `clip` by display columns, `one_line` truncation with `…`.
- Styles are gated by `colour_for` (`NO_COLOR`, `TERM=dumb`); tests force `Styles::new(true)`.
- Kitty escape output writes to stdout only when enabled; tests cover the pure escape builders and detection.

## Go (archived)

- `archive/go/` keeps the original module; do not add features there unless the task asks for it.

## Checks

- Rust: `just build`, `just run` (extra args pass through, e.g. `just run -print`), `just check` at the repo root; equivalent to `cargo build --release`, `cargo run -- -print`, `cargo test`. The binary is `target/release/go-teams`.
- Go archive only: `cd archive/go && go vet ./... && go test ./...`.
- No other scripts, Makefile or lint config exist. Do not invent them.
