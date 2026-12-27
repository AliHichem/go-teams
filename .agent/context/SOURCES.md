# Data sources

## Live processes (current input)
- `src/sources/omp.rs` reads `/proc/<pid>/cmdline` and `/proc/<pid>/cwd`. A process is an omp session when the argv[0] base is `omp` and argv[1] does not start with `__omp_` (internal workers).
- Transcript: the file in `~/.omp/agent/terminal-sessions/pts-<n>` line 2, where `<n>` is the process's pts from `/proc/<pid>/stat` tty_nr (major 136). omp rewrites that file when a session starts inside a running process, so it is the only source that follows a new session. A process with no pts, or no map entry, falls back to the path after `--restore` (or `--restore=<path>`). A bare `omp` with neither has no transcript; it is shown by PID and cwd only.
- Why: an in-process new session (verified 2026-12-24) keeps the launch argv, so argv named a transcript last written hours earlier and the live agent showed idle. The map entry for pid 497341 was written at the switch (06:56:31) and matched the live file.
- Readers are keyed by (kind, transcript path) and rescanned each poll. A reused PID shows its current map entry or argv; there is no start-time check.

## Claude Code sessions
- Processes: `src/sources/claude.rs` scans `/proc` for argv0 base `claude`. Config dir is `$CLAUDE_CONFIG_DIR` or `~/.claude`; transcripts at `<config>/projects/<cwd-slug>/<sessionId>.jsonl`, where the slug is the cwd with `/` and `.` replaced by `-`, prefixed `-` (the `_`-folded variant is also tried).
- Binding (heuristic, verified 2026-12-27 against Claude Code 2.1.351): no pid→session registry file exists while running (`~/.claude/sessions/` held only a `.key` file), and the transcript file is created at the first prompt, not at launch. Each scan therefore claims, per process in pid order, the newest unclaimed `.jsonl` in its slug directory; no candidate → pid-only. Two Claude sessions in one worktree can swap transcripts between polls as writes alternate.
- Transcript shape: `type:user/assistant` records with `message{role,content,model,usage}`; content is a string or blocks (`text`, `tool_use`, `tool_result`, `thinking`). `isMeta` records (local-command caveats) and `isSidechain` records (subagents, same file) are skipped by the parser. Usage is `input_tokens + output_tokens + cache_creation_input_tokens + cache_read_input_tokens`. Identity (`sessionId`, `cwd`) comes from the records themselves; there are no title records in observed data (`custom-title` handled if present).
- Earlier sessions: the slug directory's `.jsonl` files by mtime, newest first; filenames are bare UUIDs, so `started` is None.

