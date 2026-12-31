# Conventions

## General

- Rust is the implementation at the repo root.
- Every module has a doc comment; keep it accurate. It is the cheapest context for the next reader.
- Folding and state logic stays pure. I/O lives at the `feed`, `sessions` and `discover` edges.
- Tests are colocated as `#[cfg(test)]` modules.
- Read-only sources: no write calls against transcripts or omp state.

## Rust

- Layout: data core at `src/*.rs`, the UI in `src/tui/{mod,view,text,avatar,kitty,notify,kanban,cache}.rs`. The kanban cache (own state file only) is the one write the TUI makes; it is best-effort and silent on failure.
- Views take `&App` and return the frame's `Vec<Placement>`; only `App::draw` updates the app's stored placements.
- Text helpers in `src/tui/text.rs` match lipgloss: word wrap at `width - padding`, `clip` by display columns, `one_line` truncation with `…`.
- Styles are gated by `colour_for` (`NO_COLOR`, `TERM=dumb`); tests force `Styles::new(true)`.
- Kitty escape output writes to stdout only when enabled; tests cover the pure escape builders and detection.

## Checks

- Rust: `just build`, `just run` (extra args pass through, e.g. `just run -print`), `just test` at the repo root; equivalent to `cargo build --release`, `cargo run -- -print`, `cargo test`. The binary is `target/release/go-teams`.
- No other scripts, Makefile or lint config exist. Do not invent them.
- Release: bump `[package].version` in `Cargo.toml` (the single version source: `--version`, `install.sh`, and `just dist` all read it), add a dated `CHANGELOG.md` entry in the same change, tag `v<version>` at the release commit, and rebuild so `Cargo.lock` follows. Minor bump for features, patch for fixes and restyles. Related commits group into one release, bumped and tagged at the group's boundary commit; the per-era changelog/version states injected into history up to `1.3.0` are the record.
