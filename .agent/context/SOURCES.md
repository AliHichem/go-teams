# Data sources

## Work log (legacy, deprecated)
- Append-only JSONL owned by "core". Default `/app/ai-playground/__shared__/worklog.jsonl`.
- Event fields used by `model`: `TaskID`, `Title`, `Agent`, `Event` (assigned | started | done | blocked), `Session`. Blocked note field: see `internal/worklog/worklog.go`.

## Transcripts (omp sessions)
- Layout: `~/.omp/agent/sessions/<cwd-slug>/<timestamp>_<sessionId>.jsonl`. Slug is the cwd with `/` replaced by `-`, e.g. `--app-ai-playground-david--`.
- Only `message` and `custom_message` records are kept. Thinking parts are dropped. Content is a string or an array whose text parts are joined.
- `sessions.Reader.Next()` returns records appended since the last call. `Restarted()` is true after truncation or replacement, and the reader starts over.

## Peers registry (target input)
`agent://peers?all&json` returns running omp sessions across folders. `agent://peers` without `all` covers the current folder only.

Fields per entry:
- `pid`, `project`, `cwd`, `sessionId`
- `sessionFile`: absolute path to the transcript JSONL
- `status`: always `running` in observed data. It means the process is alive, not busy. Observed `lastActivity` was over 22h old on a `running` session. Derive working/waiting from the transcript via `internal/status`.
- `lastActivity`: epoch milliseconds
- `title`: nullable
- `agents`: subagents. Always empty in observed data.

Process command lines look like `omp --restore <sessionFile>`. One `omp` process ran without `--restore`.

## Checked and ruled out as a registry
- `~/.omp/agent/agent.db`: no session registry. Tables: `auth_*`, `cache`, `client_usage`, `clients`, `command_usage`, `hint_usage`, `meta`, `model_perf`, `model_usage`, `notice_claims`, `settings`, `usage_history`, `user_secrets`, `schema_version`. `cache` holds only `session:sticky:*` and `usage_cache:*` keys (credential routing, usage reports).
- `~/.omp/agent/terminal-sessions/pts-*`: terminal-to-transcript map, many entries days old. Not a liveness signal.
- `~/.omp/debug/<pid>.ready`: JSON `{pid, startedAt}` only. No session path. Some files are days old.
- Unknown: where the live peers list is held, probably inside running omp processes. Verify before depending on a direct read.
