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

# Build and install the binary for the end user (~/.local/bin; PREFIX overrides)
install:
    @./install.sh install

# Remove the installed binary
uninstall:
    @./install.sh uninstall

# Pack the release binary (+ README + CHANGELOG + app icon/desktop entry) into dist/go-teams-<version>-<target>.tar.gz with a .sha256
dist: build
    #!/usr/bin/env bash
    set -euo pipefail
    version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)
    target=$(rustc -vV | sed -n 's/^host: //p')
    stage=$(mktemp -d)
    trap 'rm -rf "$stage"' EXIT
    mkdir -p dist "$stage/go-teams-$version-$target"
    cp target/release/go-teams README.md CHANGELOG.md assets/go-teams.svg assets/go-teams.png assets/go-teams.desktop "$stage/go-teams-$version-$target/"
    tar -czf "dist/go-teams-$version-$target.tar.gz" -C "$stage" "go-teams-$version-$target"
    (cd dist && sha256sum "go-teams-$version-$target.tar.gz" > "go-teams-$version-$target.tar.gz.sha256")
    echo "dist/go-teams-$version-$target.tar.gz"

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
