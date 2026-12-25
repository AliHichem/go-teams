#!/usr/bin/env bash
# Merge committed work from every linked worktree into master, then fast-forward idle worktrees.
#
#   integrate-worktrees.sh            dry run: print the plan, touch nothing
#   integrate-worktrees.sh --apply    merge each worktree branch with commits ahead of master, then rebase idle worktrees
#   integrate-worktrees.sh --resume   after resolving a conflict in master (git add the files): gate, commit, continue
#   integrate-worktrees.sh --abort    abort the merge in progress and drop the queue
#
# Exit: 0 done · 1 error · 2 refused (preflight) · 3 waiting on a conflict or failed gate (state kept, fix then --resume or --abort)
#
# Merges go by branch ref, so uncommitted worktree edits never leak into master. Merges run even when a
# worktree is dirty or busy: they only take committed work. Rebase is fast-forward only, and is skipped for a
# worktree that is dirty, busy (`agent-busy` marker in its git dir), mid git operation, detached, or holds
# commits not yet in master.
#
# GATE (env INTEGRATE_GATE) runs in master before each merge commit. Default: cargo check.
set -euo pipefail

GATE=${INTEGRATE_GATE:-"cargo check --all-targets"}
MAIN=$(git worktree list --porcelain | sed -n '1{s/^worktree //p;q}')
GITDIR=$(git -C "$MAIN" rev-parse --absolute-git-dir)
QUEUE="$GITDIR/integrate-queue"

# colours only on a terminal; plain text when piped or logged
if [ -t 1 ]; then
  c_ok=$'\e[32m' c_bad=$'\e[31m' c_warn=$'\e[33m' c_dim=$'\e[2m' c_b=$'\e[1m' c_off=$'\e[0m'
else
  c_ok= c_bad= c_warn= c_dim= c_b= c_off=
fi

die() { code=$1; shift; echo "integrate: $*" >&2; exit "$code"; }

