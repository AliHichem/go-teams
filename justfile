set shell := ["bash", "-euo", "pipefail", "-c"]

bin := "target/release/go-teams"

# List recipes
default:
    @just --list

# Build the binary into target/release/
build:
    cargo build --release

# Build, then run the live TUI. Extra args go to the binary: just run -print
run *args: build
    ./{{bin}} {{args}}

# Test the crate (unit + integration)
test:
    cargo test

# Rebase the current worktree branch onto master
rebase branch="master":
    git rebase {{ branch }}

# Merge committed worktree branches into master and rebase idle worktrees (dry run unless --apply)
# Usage: just integrate [--apply|--resume|--abort]
integrate *args:
    @scripts/git/integrate-worktrees.sh {{ args }}
