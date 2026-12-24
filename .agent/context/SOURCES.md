# Data sources

## Live processes (current input)
- `internal/discover` reads `/proc/<pid>/cmdline` and `/proc/<pid>/cwd`. A process is an omp session when the argv[0] base is `omp` and argv[1] does not start with `__omp_` (internal workers).
- Transcript: the path after `--restore` (or `--restore=<path>`). A bare `omp` has no transcript; it is shown by PID and cwd only. Never guess its transcript.
- Readers are keyed by transcript path and rescanned each poll. A reused PID shows its current argv; there is no start-time check.

## Transcripts (omp sessions)
- Layout: `~/.omp/agent/sessions/<cwd-slug>/<timestamp>_<sessionId>.jsonl`. Slug is the cwd with `/` replaced by `-`, e.g. `--app-ai-playground-david--`.
- Only `message` and `custom_message` records are kept. Thinking parts are dropped. Content is a string or an array whose text parts are joined.
- `sessions.Reader.Next()` returns records appended since the last call. `Restarted()` is true after truncation or replacement, and the reader starts over.

## Peers registry (target input)
`agent://peers?all&json` returns running omp sessions across folders. `agent://peers` without `all` covers the current folder only. It resolves only inside the omp runtime; no CLI exposes it in omp v19.8.12 (`omp peers` is read as a prompt message).

Fields per entry:
- `pid`, `project`, `cwd`, `sessionId`
- `sessionFile`: absolute path to the transcript JSONL
- `status`: always `running` in observed data. It means the process is alive, not busy. Observed `lastActivity` was over 22h old on a `running` session. Working/waiting is derived from the transcript via `internal/status`.
- `lastActivity`: epoch milliseconds
- `title`: nullable
- `agents`: subagents. Always empty in observed data.

Process command lines look like `omp --restore <sessionFile>`. One `omp` process ran without `--restore`.

## Checked and ruled out as a registry
- `~/.omp/agent/agent.db`: no session registry. Tables: `auth_*`, `cache`, `client_usage`, `clients`, `command_usage`, `hint_usage`, `meta`, `model_perf`, `model_usage`, `notice_claims`, `settings`, `usage_history`, `user_secrets`, `schema_version`. `cache` holds only `session:sticky:*` and `usage_cache:*` keys (credential routing, usage reports).
- `~/.omp/agent/terminal-sessions/pts-*`: terminal-to-transcript map, many entries days old. Not a liveness signal.
- `~/.omp/debug/<pid>.ready`: JSON `{pid, startedAt}` only. No session path. Some files are days old.
- `omp --help`: no peers or registry command.
