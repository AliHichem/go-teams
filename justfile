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

# Test the crate
check:
    cargo test