## Gemini CLI sessions
- Processes: `src/sources/gemini.rs` scans `/proc` for `gemini` argv0, or a `node …/@google/gemini-cli/bundle/gemini.js` argv (installed launches run under node, sometimes as a shim parent+child pair — a matching process whose parent also matches is dropped, one agent per chain). Home is `$GEMINI_CLI_HOME` or `~/.gemini`; chats at `<home>/tmp/<project>/chats/session-<ts>-<shortId>.jsonl`, where `<project>` is Gemini's own name for the cwd (basename, deduplicated). The association is read, not guessed: each project dir's `.project_root` file holds the cwd (fallback: the `projects.json` cwd→name registry).
- Binding (heuristic, verified 2026-12-27 against Gemini CLI 0.74.0): no pid→session registry exists, but unlike Claude the chat file is created at launch (header + a `<session_context>` user turn), so each scan claims, per process in pid order, the newest unclaimed chat in its project dir; no candidate → pid-only. Two Gemini sessions in one project can swap chats between polls as writes alternate.
- Transcript shape (`.jsonl`, current): a patch log. Line 1 is a partial-metadata header (`sessionId`, `projectHash`, `startTime`, `kind:"main"`); then plain message records (`{id,timestamp,type,content,…}`) upserted by id (a `gemini` turn reappears with `toolCalls` added), `{"$set":{…}}` metadata (an initial `$set` may carry a full `messages` snapshot that replaces the list), `{"$patch":{id|updates,removeIds,orderIds}}` edits, and `{"$rewindTo":<id>}` truncations. Semantics matched against 0.74.0's `chatRecordingService`. Legacy `.json` files are one whole document (`{sessionId,…,messages:[…]}`) rewritten per message — still read on resume by 0.74.0. Because both formats can rewrite earlier messages, the reader folds the whole file and diffs against what it emitted (divergence → `restarted`), rather than line-tailing.
- Messages: `type:user` content is parts (`text`, or `functionResponse` → `toolResult` turn with `response.output`); `type:gemini` content is a string, with `model`, `toolCalls`, and `tokens{input,output,cached,thoughts,tool,total}` (usage sums `total`). `info`/`error` records and synthetic user turns (`<session_context>`, `<hook_context>`, empty) are skipped — neither records nor last turn. Identity (`sessionId`, `startTime`) comes from the header; chats carry no cwd.
- Subagents: separate chat files of `kind:"subagent"` under `chats/<parent-session-id>/` (the parent's full UUID; its own file name holds only the first 8 chars, read from the parent header to find the dir). The reader sets `parent_session` to the top-level chat file whose short id matches, which is what `model::tree` links on.
- Earlier sessions: the project chats dir's `.json`/`.jsonl` files (top level only) by mtime, newest first; the short id and start time are parsed from the file name (`session-<ts>-<8 hex>`).

## Transcripts (omp sessions)
- Earlier sessions (conversation pane list): the omp source's `earlier` (`src/sources/omp.rs`) reads file names only under the Layout slug below. Start time is parsed from the name; the ID is its first 8 chars. The session currently shown (`session.path`) is excluded. Newest first, selected agent's worktree only. Rows are labelled by the source's `label` (title, else first user message), which reads that transcript once per path, only for visible rows. `{`/`}` select one; the chat then shows its transcript via the source's `load`.
- Layout: `~/.omp/agent/sessions/<cwd-slug>/<timestamp>_<sessionId>.jsonl`. Slug is the cwd with `/` replaced by `-`, e.g. `--app-ai-playground-david--`.
- Only `message` and `custom_message` records are kept. Thinking parts are dropped. Content is a string or an array whose text parts are joined.
- `transcript::Reader::read_new()` (line parsing by the source's `Parser`) returns records appended since the last call. `restarted()` is true after truncation or replacement, and the reader starts over.

## Peers registry (target input)
`agent://peers?all&json` returns running omp sessions across folders. `agent://peers` without `all` covers the current folder only. It resolves only inside the omp runtime; no CLI exposes it in omp v19.8.12 (`omp peers` is read as a prompt message).

Fields per entry:
- `pid`, `project`, `cwd`, `sessionId`
- `sessionFile`: absolute path to the transcript JSONL
- `status`: always `running` in observed data. It means the process is alive, not busy. Observed `lastActivity` was over 22h old on a `running` session. Working/waiting is derived from the transcript via `src/status.rs`.
- `lastActivity`: epoch milliseconds
- `title`: nullable
- `agents`: subagents. Always empty in observed data (omp v19.8.12); subagents are tracked from disk instead, below.

Process command lines look like `omp --restore <sessionFile>`. One `omp` process ran without `--restore`.

## Subagent transcripts (live input, on disk)
- A subagent runs inside its parent's process: no separate `/proc` entry and no `agents` entry. omp writes its transcript to `<parent-session-stem>/<Name>.jsonl` beside the parent's file (e.g. `.../<ts>_<id>/ProbeSubagentDisk.jsonl`), with `parentSession` set to the parent transcript path in the `session` header and `forkTrigger: "task"`. Nested subagents nest the same way.
- A finished subagent's transcript ends on its final assistant message; a `session_exit` custom record appears only on dispose/abort, not on normal completion (verified 2026-12-26 with `TestSubagentSleep`/`PaneCheckSub`, which ended `waiting` until this was fixed). So `Done` = `session_exit` seen or newest turn is a finished assistant reply; a follow-up message appends a user record and wakes it. Anything else uses `status::classify`.
- A sibling `changes.jsonl` (edit log, `type: "change"` records, agent `Main`) shares the directory but has no `parentSession` header; it is excluded by requiring the header (and by name in `src/sources/omp.rs`).
- Peers-check 2026-12-26: this session's live `ProbeSubagentDisk` (spawned mid-task, model call failed) appeared on disk while running with no `session_exit`, and gained `session_exit` (reason `dispose`) only after the failure left it idle — abnormal ends get the marker, normal completions do not.

## Checked and ruled out as a registry
- `~/.omp/agent/agent.db`: no session registry. Tables: `auth_*`, `cache`, `client_usage`, `clients`, `command_usage`, `hint_usage`, `meta`, `model_perf`, `model_usage`, `notice_claims`, `settings`, `usage_history`, `user_secrets`, `schema_version`. `cache` holds only `session:sticky:*` and `usage_cache:*` keys (credential routing, usage reports).
- `~/.omp/agent/terminal-sessions/pts-*`: terminal-to-transcript map. Entries for dead terminals stay on disk, so an entry is trusted only for a pid whose tty_nr matches it. Liveness still comes from the process scan.
- `~/.omp/debug/<pid>.ready`: JSON `{pid, startedAt}` only. No session path. Some files are days old.
- `omp --help`: no peers or registry command.
