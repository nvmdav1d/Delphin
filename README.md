# Delphin

**A native macOS Metal GPU terminal written in Rust + GPUI (`~0%` idle CPU) built for parallel coding agents** — Antigravity (`agy`), Claude Code, Codex, Gemini CLI, and OpenCode.

**[Website](https://nvmdav1d.github.io/Delphin/)** · **[Download DMG (`Delphin-macos-arm64.dmg`)](https://github.com/nvmdav1d/Delphin/releases/latest/download/Delphin-macos-arm64.dmg)** · **[All Releases](https://github.com/nvmdav1d/Delphin/releases)**

<p align="center">
  <img src="assets/demo.gif" alt="Delphin Agent Workflow Demo" width="840" />
</p>

## Installation (Apple Silicon · macOS 13+)

**Homebrew (recommended):**

```sh
brew tap nvmdav1d/delphin https://github.com/nvmdav1d/Delphin
brew install --cask nvmdav1d/delphin/delphin
```

**Direct Download:**

Download [`Delphin-macos-arm64.dmg`](https://github.com/nvmdav1d/Delphin/releases/latest/download/Delphin-macos-arm64.dmg), open it, and drag **Delphin.app** into **Applications**.

> [!NOTE]
> **Gatekeeper (Ad-Hoc Signed Beta):** Delphin is currently ad-hoc signed rather than Apple Developer notarized. If macOS blocks the first launch, clear the quarantine attribute once:
> ```sh
> xattr -cr /Applications/Delphin.app
> ```
> I am also happy I got my first start which wasn't me woo hoo and another one

### Why Developers Switch to Delphin

- **Live 5-Hour Quota & Context-Window Tracking:** Monitor your 5-hour subscription limit remaining, reset countdown, weekly quota, and live context-window fill for **Antigravity (`agy`)**, **Claude Code**, and **OpenCode** directly in the statusbar and sidebar—plus one-click session resume.
- **`⌘⇧J` Jump to Waiting Agent + Native Alerts:** Automatic process-group & hook detection (`delphin-notify`) shows live tool badges, updates the Dock badge, fires native click-to-focus notifications, and lets you jump straight to whichever agent is waiting for approval with `⌘⇧J`.
- **Metal-Accelerated Rust/GPUI Performance:** Zero Electron or WebView overhead—damage-driven Metal rendering keeps idle CPU at `~0%`, with a `~116 MB` RSS (`~152 MB` physical footprint) and a **27 MB** Rust heap.

## Why Delphin? (Comparison vs. iTerm2 & macOS Terminal.app)

| Category | **Delphin** | **iTerm2** | **macOS Terminal.app** |
| --- | --- | --- | --- |
| **Rendering Engine** | Metal GPU via Rust + GPUI (`alacritty_terminal`) | Metal (optional) / Objective-C AppKit | CoreGraphics (CPU) |
| **Idle CPU Usage** | **~0%** (damage-driven wakeups; GIF ticker sleeps when idle) | Low (timer/poll overhead with badges & statusbar) | ~0% |
| **Text Shaping Optimization** | Batched `ShapedLine` runs + trailing-space trim + reused scratch buffers | Glyph atlas caching | Standard CoreText per line |
| **Ligatures & Font Zoom** | Native ligatures + live per-window zoom (`⌘=`/`⌘-`/`⌘0`) | Yes | No ligatures |
| **Multi-Window & Tab Tear-Off** | Drag tabs to reorder, tear off into a new window, or drop back into another window's tab bar (live PTYs preserved) | Yes | Yes |
| **Split Panes** | Nested vertical/horizontal, 1:1 divider drag, double-click reset, keyboard resize (`⌃⌘Arrows`), maximize (`⌘⇧↩`) | Yes | Basic horizontal split only |
| **Slide-Down Quick Terminal** | Built-in (`⌥D`, Carbon hotkey — no Accessibility permission required) + drag-to-resize | Hotkey Window (setup required) | No |
| **Inline Images & Animated GIFs** | **Both** iTerm2 `OSC 1337` **and** Kitty Graphics Protocol (`APC G`, chunked + zlib), animated GIFs, Option+Drop embed, `delphin-notify --img` | iTerm2 `OSC 1337` only | No |
| **Animated GIF / Image Wallpaper** | Built-in (with configurable opacity) | Static image only | Static image only |
| **Coding Agent Integration** | Native detection + hooks for **Antigravity (`agy`)**, **Claude Code**, **Codex**, **Gemini CLI**, **OpenCode**; live tool badges, Dock badge, Jump to Waiting (`⌘⇧J`) | No | No |
| **5h Subscription Quota & Context** | Live **5-hour limit remaining**, reset countdown, weekly quota, context-window bar, and session resume | No | No |
| **Statusbar & Sidebar Widgets** | Built-in CPU, Memory (with process breakdown), Git, Clock, `agy` Usage + custom shell `[[widget]]`s | Status bar components (Python API for custom) | No |
| **Instant Replay & Paste History** | Built-in (`⌘⌥R`, `⌘⇧H`) + Command Snippets (`⌘⇧K`) + Copy Last Output (`⌘⌥C`) | Instant Replay & Paste History | No |
| **Configuration** | Human-editable `~/.config/delphin/config.toml` (hot-reloaded) **and** in-app Settings UI (`⌘,`) with comment-preserving `toml_edit` | Binary plist + Preferences UI | Binary plist + Preferences UI |
| **Open Source / Stack** | Rust (memory-safe, zero Electron/WebView) | Objective-C | Closed source |

## Memory Usage & Footprint Benchmark

Measured directly on **Apple M3 (macOS 27.2.1)** using `ps -o rss` and macOS `footprint` (the same physical-footprint metric shown in Activity Monitor's Memory column):

| Metric | **Delphin** (1 tab / 7 tabs) | **macOS Terminal.app** (CPU) | **iTerm2** |
| --- | --- | --- | --- |
| **Physical Footprint (`footprint`)** | **~152 MB** (Metal surfaces + heap) | 123 MB | ~150–300 MB\* |
| **Resident Memory (RSS)** | **~116 MB** (`ps -o rss`) | ~40 MB | ~120–250 MB\* |
| **Rust Heap (`Malloc Small`)** | **27 MB** | — | — |
| **Metal GPU Surfaces (`IOSurface` + graphics)** | **~107 MB** (Retina `IOSurface` + Metal atlas + `IOAccelerator`) | CPU-rendered | Metal GPU (when enabled) |

\* _iTerm2 memory varies with Metal renderer, Python runtime, and scrollback; Electron-based terminals typically use 350–700+ MB._

### Breakdown of Delphin's ~152 MB Physical Footprint (`footprint <pid>`)

- **27 MB** — Application heap (`Malloc Small`: `alacritty_terminal`, CoreText, GPUI, agent registry, widgets, themes)
- **~107 MB** — macOS Metal / GPU graphics floor (`57 MB` Retina `IOSurface` swapchain + `43 MB` Metal glyph/image atlas & shaders + `6.6 MB` `IOAccelerator`)
- **4.6 MB** — Thread stacks
- **~13 MB** — Loaded libraries, CoreUI, `CoreAnimation`, and static data
- **Memory hygiene**: Shared thread-local `PrepaintScratch` buffer (with oversized-line shrinking), compact single-string Instant Replay frames, 48-hour bounded transcript caching, GPU texture eviction on tab close, and periodic/on-close `malloc_zone_pressure_relief` (`MADV_FREE`).

Reproduce on your own Mac:

```sh
PID=$(pgrep -n delphin)
ps -o pid,rss,%cpu,comm -p "$PID"
footprint "$PID" | head -n 16
```

## Performance & Architecture Highlights

- **Pure native Rust + Metal**: Compiled Rust with Metal GPU rendering via GPUI and `alacritty_terminal` — no Electron, Chromium, or WebView overhead.
- **Damage-driven rendering (~0% idle CPU)**: Frames are only repainted on coalesced PTY `Wakeup` events or user input, with a per-row `ShapedLine` cache to avoid redraw storms. Animated GIF playback uses a channel-driven ticker that sleeps completely whenever no animated GIF is visible on screen.
- **Fast text shaping**: Invisible trailing spaces on terminal rows are trimmed (with `TextRun` bounds adjusted) before CoreText `shape_line`, and `PrepaintScratch` reuses row buffers across frames to avoid per-frame reallocations.
- **Zero-overhead hot paths**: `HOME`/`USER` lookups, bundled themes (`OnceLock`), `Config`, and normalized keybind strings are cached (no per-frame env syscalls or TOML re-parses), while hardware, `proc_pidpath`, git worktree, and custom shell widget polling all run off the UI thread.
- **Instant hook CLI (`delphin-notify`)**: A synchronous Rust CLI with no async runtime, keeping coding-agent hook latency near zero over a Unix domain socket and acting as a no-op outside Delphin.
- **Incremental transcript tracking**: `agy` usage parsing seeks from the last byte offset of `transcript.jsonl` rather than re-reading full logs, while live 5-hour quota checks run off the UI thread.

## Features

- **GPU-Accelerated Terminal**: Metal-backed GPUI `TerminalElement`, ligatures, cursor styles (`beam`, `block`, `underline`), snappy 4px text selection, and `Cmd+Hover` URL & file link detection.
- **Multi-Window & Tab Tear-Off**: Drag tabs to reorder or tear them out into a brand-new window with live PTYs and split trees intact (`⌘N`, `⌘⇧N`, Merge All Windows).
- **Split Panes & Quick Terminal**: Nested vertical/horizontal splits with 1:1 divider dragging, double-click reset, keyboard resize (`⌃⌘Arrows`), pane zoom (`⌘⇧↩`), and an always-on-top slide-down Quick Terminal (`⌥D`) with drag-to-resize.
- **Coding Agent Integration**:
  - Automatic foreground process-group + child-process detection and hook/plugin integration (`delphin-notify`) for **Antigravity (`agy`)**, **Claude Code**, **OpenCode** (v2 plugin), **Codex**, and **Gemini CLI**.
  - Full usage, session cost, context-window fill, and session resume parity across **`agy`**, **Claude Code**, and **OpenCode**, plus live **5-hour subscription limit remaining** & reset countdown in the statusbar and sidebar.
  - Native macOS notifications with click-to-focus across windows, Dock badge counts, live tool-name badges, and `⌘⇧J` Jump to Next Waiting Agent.
- **macOS Native & Finder Integration**:
  - **Finder Sync Extension (`DelphinFinder.appex`)**: Right-click **blank space inside any folder**, select a file/folder, or click the Finder toolbar button for **Open in Delphin** and **New Delphin Window Here** (`delphin://` URL routing).
  - **Finder Services, Quick Action & Dock Drop**: Supports **Services**, **Open With → Delphin**, and dragging folders onto the Dock icon.
  - **First-Launch Setup Wizard**: Guided 4-step onboarding for macOS permissions (Notifications, Full Disk Access, Finder registration), live theme/font preview, and selective coding-agent harness installation.
- **Live Sparklines & Custom Widgets**: Built-in CPU & Memory sparklines, Git status, Clock, and custom shell `[[widget]]` panels with a cleaner sidebar overview and detail inspector.
- **Inline Images & Animated GIFs**:
  - Supports **iTerm2 `OSC 1337;File=inline=1`** and **Kitty Graphics Protocol (`APC G`)** with chunking, zlib decompression, and 0%-idle-CPU animated GIF playback.
  - Embed images/GIFs via `delphin-notify --img <path>`, `⌘⇧I`, or **Option+Drop** (normal drag-and-drop shell-escapes file paths).
  - Optional animated GIF/image background wallpaper with configurable opacity.
- **Hot-Reloaded TOML Config & Settings UI**: Edit `~/.config/delphin/config.toml` directly or via the responsive in-app Settings UI (`⌘,`) with comment-preserving `toml_edit` writes, 16 bundled Light/Dark themes with adaptive semantic colors, custom themes & shell widgets, and live keybind recording with conflict detection.
- **Customizable Layouts, Chrome & Startup Scripts**: Switch one-click Layout Presets (`Balanced`, `Minimal`, `Agent Command Center`, `Zen Focus` `⌘⇧Z`), customize tab bar & statusbar items, pane gaps, corner radius, and compact density, and configure `[startup]` scripts (such as `fastfetch`) to run automatically on app open, new windows, or new tabs while keeping your interactive shell open.
- **Saved Workspace Layouts, Project Switcher & Fuzzy Shell History**: Save and relaunch multi-pane/tab workspace profiles (`⌘⇧L`), fuzzy-jump across git repositories with zero-subprocess branch detection (`⌘⇧O`), and search deduplicated `zsh`/`fish`/`bash` history off-thread (`⌃⌘R`).

## Workspace Layout

- `crates/delphin` — Main GPUI desktop app (multi-window workspace, pane tree, overlays, settings, widgets)
- `crates/term` — `alacritty_terminal` PTY backend, OSC/APC parser, inline graphics/GIF decoder, GPUI `TerminalView`
- `crates/agents` — Foreground process-group detection, hook payload parser & installers, `AgentRegistry`, `agy` usage & 5h quota tracker
- `crates/config` — TOML schema, bundled themes, comment-preserving editor, file watcher
- `crates/ipc` — Unix domain socket IPC server & client
- `crates/macos` — Native macOS notifications, Dock badge, Carbon global hotkey, Finder Services / Quick Action & permissions, vibrancy (`bundle/FinderSync` hosts `DelphinFinder.appex`)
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
| Command Palette | `⌘⇧P` |
| Project / Git Repo Switcher | `⌘⇧O` |
| Fuzzy Shell History | `⌃⌘R` |
| Workspace Layouts & Profiles | `⌘⇧L` |
| Toggle Zen Focus Mode | `⌘⇧Z` |
| Agent Launcher | `⌘⇧A` |
| Jump to Next Waiting Agent | `⌘⇧J` |
| Toggle Agent & Widget Sidebar | `⌘⇧S` |
| Quick Terminal | `⌥D` |
| New Tab / New Window | `⌘T` / `⌘N` |
| Detach Tab to New Window | `⌘⇧N` |
| Split Vertically / Horizontally | `⌘D` / `⌘⇧D` |
| Resize Split Pane | `⌃⌘←/→/↑/↓` |
| Switch Tabs 1–9 (Last Tab: 9) | `⌘1`–`⌘9` |
| Next / Previous Tab | `⌘}` / `⌘{` or `⌃⇥` / `⌃⇧⇥` |
| Embed Image / GIF | `Option+Drop` or `⌘⇧P` |
| Find / Clear Scrollback | `⌘F` / `⌘K` |
| Settings | `⌘,` |

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Licensed under either of the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), at your option.
