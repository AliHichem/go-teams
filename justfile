set shell := ["bash", "-euo", "pipefail", "-c"]

bin := "bin/go-teams"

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
