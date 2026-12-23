# Changelog

All notable changes to go-teams are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
uses [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0] - 2026-12-23

Go prototype: the board layout and live tailing that every later release
keeps.

### Added

- Go skeleton with work-log input and session tailers (tail follows
  appends and replacement, inode-reuse limit noted).
- Live TUI (bubbletea) with a kanban board mode and agent live status.
- Three-pane board layout under the kanban, refined to match the
  reference layout: chat-style board as default with footer.
- DiceBear avatars and coloured chat; avatars also in the kanban.

### Fixed

- Roster-based agent status (instead of ad-hoc per-session guesses).
- Chat colours render.
