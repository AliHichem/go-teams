# Routing

ARCHITECTURE | .agent/ARCHITECTURE.md (packages, data flow)
CONVENTIONS | .agent/CONVENTIONS.md (Go style, checks)
ENTRY | cmd/go-teams/main.go (flags, -print mode)
BUILD | justfile (build, run, check recipes; binary goes to bin/, ignored by .gitignore)
DISCOVERY | internal/discover/discover.go (process scan, terminal map, --restore argv fallback) ; polling in internal/feed/feed.go
SOURCES | .agent/context/SOURCES.md (process scan, transcripts, peers registry, dead ends) ; only when editing internal/discover, internal/feed, internal/sessions or peers code
MIGRATION | .agent/context/MIGRATION-PEERS.md (decisions, steps) ; only when replacing the process scan with the peers registry
MODEL | internal/model/model.go (Fold: agent keys, names)
STATE | internal/status/status.go (working / waiting / idle)
TUI | internal/tui/tui.go package doc (layout, keys) ; then the function you edit
LANES | internal/board/board.go
AVATARS | internal/tui/avatars/README.md
NOTES | README.md is a title only; nothing to route
