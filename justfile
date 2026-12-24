set shell := ["bash", "-euo", "pipefail", "-c"]

bin := "bin/go-teams"
rs-bin := "rust/target/release/go-teams"

# List recipes
default:
    @just --list

# Build the binary into bin/
build:
    mkdir -p bin
    go build -o {{bin}} ./cmd/go-teams

# Build, then run the live TUI. Extra args go to the binary: just run -print
run *args: build
    ./{{bin}} {{args}}

# Vet and test every package
check:
    go vet ./...
    go test ./...

# Build the Rust binary into rust/target/release/
rs-build:
    cargo build --manifest-path rust/Cargo.toml --release

# Build, then run the Rust live TUI. Extra args go to the binary: just rs-run -print
rs-run *args: rs-build
    ./{{rs-bin}} {{args}}

# Test the Rust crate
rs-check:
    cargo test --manifest-path rust/Cargo.toml
