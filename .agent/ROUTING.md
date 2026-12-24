# Routing

ARCHITECTURE | .agent/ARCHITECTURE.md (packages, data flow)
CONVENTIONS | .agent/CONVENTIONS.md (Go style, checks)
ENTRY | cmd/go-teams/main.go (flags, -print mode)
DISCOVER | internal/discover/discover.go (process scan: which omp processes are sessions, transcript path from --restore)
SOURCES | .agent/context/SOURCES.md (work log, transcripts, peers registry, dead ends) ; only when editing internal/feed, internal/sessions, internal/worklog or peers code
MIGRATION | .agent/context/MIGRATION-PEERS.md (open decisions, steps) ; only when removing the work log or reshaping internal/model
TUI | internal/tui/tui.go package doc (layout, keys) ; then the function you edit
LANES | internal/board/board.go
STATE | internal/status/status.go (working / waiting / idle)
AVATARS | internal/tui/avatars/README.md
NOTES | README.md is a title only; nothing to route
