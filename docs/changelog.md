# Changelog

## [Unreleased]

### Added

- Opt-in setting `agents.claude_skip_permissions` (Settings → Agents, under Claude Code)
  starts Claude Code with `--dangerously-skip-permissions`. Off by default.

### Fixed

- New agents, tabs, splits and windows open in the current pane's directory, including
  with shells that do not report it (zsh and bash outside Apple Terminal).
- Resuming an agent session in a split uses the session's directory.
- Starting Delphin from a directory other than `/` or `$HOME` opens a tab there.

### Changed

- A folder requested at launch (command line or Finder) opens as a tab alongside the
  restored session.
