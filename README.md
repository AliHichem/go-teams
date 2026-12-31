# go-teams

> ⚠️ **Vibe-coded project.** Written in a flow state with AI assistance. Not recommended for people who are sensitive to AI-generated code, or who expect every line to have been hand-typed by a human at 2 a.m.

Read-only terminal UI showing every running [omp](https://github.com/can1357/oh-my-pi), [Claude Code](https://github.com/anthropics/claude-code), [Gemini CLI](https://github.com/google-gemini/gemini-cli), [Codex](https://github.com/openai/codex), [Cursor Agent](https://cursor.com/cli) and [OpenCode](https://github.com/anomalyco/opencode) session on the machine, its conversation, subagents, and state — in one live board. Start a session anywhere, and it appears here within half a second; close it, and it disappears.

`go-teams` never writes to omp's, Claude's, Gemini's, Codex's, Cursor's or OpenCode's state, transcripts, or the process table. It only reads them.

![go-teams board: agent cards with vendor icons and a subagent tree (left), earlier sessions and the selected conversation (right), stats and timeline lanes below](assets/screenshot-board.webp)

*The board: agent cards with vendor icons (omp/Claude/Gemini/Codex/Cursor/OpenCode) and subagents as a tree, the selected session's conversation, and stats + timeline below. Avatars and icons render as images on Kitty/Ghostty, as half-blocks elsewhere.*

## What you see

The board (no arguments) shows, for each running session:

- an agent card named from its working directory, its state icon in the agents pane's left column, aligned across cards and subagents (ora's `dots2` braille spinner while working / `●` waiting / `○` idle / `✓` done; the bottom-right corner of the agents pane carries the same legend), short model name right after the name, and git checkout (master vs. linked worktree, read from `.git` — never written). The agents pane is only as wide as its longest card, so the session pane (kanban/conversation) gets the rest
- its subagents as a subtree under the card, each with its own state and model
- a procedurally generated avatar per agent — rendered with the Kitty graphics protocol on kitty/Ghostty (auto-detected, with a runtime query fallback), otherwise as half-blocks
- a tabbed session pane: a kanban board across all projects, mirroring the agents pane (Open / Pending / Closed tickets; Closed from agents that finished this run — persisted to a state cache so they survive restarts — and earlier sessions) beside the selected session's conversation as chat bubbles, with an earlier-sessions selector and session details above it
- a STATS pane (per-model usage shares) beside a TIMELINE of every agent's activity

Sessions appear and exit, and new transcript messages arrive, without a restart (the feed polls every 500 ms). Terminals narrower than 100 columns stack the panes vertically.

**State** is derived from the newest transcript turn, and goes `idle` after 10 minutes without a transcript write:

| State | Meaning |
|---|---|
| `working` | Last turn is `user`/`toolResult`, or an `assistant` turn with tool calls |
| `waiting` | Last turn is a plain `assistant` answer — waiting on a person |
| `idle` | No transcript, or nothing written for 10 minutes |
| `done` | Subagents only: the transcript has a `session_exit` record |

## Requirements

