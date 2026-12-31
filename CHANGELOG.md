# Changelog

All notable changes to go-teams are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
uses [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [1.3.0] - 2026-12-31

### Changed

- Agents pane: the 11-column state badge (`[● WORKING]`) at the right of each card is replaced by a single coloured state icon in one aligned left column (ora's `dots2` braille spinner while working, `●` waiting, `○` idle, `✓` done), freeing the name line for longer names; subagent rows share the column, and a small legend sits at the bottom-right of the hints line.
- Agents pane is now only as wide as its longest card (min 40 columns, cap unchanged): the model follows the name instead of a fixed right-hand column, and the width that gap used to take goes to the kanban/conversation pane.

## [1.2.2] - 2026-12-31

### Changed

- Kanban cards are restyled as bordered pill cards: a dim project eyebrow with the stamp, the title, kind/model label pills with an initials chip, and a highlighted border on the selected card.

## [1.2.1] - 2026-12-31

### Fixed

- Kanban tickets align with agent states: working agents are Pending (in flight), waiting agents are Open (unresolved), and idle agents carry no ticket until they start work.
- Closed kanban cards load their labels in budgeted batches, so seeded closures show real titles instead of session-id stubs.

## [1.2.0] - 2026-12-31

### Added

- Kanban board as the session pane's default tab (`{` / `}` switches tabs; `[` / `]` keep earlier-session stepping, `Enter` opens a ticket in Conversation): Open / Pending / Closed tickets across all projects, mirroring the agents pane. Closed tickets come from agents that finished this run and from earlier sessions, and persist to a state cache (`GO_TEAMS_KANBAN_CACHE`, default `$XDG_STATE_HOME/go-teams/kanban-cache.json`) so they survive restarts.

## [1.1.0] - 2026-12-30

### Added

- Opt-in Linux desktop notifications: `-notify`/`--notify` (or the `n` key in the TUI) sends a `notify-send` notification when an agent finishes. Off by default; clicking a notification does nothing.
- App icon (`assets/go-teams.svg`, cyan/green `GT` tile) plus a desktop entry: `install.sh` installs both under the prefix (`share/icons/hicolor/scalable/apps`, `share/applications`), so the installed binary has an icon in launchers and its notifications show it; `just dist` packs both files too. Notifications prefer the installed 512px PNG (`assets/go-teams.png`), since some notification daemons will not render an SVG `image-path`.

## [1.0.0] - 2026-12-28

First stable, packaged release: the point at which go-teams is declared
ready for end users. Install it from a checkout with `./install.sh`, or
take the ready-made binary from `just dist`.

### Added

- End-user installer modelled on `contrib/psmem`'s: `install.sh` with an
  arrow-key menu (numbered fallback on terminals without arrow-key
  support), `install` / `uninstall` into `~/.local/bin` (`PREFIX`
  overrides), build-tool preflight (`cargo` and a C compiler for the
  bundled SQLite build), and a header that reports the installed version
  versus the checkout. `just install` / `just uninstall` wrap it.
- `just dist` packaging: `target/release/go-teams`, `README.md`, and this
  changelog packed into `dist/go-teams-<version>-<target>.tar.gz` with a
  `.sha256`, for handing someone a binary instead of a checkout.
- `-version` / `--version` prints `go-teams <version>` and exits.

### Changed

- The multi-version changelog is now injected into the git history itself:
  every release boundary carries the changelog state and `Cargo.toml`
  version of its era (see the `v0.1.0`–`v0.8.1` tags).

## [0.8.1] - 2026-12-28

### Fixed

- Agent order is stable between polls, so keyboard navigation follows the
  pane instead of jumping as the feed refreshes.

## [0.8.0] - 2026-12-27

Four more agent sources land on top of the seam from `0.7.0`, bringing the
total to six.

### Added

- Codex source: rollout transcripts under `$CODEX_HOME/sessions/`
  (default `~/.codex/sessions/`), bound to processes by newest rollout
  whose recorded cwd matches.
- Gemini CLI source: processes (`gemini`, or the Node bundle entry point)
  bound to the newest unclaimed chat under `~/.gemini/tmp/<project>/`,
  both the current `.jsonl` patch-log chats and legacy whole-document
  `.json` chats.
- OpenCode source: sessions claimed by `opencode` processes by directory,
  else by recency, read from its SQLite database
  (`$XDG_DATA_HOME/opencode/opencode.db` or `~/.local/share/opencode/`).
- Cursor Agent CLI source: transcript mirrors under `~/.muse/projects/`,
  bound by newest file in the worktree's slug directory; one-shot
  invocations (`--version`, `update`, `login`, `agent acp`) excluded.
- Half-block avatar fallback now picks its shading by coverage.

## [0.7.0] - 2026-12-27

### Added

- Claude Code as a second agent source, bound to processes by newest
  transcript in the worktree's slug directory under `~/.claude/projects/`.
- Vendor icons before agent names and in timeline lanes (omp, Claude,
  Codex, Cursor marks rasterized from SVG paths).
- README with usage, flags, keys, data sources, and troubleshooting,
  plus a board screenshot asset.

### Changed

- Source seam: discovery, transcript reading, earlier sessions, and
  subagent walks move behind one `Source` trait
  (`scan` / `reader` / `earlier` / `subagents`) with normalized
  transcript types, so additional agents are one module each.
- `just check` renamed to `just test`.
- README gains the standard "vibe-coded project" note.

### Removed

- Legacy Go implementation (archived at `0.3.0`, now deleted). Rust is
  the only implementation.

## [0.6.0] - 2026-12-27

### Added

- Subagents as a selectable subtree in the agents pane: each subagent
  row carries its own state badge and model, can be focused to read its
  conversation, and gains `done` detection from the transcript's
  `session_exit` record. `a` toggles inactive subagents.
- Model column in the agents pane (pane widened to 40%), with badge and
  model columns aligned.
- Unfocused panes dim `mveek`-style (DIM modifier, RGB-only fade);
  `Tab` cycles the four sections only, `Shift-Tab` reverse-cycles.

### Fixed

- Subagent tree rendering: the rule runs through subagent rows, mini
  avatars centre on the root avatar, subagent rows read blue.

## [0.5.0] - 2026-12-25

### Added

- One session pane: earlier sessions, details, and chat merged, with the
  session strip (earlier-sessions selector on the left) above the chat.
  Earlier sessions are labelled by title and stepped with `{` / `}`.
- Tool results hidden in chat by default; `t` toggles them.
- Short agent names derived from the cwd, with collision fallbacks.
- `just integrate` (dry run unless `--apply`) backed by
  `scripts/git/integrate-worktrees.sh`, plus `just rebase` for idle
  worktrees, and the integrate skill for merging `jon`/`lili`/`david`
  into master.

### Changed

- Layout polish pass: top bar dropped, boxed agents pane with orange
  titles, inner session-pane rules removed, selected card outlined in a
  rounded box with a green title, every pane padded on all sides.
- A running master shows as the root of its linked worktrees.

## [0.4.0] - 2026-12-24

The board grows stats, a timeline, and worktree structure.

### Added

- TIMELINE pane: full-width under the board, always-large rounded cards
  with model names, refined to thin filled pills ending at last
  activity; expandable with `t`, selection with `←`/`→` or `h`/`l`.
- STATS pane with per-model usage shares, width matched to the timeline.
- Scrollbars on all scrollable panes; `Tab` cycles pane focus; `c`
  focuses chat, `Esc` returns to agents; the list view is removed.
- Agents grouped by worktree parent, badge on the name line; full cwd
  shown under each agent name; left rounded selection bar and status
  icons; agents pane widened with selectable cards, kanban lanes dropped.
- Procedurally generated avatars (the embedded DiceBear PNGs are
  deleted), re-uploaded on terminal resize; kitty/Ghostty detected by
  window variables, with a runtime Kitty query fallback.
- Unselected agent cards lose their border.

### Fixed

- Timeline axis spacing from the first lane; timeline lists only agents
  with records.

## [0.3.0] - 2026-12-24

Rust becomes the main implementation. From this release on, the version
lives in `Cargo.toml` (`[package].version`) and is what the binary
reports.

### Added

- Rust port (ratatui + crossterm) with the full TUI, and `rs-` justfile
  recipes alongside the Go ones.
- `-print` snapshot mode (`-tail N` records per agent) for headless
  checks without the TUI.

### Changed

- Rust is the main implementation; the Go implementation is archived
  (deleted in `0.7.0`). The deprecated shared work-log input is gone for
  good.

## [0.2.0] - 2026-12-24

### Added

- Process-scan discovery: live omp sessions come from scanning `/proc`
  (replacing the deprecated shared work-log input), with transcripts
  resolved through omp's terminal map and a `--restore` argv fallback.
- `justfile` with `build` / `run` / `check` recipes.
- Agent context files (`.agent/` routing index) and the rule that
  architecture decisions update them in the same change.

### Fixed

- Live agent names and avatars follow the process scan instead of the
  old roster; Kitty images forced on kitty/Ghostty and re-uploaded on
  resize.

## [0.1.0] - 2026-12-23

Go prototype: the board layout and live tailing that every later release
keeps.

### Added

- Go skeleton with work-log input and session tailers (tail follows
  appends and replacement, inode-reuse limit noted).
- Live TUI (bubbletea) with a kanban board mode and agent live status.
- Three-pane board layout under the kanban, refined to match the
  reference layout: chat-style board as default with footer.
- DiceBear avatars and coloured chat; avatars also in the kanban.

### Fixed

- Roster-based agent status (instead of ad-hoc per-session guesses).
- Chat colours render.
