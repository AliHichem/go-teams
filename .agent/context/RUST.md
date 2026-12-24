# Rust implementation decisions

## Status
Rust is the main implementation at the repo root (Cargo package `go-teams`). The original Go module was archived under `archive/go/`; it is kept for reference and is not built by the default recipes.

## Stack: ratatui + crossterm
- Chosen: `ratatui 0.30` (crossterm backend) for the TUI, `base64 0.22` for Kitty uploads, `unicode-width 0.2` for display columns. Avatars are generated procedurally (see below); no image crate.
- Rejected: reimplementing Bubble Tea's renderer. Ratatui gives the same cell layout in a maintained crate and supports off-screen rendering through `TestBackend` for tests and parity checks.

## Layout and justfile
- Chosen: the Rust crate lives at the repo root and `just build` / `just run` / `just check` are Rust. The Go module moved to `archive/go/`.
- Rejected: keeping Rust under `rust/` with `rs-` prefixed recipes; Rust is now the primary implementation, so the default names belong to it.

## Board view changes after the port
- On request, the three kanban lanes at the top of the board view were removed (`src/board.rs` deleted, no callers left); the top bar is followed directly by the three panes.
- Each agent is now a card (avatar, name, state badge, newest message) with no border of its own. Only the selected card has a border: a green thick rounded one (heavy `━`/`┃` corners with `╭╮╰╯`, `Color::Green` + bold) around everything. Unselected cards keep the same inset geometry, so the border appears around the selection without moving content. The card list is windowed so the selected card stays visible.
- Selection is a flat list over `agents` (up/down/k/j, left/right/h/l also step one agent); there are no lane transitions any more.
- The agents pane is wider: `min(AGENTS_W, width * 2 / 5)` columns with `AGENTS_W = 56` (was `min(40, width / 3)`), so 48 columns at 120 and 56 at 145.
- Rejected: keeping the kanban lanes and only restyling the selection; the request was to remove the top three panes and make the agents pane the selectable list.

## Rendering parity with Go
- The Rust view reproduces Go's lipgloss geometry: each pane is a bordered box of the exact w x h, content clipped to the inner area, and chat bubbles wrap at `bw - 4` columns inside a `bw`-wide rounded box (right-aligned for the agent's own messages, left for others). The `bw - 4` comes from lipgloss v1.1.0: `Width(bw-2)` wraps at `width - leftPadding - rightPadding`, and the bubble has 1 cell of padding on each side.
- Verified by dumping Go `app.View()` and the Rust `TestBackend` buffer for the same fixed agents and records: board 120x40, board 90x40 (stacked), board with selection moved, board with chat focus, and list 120x30. After normalising the live top-bar clock and trailing blank padding, all 195 lines matched. FNV-1a hashes, sender colours and `cellbuf.Wrap` outputs also matched.
- Go's colour-profile override (`colourProfile`, the termenv/CI workaround) has no Rust counterpart: ratatui does not auto-detect colours. `colour_for(no_color, term)` only disables styles for `NO_COLOR` or `TERM=dumb`.

## Avatars and Kitty graphics
- Pictures: generated on the fly by `avatar::generate`, a critter painter at 128×128 (body shapes, toppers, expressive eyes/mouths drawn as pixels), cached per name in `App::pics` and generated lazily in `draw`. The five known worktrees (`david`, `go-teams`, `jon`, `lili`, `mveek`) have hand-tuned specs matching the DiceBear critters they had as PNGs (colours, silhouettes, horns/antenna, eye and mouth styles); any other dir name gets a seeded combination of the same traits (FNV-1a hash of the name → SplitMix64 PRNG picks palette, shape, topper, eyes, mouth, markings). Same name → same picture on every run and machine; every worktree dir gets one, no asset files. This replaced the embedded DiceBear PNGs (four, later five with `go-teams`) because a worktree dir with no PNG got no picture at all; rejected alternatives were a hybrid (embedded PNGs plus procedural fallback — two systems, and the fallback becomes the common case for new dirs) and embedding the DiceBear SVGs with resvg (exact old critters, but heavy dependencies not in the offline cache, slower start-up, and SVG templates are still per-dir assets). Corners are rounded with radius `min(w, h)/4`, as Go's `roundCorners` did for the PNGs.
- Kitty detection (`kitty::use_kitty`) follows Go's rules: `GO_TEAMS_IMAGES=kitty` forces; `TMUX`/`STY` disable detection; `KITTY_WINDOW_ID`/`GHOSTTY_RESOURCES_DIR`, or kitty/ghostty in `TERM`/`TERM_PROGRAM`/`LC_TERMINAL`, enable it.
- Runtime query (`kitty::detect`): when the environment names neither kitty nor Ghostty, the app asks the terminal with a Kitty graphics query (`\x1b_Gf=24,i=7577,s=1,v=1,a=q;AAAA\x1b\\`) after entering raw mode and uses Kitty when the terminal answers `\x1b_Gi=7577;OK\x1b\\`. This matches Bubble Tea's auto-detection, which the Go tool relied on when `useKitty` was false (e.g. TUIOS panes whose pane shell has `TERM=xterm` and no `TERM_PROGRAM`, where the old env-only check fell back to blocky half blocks). Inside tmux the query is wrapped for passthrough; GNU screen is not queried. A terminal that does not answer waits `QUERY_TIMEOUT` (500 ms) and falls back to half blocks.
- Uploads: each picture is generated once, cached, and sent as raw RGBA (`f=32`) with `a=t` in chunks of 4096 base64 characters; `Writer::upload` sends only ids not yet sent, so pictures for agents that appear on later polls upload on the next frame. Image IDs use a random non-zero high byte from `/dev/urandom` (pid fallback) with low bytes assigned per generated picture in first-use order, so two programs on screen don't replace each other's pictures.
- Placements: direct placement (`a=p,i=<id>,c=<cols>,r=<rows>`) after each ratatui draw, moving the cursor to the cell. An unchanged placement set is skipped; a changed set clears our images' placements first. On exit the writer deletes our images' placements and data (`a=d,d=I`).
- Rejected: Bubble Tea v2's Unicode placeholder mechanism (U+10EEEE with diacritics and a foreground colour that encodes the image ID). Direct placement gives the same visual result with far less machinery and no placeholder support needed.
- Fallback without Kitty: the same reserved cells are drawn as half blocks (`▀`, top pixel foreground, bottom pixel background), like Bubble Tea's `ImageProtocolHalfBlocks`. Sampling is nearest-neighbour across the picture.

## Lifecycle
- `tui::run` loops: refresh the feed every 500 ms, draw (generating and caching any new dir's picture), upload new pictures, place pictures, and wait for a key event up to the next poll. A terminal resize discards the placement set and the uploaded-ID set (`Writer::forget`), so the next draw re-uploads every picture (`a=t`) and re-places it (`a=p`): hosts such as TUIOS/Ghostty drop the image data itself on resize, and re-placing an unknown ID draws nothing (the vanishing-avatars bug). On exit, Kitty images are deleted and the terminal is restored.
