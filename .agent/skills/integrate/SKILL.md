---
name: integrate
description: Master only. Merge committed work from every worktree (ai/jon, ai/lili, ai/david) into master, resolve conflicts keeping the worktree's changes, then fast-forward idle worktrees onto master.
---
# Integrate worktrees (master only)

Run only from `/app/go-teams.workspace/go-teams` on `master`. Never push. The script merges locally; pushing stays a user step.

## Steps
1. Dry run: `just integrate`. Read the plan. Touches nothing.
2. Apply: `just integrate --apply`. Exit 0 = done, go to step 5.
3. Exit 3 = waiting on a conflict or a failed gate. The merge is kept in master, state is in `.git/integrate-queue`.
4. Resolve, then `git add` the resolved files and run `just integrate --resume`. Repeat until exit 0. To give up: `just integrate --abort`.
5. Report: merged branches, rebased worktrees, skipped worktrees with reason.

## Conflict resolution rules
- Keep the worktree branch's changes. No work loss: every hunk from the branch must survive, or be consciously superseded by master's newer code for the same feature. Say which in the report.
- Any other conflict: read both sides, keep both intents. Do not drop code to make it compile.
- Gate failure (`cargo check --all-targets`, or `INTEGRATE_GATE`): fix the code in master, then `--resume`. Do not `--abort` to hide a real break unless the branch itself is broken; report it.

## Rebase of worktrees
Done by the script after all merges. Fast-forward only.
- Skipped when: uncommitted or untracked files, an `agent-busy` marker in the worktree's git dir, a git operation in progress, detached HEAD, or commits not yet in master.
- Never stash, reset, or force anything in a worktree. Report skipped ones; the owner rebases with `just rebase` when idle.
- A stale `agent-busy` marker: report it to the user; do not delete it.

## Checks after applying
- `git log --oneline -5` on master shows one `Merge branch 'ai/…'` per merged branch.
- `git status` on master is clean.
- Gate passed for every merge (exit 0 implies it).
