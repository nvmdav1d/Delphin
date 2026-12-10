# Delphin

A native macOS GPU-accelerated terminal emulator written in Rust with [GPUI](https://www.gpui.rs/) and `alacritty_terminal`, built for multi-window workflows, coding agents, and inline media.

## Features

- **GPU-Accelerated Rendering**: Metal-backed GPUI `TerminalElement` with damage-driven rendering, trailing-space shaping trim, ligatures, cursor styles (`beam`, `block`, `underline`), and `Cmd+Hover` URL & file link detection.
- **Multi-Window & Tab Tear-Off**: Drag tabs to reorder or tear them out into a brand-new window with live PTYs and split trees intact (`⌘N`, `⌘⇧N`, Merge All Windows).
- **Split Panes & Quick Terminal**: Nested vertical/horizontal splits with 1:1 divider dragging, double-click reset, keyboard resize (`⌃⌘Arrows`), pane zoom (`⌘⇧↩`), and an always-on-top slide-down Quick Terminal (`⌥D`) with drag-to-resize.
- **Coding Agent Integration**:
  - Automatic process-group detection + hook integration (`delphin-notify`) for **Antigravity (`agy`)**, **Claude Code**, **Codex**, **Gemini CLI**, and **OpenCode**.
  - Live **5-hour subscription limit remaining** & reset countdown in the statusbar and sidebar (via `agy usage --json`), plus live context-window fill, token burn, and session resume.
  - Native macOS notifications with click-to-focus across windows, Dock badge counts, live tool-name badges, and `⌘⇧J` Jump to Next Waiting Agent.
- **Inline Images & Animated GIFs**:
  - Supports **iTerm2 `OSC 1337;File=inline=1`** and **Kitty Graphics Protocol (`APC G`)** with chunking, zlib decompression, and 0%-idle-CPU animated GIF playback.
  - Embed images/GIFs via `delphin-notify --img <path>`, `⌘⇧I`, or **Option+Drop** (normal drag-and-drop shell-escapes file paths).
  - Optional animated GIF/image background wallpaper with configurable opacity.
- **Hot-Reloaded TOML Config & Settings UI**: Edit `~/.config/delphin/config.toml` directly or via the in-app Settings UI (`⌘,`) with comment-preserving `toml_edit` writes, bundled & custom themes, custom shell widgets, and live keybind recording with conflict detection.

## Workspace Layout

- `crates/delphin` — Main GPUI desktop app (multi-window workspace, pane tree, overlays, settings, widgets)
- `crates/term` — `alacritty_terminal` PTY backend, OSC/APC parser, inline graphics/GIF decoder, GPUI `TerminalView`
- `crates/agents` — Foreground process-group detection, hook payload parser & installers, `AgentRegistry`, `agy` usage & 5h quota tracker
- `crates/config` — TOML schema, bundled themes, comment-preserving editor, file watcher
- `crates/ipc` — Unix domain socket IPC server & client
- `crates/macos` — Native macOS notifications, Dock badge, Carbon global hotkey, Finder service, vibrancy
- `crates/delphin-notify` — Fast zero-async CLI binary invoked by agent hooks and `--img`

## Build & Run

Requires macOS with Rust (`cargo`) and Xcode Command Line Tools.

```sh
# Run unit & e2e tests
cargo test --workspace

# Build release binaries (delphin + delphin-notify)
cargo build --release

# Package and ad-hoc sign target/release/Delphin.app
sh ./scripts/bundle-macos.sh
open target/release/Delphin.app
```

## Key Shortcuts

| Action | Shortcut |
| --- | --- |
| Command Palette | `⌘P` or `⌘⇧P` |
| Agent Launcher | `⌘⇧A` |
| Jump to Next Waiting Agent | `⌘⇧J` |
| Toggle Agent & Widget Sidebar | `⌘⇧S` |
| Quick Terminal | `⌥D` |
| New Tab / New Window | `⌘T` / `⌘N` |
| Detach Tab to New Window | `⌘⇧N` |
| Split Vertically / Horizontally | `⌘D` / `⌘⇧D` |
| Resize Split Pane | `⌃⌘←/→/↑/↓` |
| Embed Image / GIF | `⌘⇧I` |
| Find / Clear Scrollback | `⌘F` / `⌘K` |
| Settings | `⌘,` |