# linked worktrees as "path<TAB>branch" ("(detached)" when HEAD is detached)
list_worktrees() {
  git worktree list --porcelain | awk -v main="$MAIN" '
    /^worktree /{ p = substr($0, 10) }
    /^branch /{ b = substr($0, 8); sub(/^refs\/heads\//, "", b) }
    /^detached$/{ b = "(detached)" }
    /^$/{ if (p != "" && p != main) print p "\t" b; p = ""; b = "" }
    END { if (p != "" && p != main) print p "\t" b }'
}

# why a worktree must not be rebased, empty if it may be
rebase_block() {
  local p=$1 gd
  [ -d "$p" ] || { echo "missing directory"; return; }
  gd=$(git -C "$p" rev-parse --absolute-git-dir)
  [ -e "$gd/agent-busy" ] && { echo "agent-busy marker"; return; }
  for f in MERGE_HEAD CHERRY_PICK_HEAD REVERT_HEAD; do
    [ -e "$gd/$f" ] && { echo "$f present"; return; }
  done
  [ -d "$gd/rebase-merge" ] || [ -d "$gd/rebase-apply" ] && { echo "rebase in progress"; return; }
  [ -n "$(git -C "$p" status --porcelain)" ] && { echo "dirty tree"; return; }
  return 0
}

# "behind ahead" of branch $1 relative to master
divergence() { git rev-list --left-right --count "master...refs/heads/$1" | tr '\t' ' '; }

queue_pop() { tail -n +2 "$QUEUE" > "$QUEUE.tmp" && mv "$QUEUE.tmp" "$QUEUE"; [ -s "$QUEUE" ] || rm -f "$QUEUE"; }

conflict_exit() {
  echo "integrate: waiting on master: $1" >&2
  git diff --name-only --diff-filter=U | sed 's/^/  conflict: /' >&2
  echo "integrate: resolve (keep the worktree branch's changes, no work loss), git add, then --resume; or --abort" >&2
  exit 3
}

# finish the merge of $1 already in progress in master: gate, commit, dequeue
finish_merge() {
  local br=$1 log
  [ -z "$(git diff --name-only --diff-filter=U)" ] || conflict_exit "unresolved merge of $br"
  if ! git diff --quiet || [ -n "$(git ls-files --others --exclude-standard)" ]; then
    die 3 "unstaged or untracked changes after resolving $br; git add the resolved files, then --resume"
  fi
  log=$(mktemp)
  if ! (cd "$MAIN" && eval "$GATE") >"$log" 2>&1; then
    tail -n 40 "$log" >&2; rm -f "$log"
    die 3 "gate failed for merge of $br (merge kept in master; fix, git add, then --resume; or --abort)"
  fi
  rm -f "$log"
  git commit -q -m "Merge branch '$br'"
  echo "merged $br -> $(git rev-parse --short HEAD)"
  queue_pop
}

process_queue() {
  while [ -s "$QUEUE" ]; do
    local br
    br=$(head -n1 "$QUEUE")
    if [ -e "$GITDIR/MERGE_HEAD" ]; then
      finish_merge "$br"
      continue
    fi
    if ! git merge --no-ff --no-commit -q "refs/heads/$br" >/dev/null 2>&1; then
      [ -n "$(git diff --name-only --diff-filter=U)" ] || die 1 "git merge $br failed without conflicts"
      conflict_exit "merge of $br"
    fi
    finish_merge "$br"
  done
}

rebase_idle() {
  local p br reason behind ahead
  while IFS=$'\t' read -r p br; do
    if [ "$br" = "(detached)" ]; then echo "skip   $p: detached HEAD"; continue; fi
    if reason=$(rebase_block "$p") && [ -n "$reason" ]; then echo "skip   $p ($br): $reason"; continue; fi
    read -r behind ahead < <(divergence "$br")
    if [ "$ahead" -gt 0 ]; then echo "skip   $p ($br): $ahead commit(s) not in master"; continue; fi
    if [ "$behind" -eq 0 ]; then echo "ok     $p ($br): up to date"; continue; fi
    if git -C "$p" rebase -q master >/dev/null 2>&1; then
      echo "rebase $p ($br): fast-forwarded $behind commit(s)"
    else
      git -C "$p" rebase --abort 2>/dev/null || true
      die 1 "rebase of $p ($br) failed and was aborted"
    fi
  done < <(list_worktrees)
}

preflight() {
  [ "$(git symbolic-ref --short HEAD)" = master ] || die 2 "master is not checked out"
  [ -z "$(git status --porcelain)" ] || die 2 "master has uncommitted or untracked files"
  for f in MERGE_HEAD CHERRY_PICK_HEAD REVERT_HEAD; do
    [ ! -e "$GITDIR/$f" ] || die 2 "$f present in master"
  done
  [ -d "$GITDIR/rebase-merge" ] || [ -d "$GITDIR/rebase-apply" ] && die 2 "rebase in progress in master"
  [ ! -e "$QUEUE" ] || die 2 "integration already in progress: --resume or --abort"
  return 0
}

# one row of the plan tree: $1 connector, $2 branch, $3 step, $4 detail, $5 colour, $6 status text
tree_row() {
  printf '%s%-14s %-6s %-16s %b%s%b\n' "$1" "$2" "$3" "$4" "$5" "$6" "$c_off"
}

plan() {
  local p br reason behind ahead files rstat rtext conn cont i=0 ntot n_merge=0 n_conf=0 n_reb=0 line
  local -a wts
  mapfile -t wts < <(list_worktrees)
  ntot=${#wts[@]}
  printf '%bintegrate%b  master %s  %b· dry run%b\n' "$c_b" "$c_off" "$(git rev-parse --short master)" "$c_dim" "$c_off"
  [ "$ntot" -gt 0 ] || { echo "  no linked worktrees"; return; }
  for line in "${wts[@]}"; do
    i=$((i+1))
    if [ "$i" -eq "$ntot" ]; then conn='└─ '; cont='   '; else conn='├─ '; cont='│  '; fi
    IFS=$'\t' read -r p br <<<"$line"
    if [ "$br" = "(detached)" ]; then
      tree_row "$conn" "${p##*/}" "" "detached HEAD" "$c_dim" "○ skipped"
      continue
    fi
    read -r behind ahead < <(divergence "$br")
    if [ "$ahead" -gt 0 ]; then
      n_merge=$((n_merge+1))
      if files=$(git merge-tree --write-tree --name-only master "refs/heads/$br" 2>/dev/null); then
        tree_row "$conn" "$br" merge "$ahead commit(s)" "$c_ok" "✓ clean"
      else
        n_conf=$((n_conf+1))
        files=$(printf '%s\n' "$files" | sed -n '2,/^$/p' | sed '/^$/d' | paste -sd' ' -)
        tree_row "$conn" "$br" merge "$ahead commit(s)" "$c_bad" "✗ conflict: $files"
      fi
    else
      tree_row "$conn" "$br" merge "none" "$c_dim" "– nothing to merge"
    fi
    if reason=$(rebase_block "$p") && [ -n "$reason" ]; then
      rstat=$c_warn rtext="⚠ $reason"
    elif [ "$ahead" -gt 0 ]; then
      rstat=$c_dim rtext="○ pending, after merge"
    elif [ "$behind" -gt 0 ]; then
      rstat=$c_ok rtext="✓ eligible"; n_reb=$((n_reb+1))
    else
      rstat=$c_dim rtext="– up to date"
    fi
    tree_row "$cont" "" rebase "$behind behind" "$rstat" "$rtext"
  done
  if [ "$n_conf" -gt 0 ]; then
    printf '\n%b%d conflict(s)%b · %d merge(s) · %d rebase(s) eligible · %b--apply%b to act\n' \
      "$c_bad" "$n_conf" "$c_off" "$n_merge" "$n_reb" "$c_b" "$c_off"
  else
    printf '\n%bno conflicts%b · %d merge(s) · %d rebase(s) eligible · %b--apply%b to act\n' \
      "$c_ok" "$c_off" "$n_merge" "$n_reb" "$c_b" "$c_off"
  fi
}

mode=${1:-dry-run}
[ "$(git rev-parse --show-toplevel)" = "$MAIN" ] || die 2 "run from the master worktree ($MAIN)"
cd "$MAIN"

case "$mode" in
  dry-run|"")
    [ -e "$QUEUE" ] && die 2 "integration in progress: --resume or --abort"
    plan ;;
  --apply)
    preflight
    list_worktrees | while IFS=$'\t' read -r p br; do
      [ "$br" = "(detached)" ] && continue
      read -r _ ahead < <(divergence "$br")
      [ "$ahead" -gt 0 ] && echo "$br"
    done > "$QUEUE" || true
    [ -s "$QUEUE" ] || rm -f "$QUEUE"
    if [ -e "$QUEUE" ]; then process_queue; fi
    rebase_idle ;;
  --resume)
    [ -e "$QUEUE" ] || die 2 "no integration in progress"
    process_queue
    rebase_idle ;;
  --abort)
    [ -e "$GITDIR/MERGE_HEAD" ] && git merge --abort
    rm -f "$QUEUE"
    echo "integrate: aborted" ;;
  *) die 2 "unknown mode: $mode (dry-run | --apply | --resume | --abort)" ;;
esac