- Linux (sessions are found by scanning `/proc`)
- A Rust toolchain to build (edition 2021); [`just`](https://github.com/casey/just) is optional — every recipe has a plain `cargo` equivalent below
- omp sessions running on this machine, with transcripts under `~/.omp/agent/sessions/`; Claude Code sessions, with transcripts under `~/.claude/projects/` (bound to processes by newest file in the worktree's slug directory); Gemini CLI sessions, with chats under `~/.gemini/tmp/` (bound by newest file in the project's chat directory); Codex sessions, with rollout transcripts under `$CODEX_HOME/sessions/` (default `~/.codex/sessions/`, bound to processes by newest rollout whose recorded cwd matches); Cursor Agent CLI (`agent`) sessions, with transcript mirrors under `~/.muse/projects/` (bound by newest file in the worktree's slug directory); OpenCode sessions from `~/.local/share/opencode/opencode.db` (claimed by `opencode` processes by directory, else by recent update — see `.agent/context/SOURCES.md`; Cursor IDE chats are not shown)

## Install

```sh
./install.sh install     # build with cargo, install to ~/.local/bin/go-teams, plus its icon and desktop entry under ~/.local/share
./install.sh uninstall   # remove binary, icon and desktop entry
```

`install.sh` (modelled on `contrib/psmem`'s) needs `cargo` and a C compiler (`cc`, or `$CC`) — the bundled SQLite build needs one — checks for both before building, and installs nothing with root. Run it bare on a terminal for an arrow-key menu (numbered prompt on terminals without arrow-key support); the header and menu notes say whether `go-teams` is already installed, at which version, and whether the build tools are present. Override the destination with `PREFIX=/some/dir ./install.sh install`; if `$PREFIX/bin` is not on your `PATH`, the script says so. `just install` / `just uninstall` wrap the same script. To hand someone a ready-made binary instead of a checkout, `just dist` packs `target/release/go-teams`, this README, `CHANGELOG.md`, and the app icon/desktop entry (`go-teams.svg`, `go-teams.desktop`) into `dist/go-teams-<version>-<target>.tar.gz` (plus a `.sha256`); the binary is dynamically linked against the build machine's glibc, so unpack it on a similar Linux.

## Build and run

```sh
just build          # cargo build --release
just run            # build, then launch the TUI
./target/release/go-teams
```

Non-interactive snapshot instead of the TUI:

```sh
just run -print     # cargo run -- -print
go-teams -print -tail 2
```

### Flags

```
usage: go-teams [-print] [-tail N] [-notify] [--version]
```

| Flag | Effect |
|---|---|
| `-print`, `--print` | Print a one-shot text snapshot and exit (no TUI) |
| `-tail N`, `--tail N`, `-tail=N` | Records per agent in `-print` mode (default `5`) |
| `-notify`, `--notify` | TUI only: desktop notification (via `notify-send`, Linux) when an agent finishes. Off by default; toggle anytime with `n` |
| `-version`, `--version` | Print `go-teams <version>` and exit |

Unknown flags exit with status 2; runtime failures exit 1.

### Keys (TUI)

| Key | Action |
|---|---|
| `Tab` | Cycle pane focus (focused pane's border is highlighted) |
| `↑`/`k`, `↓`/`j` | Navigate, or scroll the focused pane |
| `←`/`h`, `→`/`l` | Move selection in the timeline |
| `c` | Toggle chat pane focus |
| `Esc` | Back to the agents pane |
| `{` / `}` | Switch the session-pane tab (Kanban / Conversation) |
| `[` / `]` | Step through earlier sessions for the selected agent's directory (`]` from the live session enters the list at its newest entry) |
| `Enter` (on a kanban card) | Open the ticket in the Conversation tab |
| `t` | Toggle tool-call display |
| `a` | Toggle inactive subagents |
| `n` | Toggle desktop notifications for agents finishing (needs `notify-send`; see `-notify`) |
| `q` or `Ctrl-C` | Quit |

### Environment

| Variable | Effect |
|---|---|
| `GO_TEAMS_KANBAN_CACHE` | Kanban cache file path (closed tickets survive restarts); empty disables persistence. Default: `$XDG_STATE_HOME/go-teams/kanban-cache.json` |
| `NO_COLOR` present, or `TERM=dumb` | Disable colours and styling |
| `GO_TEAMS_IMAGES=kitty` | Force Kitty graphics for avatars (last resort if auto-detection misses your terminal) |

## How it finds sessions

1. Scan `/proc` for omp processes, taking each one's cwd.
2. Resolve its transcript through omp's terminal map at `~/.omp/agent/terminal-sessions`, falling back to the session path in the process's `--restore` argv.
3. Read `message` / `custom_message` records from the transcript JSONL, following appends incrementally.
4. Walk subagent transcripts living beside the parent session file (`<parent-stem>/<Name>.jsonl`, `changes.jsonl` excluded), linked by the header's `parentSession`.
5. Fold sessions into agents keyed by session ID (or `pid:<n>` when unknown), named from the cwd.

Claude processes are scanned the same way and their transcripts bound heuristically (no pid registry exists; see `.agent/context/SOURCES.md`). Gemini processes (`gemini`, or `node …/gemini-cli/bundle/gemini.js` for installed launches) are bound to the newest unclaimed chat in `~/.gemini/tmp/<project>/chats/`, the project found via its `.project_root` file; both the current `.jsonl` patch-log chats and legacy whole-document `.json` chats are read. Codex sessions are likewise bound to the newest matching-cwd rollout under `~/.codex/sessions/`; Cursor Agent sessions likewise, bound to the newest transcript mirror in their slug directory under `~/.muse/projects/`; OpenCode sessions come from its SQLite database (claimed by directory, else by recent update) — each vendor's icon marks its cards.

All of this is read-only against `/proc` and the vendors' state directories.

## Development

```sh
just test           # cargo test (unit + integration)
just build          # cargo build --release
just run -print     # snapshot without the TUI
```

Tests live in `#[cfg(test)]` modules beside the code (`tail`, `status`, `sources/{omp,claude,gemini,codex,cursor,opencode}`, `text`, `kitty`, `tui`), plus integration tests in `tests/feed.rs`. Design notes and conventions for contributors are under `.agent/` (`ARCHITECTURE.md`, `CONVENTIONS.md`, `ROUTING.md`, `context/`).

Layout:

```
src/main.rs        flags, -print snapshot, TUI entry, source registration
src/source.rs      Kind + Source trait (scan, reader, earlier, subagents)
src/sources/omp.rs omp: /proc scan, terminal map, JSONL parser, earlier sessions
src/sources/claude.rs claude: /proc scan, slug-dir binding, JSONL parser, earlier sessions
src/sources/gemini.rs gemini: /proc scan, project-dir binding, whole-file chat folder, earlier sessions
src/sources/codex.rs  codex: /proc scan, cwd-matched rollout binding, envelope parser, earlier sessions
src/sources/cursor.rs cursor: /proc scan, slug-dir binding, mirror parser, earlier sessions + subagents
src/sources/opencode.rs opencode: SQLite sessions (v2 tables), claim+recency discovery, DB reader
src/transcript.rs  normalized transcript types + tailing Reader
src/feed.rs        500 ms polling over sources, transcript + subagent walks
src/model.rs       fold sessions into agents/subagent trees
src/status.rs      working / waiting / idle / done
src/checkout.rs    git checkout of a cwd (read from .git)
src/tui/           ratatui board: mod (state/keys), view, text, avatar, kitty, notify
```

## Troubleshooting

- **`0 running sessions`** — no omp, Claude, Gemini, Codex, Cursor Agent or OpenCode process was found under `/proc`, or no transcript could be resolved for it. Check that omp/Claude/Gemini/Codex/Cursor/OpenCode is running on this machine and that `HOME` points at the profile that owns `~/.omp/agent/`, `~/.claude/`, `~/.gemini/`, `~/.codex/`, `~/.muse/` and `~/.local/share/opencode/` (`go-teams` reads `$HOME/.omp/agent`, `$CLAUDE_CONFIG_DIR` or `$HOME/.claude`, `$GEMINI_CLI_HOME` or `$HOME/.gemini`, `$CODEX_HOME` or `$HOME/.codex`, `$CURSOR_CONFIG_DIR` or `$HOME/.cursor`, and `$XDG_DATA_HOME/opencode/opencode.db` or `$HOME/.local/share/opencode/opencode.db`).
- **Avatars look wrong / missing** — your terminal likely lacks Kitty graphics; `go-teams` falls back to half-blocks automatically. On kitty/Ghostty it should use images; set `GO_TEAMS_IMAGES=kitty` only as a last resort.
- **No colours** — `NO_COLOR` is set or `TERM=dumb`; unset either to restore styling.
- **No notifications with `-notify`** — they are sent through `notify-send` (libnotify) to your desktop notification daemon; install it (`notify-send` on your `PATH`) and have a daemon running (e.g. dunst, mako, GNOME/KDE notifications). Missing `notify-send` fails silently. Clicking a notification does nothing. Notifications carry the go-teams icon (`assets/go-teams.svg`, installed by `install.sh`; a from-source binary resolves it by theme name).
