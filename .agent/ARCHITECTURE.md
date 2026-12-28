# Architecture

Single-process Rust terminal UI. Ratatui/crossterm runs the event loop in `src/tui/mod.rs`. `feed` polls the inputs every 500 ms; one poll is in flight at a time.

## Modules (`src/`)

- **`main.rs`** flags (`-print`, `-tail N`), snapshot printer, entry to `tui::run`; registers the supported sources with the feed.
- **`source.rs`** the vendor seam: `Kind` (agent identity, part of every agent key), `Discovered`/`LiveSession`, and the `Source` trait — `scan` (running sessions), `reader` (a parser factory), `earlier`, `subagent_paths`, with `load`/`label` defaults for file-tailing sources.
- **`sources/omp.rs`** the omp source: process scan of `/proc` (transcript from omp's terminal map `~/.omp/agent/terminal-sessions`, else the `--restore` argv path), the JSONL parser (keeps `message`/`custom_message` records only), `earlier` from `sessions/<slug>/` file names, and subagent listing (`<parent-session-stem>/<Name>.jsonl` beside the parent file, `changes.jsonl` excluded; the header's `parentSession` is what `model::tree` links on).
- **`sources/claude.rs`** the Claude Code source: `claude` processes from the shared `/proc` scan, bound heuristically to the newest unclaimed transcript in `~/.claude/projects/<cwd-slug>/` (no pid registry exists; the file appears at the first prompt, so a fresh process is pid-only until then). Parser keeps main-chain `user`/`assistant` records (meta and sidechain records skipped; tool results map to `toolResult` turns; usage sums input+output+cache tokens). `earlier` lists the slug dir by mtime. Subagents are sidechain records in the same file, so `subagent_paths` stays default-empty.
- **`sources/gemini.rs`** the Gemini CLI source: `gemini` processes (argv0 `gemini`, or `node …/gemini-cli/bundle/gemini.js` for installed launches) bound heuristically to the newest unclaimed chat in `<gemini-home>/tmp/<project>/chats/`, the project found by its `.project_root` file (fallback `projects.json`); the file is created at launch. Its reader folds the whole chat on every change and diffs against what it emitted, because the current `.jsonl` format is a patch log (upserts by id, `$set` snapshots, `$patch`, `$rewindTo`) and the legacy `.json` format rewrites the whole document; divergent rewrites report `restarted`. Synthetic `<session_context>` turns and info records are skipped; `functionResponse` user parts map to `toolResult` turns; usage is the message `tokens.total`. `earlier` lists the chats dir by mtime (start parsed from the file name). Subagents are separate chats under `chats/<parent-session-id>/`, linked back by short-id file-name match.
- **`sources/codex.rs`** the Codex source: `codex` processes from the shared `/proc` scan (`app-server`/`mcp-server` subcommands excluded), bound heuristically to the newest unclaimed rollout in `$CODEX_HOME/sessions/YYYY/MM/DD/` whose `session_meta` cwd matches the process cwd (meta cwd cached by mtime+length). Parser reads the `{timestamp,type,payload}` envelope: `response_item` messages and tool call/output items (reasoning, system/developer and injected-context messages skipped), `turn_context` for the model, and `token_count` cumulative totals attributed by delta. `earlier` covers `sessions/` plus `archived_sessions/`; thread titles are folded in from `session_index.jsonl` at `load`.
- **`sources/cursor.rs`** the Cursor Agent CLI source: `agent`/`cursor-agent` processes from the shared `/proc` scan (one-shot subcommands and `acp` excluded), bound heuristically to the newest unclaimed transcript mirror in `~/.muse/projects/<cwd-slug>/agent-transcripts/` (flat and `<id>/<id>.jsonl` layouts). Parser unwraps `<timestamp>`/`<user_query>` prompt envelopes (the stamp dates records and session start), maps `tool_use`/`tool_result`/`role:"tool"` parts to tool turns, and treats `turn_ended` lines as finished assistant replies. No model/tokens in the mirror; title+cwd fold in from `chats/<md5>/<id>/meta.json` at `load`. Subagent mirrors under `<parentId>/subagents/` link by path-derived `parent_session`. Cursor IDE chats (SQLite `state.vscdb`) are out of scope.
- **`sources/opencode.rs`** the OpenCode source: sessions from the SQLite database (`$XDG_DATA_HOME/opencode/opencode.db` or `~/.local/share/opencode/opencode.db`, v2 tables `session_v2`/`session_message`/`session_part`; read-only `rusqlite` connection, bundled). No pid binding exists (server + attached TUIs): each `opencode` process claims the newest unclaimed top-level session in its cwd, plus anything updated within 15 min. A session's transcript path is its session ID (subagent names fall back to session titles for non-file paths, in `model::tree`). The reader is database-backed with a `seq` cursor; `user` text is inline in the message row, assistant text in parts.
- **`transcript.rs`** the normalized types every source produces: `Record`, `Turn`, `State` (cumulative header state), `Session`, `Earlier`, plus the `Parser`/`TranscriptReader` traits and `Reader<P>` (tail + parse + state; `restarted` resets derived state).
- **`tail.rs`** follows appended lines once each; reports truncation via `restarted`.
- **`feed.rs`** holds the registered sources; each `poll` scans every source and reads new transcript lines through its reader factory. `live()` returns the sessions in first-seen order (`stabilize`: a session keeps its row while live whatever the scans return — recency sorts, claim swaps — new sessions append; matched by transcript path, else pid). It owns the readers (keyed by kind+path) and the transcript records in an `Rc<Vec<Record>>`: it clears the previous poll's sessions before reading, so appends happen in place. It also walks subagent transcripts under each live session, level by level per source (same reader cache; unchanged files skipped by mtime), and exposes them via `subs()`. `earlier`/`load`/`label` delegate to the selected agent's source by `Kind`.
- **`checkout.rs`** git checkout of a cwd: the worktree root and its master checkout, read from `.git` (directory for the master, file for a linked worktree). Read-only.
- **`model.rs`** `fold` turns live sessions into `Agent`s: keyed `<kind>:<session id>` or `<kind>:pid:<n>`, named by a short label from cwd (`assign_names`; last-resort disambiguator is the key discriminator, no vendor text), with their checkout.
- **`status.rs`** classifies an agent's state (working / waiting / idle) from its newest transcript turn.
- **`tui/mod.rs`** `App` state (including pane `Focus` and scroll offsets), key handling, 500 ms poll loop, `run`. One view only; Tab cycles pane focus. `refresh` stores agents in agents-pane order (`order_agents`: running master, then its worktrees, then the rest in feed order) and restores the selection by agent key, so navigation walks the rows as drawn.
- **`tui/view.rs`** the board view: no top bar; the agents pane (40% of the width, cap 96) title row (`AGENTS [n]`, orange), selectable agent cards (selected card's title in green; state badge then short model after it; each agent's subagents as a subtree under its card, with the subagent's model after its name), one session pane above the chat: earlier-sessions selector and session details in its top band, the conversation below them, chat bubbles, and a bottom row holding the STATS pane (per-model usage shares) beside the borderless TIMELINE.
- **`tui/text.rs`** clipping, one-line collapsing, previews, timestamps, word wrap, FNV-1a.
- **`tui/avatar.rs`** procedurally generated avatars (seeded critter faces, no image files), rounded corners, cell placement, half-block fallback (coverage-based: a half renders filled only when its region's average alpha reaches a third of opaque).
- **`tui/icon.rs`** vendor icons before agent names and timeline lane labels: the Claude starburst (Simple Icons path, #D97757), Gemini's sparkle (Simple Icons path, blue→purple→pink gradient), omp's gradient "M" (omp.sh favicon path), Codex's white knot, Cursor's white cube (the cube's tall viewBox is centred) and OpenCode's near-white frame (Simple Icons path, hollow centre) rasterized from embedded SVG path data into 48×48 `Avatar` pictures, placed 2×1 cells between avatar and name / in the lane gutter (`icon:<kind>` picture names); same Kitty/half-block pipeline as avatars. The path flattener handles `M L H V C Q T A Z` (arcs via endpoint parameterization, packed arc flags included).
- **`tui/kitty.rs`** Kitty detection and graphics protocol: environment check (`TERM`, `TERM_PROGRAM`, `LC_TERMINAL`, `KITTY_WINDOW_ID`, `GHOSTTY_RESOURCES_DIR`, `GO_TEAMS_IMAGES=kitty`, tmux/screen handling), then a runtime Kitty graphics query when the environment names neither kitty nor Ghostty; one raw RGBA upload per picture (`a=t,f=32`), direct placement (`a=p`) after each draw, per-ID cleanup on exit.

Avatars use the Kitty graphics protocol when the environment names kitty or Ghostty, or when the terminal answers the runtime Kitty query OK; otherwise they fall back to half blocks. `GO_TEAMS_IMAGES=kitty` forces Kitty as a last resort.

## Data flow

```
/proc/<pid>/{cmdline,cwd} --► sources::omp::scan --► feed --► model::fold --► board --► tui
transcript (terminal map, else --restore path) --► sources::omp parser --► feed
last turn --► status::classify --► model::fold
```

Adding an agent: a new `Source` impl under `src/sources/` (scan + parser +
earlier/subagent locations), registered in `main::new_feed`. Model, status,
feed walk and TUI are source-agnostic; line-tailing sources reuse
`transcript::Reader` and the trait's `load`/`label` defaults (Gemini's
whole-file fold and OpenCode's DB reader override `reader` only).
Registered: omp, Claude (`$CLAUDE_CONFIG_DIR/projects` or
`~/.claude/projects`), Gemini (`$GEMINI_CLI_HOME` or `~/.gemini`, chats
under `tmp/`), Codex (`$CODEX_HOME/sessions` or `~/.codex/sessions`),
Cursor (`$CURSOR_CONFIG_DIR/projects` or `~/.muse/projects`), OpenCode
(database as above; no file transcripts).

Decisions on the Rust stack, layout parity, Kitty placement and fallbacks: `.agent/context/RUST.md`.

Target: `agent://peers?all&json` replaces the process scan once omp exposes it outside its runtime. See `.agent/context/MIGRATION-PEERS.md`.
