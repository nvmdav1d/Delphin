# Delphin Launch Copy & Awesome-List PRs

---

## 1. Hacker News (`Show HN`)

### Title
```
Show HN: Delphin – Native macOS GPU terminal in Rust/GPUI for coding agents
```

### Author First Comment
> Hey HN — I built Delphin, a native macOS terminal emulator written in Rust using Zed's GPUI (`Metal`) and `alacritty_terminal`.
>
> **Why I built it:**
> Most of my day now is running 3–5 CLI coding agents in parallel (Claude Code, Antigravity/`agy`, OpenCode, Codex, Gemini CLI). In standard terminals, you lose track of which tab is waiting for approval, how much of your 5-hour subscription quota is left, or which pane just finished a long build.
>
> **Architecture & performance choices:**
> - **Pure native Rust + Metal, zero Electron/WebView:** Everything is compiled Rust (`delphin` + `delphin-notify` synchronous hook CLI with no async runtime) backed by GPUI's Metal renderer and `alacritty_terminal`.
> - **Damage-driven Metal rendering (~0% idle CPU):** Frames only repaint on coalesced PTY `Wakeup` events or user input, with a per-row `ShapedLine` cache, trailing-space trimming before CoreText `shape_line`, and a shared thread-local `PrepaintScratch` buffer.
> - **Memory hygiene:** On Apple M3, `ps -o rss` sits around ~116 MB (~152 MB physical footprint including macOS's Metal swapchain/atlas floor, ~27 MB Rust heap). Closed tabs explicitly drop GPU textures via `window.drop_image` and trigger `malloc_zone_pressure_relief`.
> - **Agent-aware UX:** Foreground process-group inspection + lightweight Unix socket hooks (`delphin-notify`) power live tool badges, native click-to-focus notifications, `⌘⇧J` (Jump to Next Waiting Agent), and incremental byte-offset `transcript.jsonl` parsing for 5-hour quota & context-window bars.
>
> **Current caveats:** Apple Silicon (`arm64`, macOS 13+) only for now, and the beta `.dmg` is ad-hoc signed (not yet Apple Developer notarized, so Gatekeeper requires `xattr -cr /Applications/Delphin.app` on first launch).
>
> Repo: https://github.com/nvmdav1d/Delphin
> Happy to answer questions about GPUI, CoreText text shaping, or PTY/hook design!

---

## 2. Reddit

### `r/ClaudeAI` — Agent Workflow & Quota Focus
**Title:**
```
I built a fast native Mac terminal with live 5-hour quota tracking, context-window bars, and ⌘⇧J to jump straight to whichever agent is waiting on you
```
**Body:**
> If you run multiple Claude Code / OpenCode / Codex / Antigravity sessions at once, you probably know the pain of tab-hunting to find which agent is sitting on an approval prompt or wondering how close you are to your 5-hour limit.
>
> I built **Delphin** (open source, Rust + Metal GPU) to solve this:
> - **Live 5-hour quota & context-window bar:** Tracks your remaining 5h limit, reset countdown, and context-window fill right in the statusbar and sidebar—plus one-click session resume.
> - **`⌘⇧J` Jump to Waiting Agent:** Native notifications + Dock badge + a single shortcut that jumps across tabs and windows straight to whichever agent needs approval.
> - **Fast & responsive:** Metal GPU rendering with ~0% idle CPU, nested split panes (`⌘D`), slide-down Quick Terminal (`⌥D`), and inline images/GIFs (iTerm2 + Kitty protocols).
>
> **Install (Apple Silicon, macOS 13+):**
> ```sh
> brew tap nvmdav1d/delphin https://github.com/nvmdav1d/Delphin
> brew install --cask nvmdav1d/delphin/delphin
> # Note: beta is ad-hoc signed; if Gatekeeper blocks first launch:
> xattr -cr /Applications/Delphin.app
> ```
> GitHub: https://github.com/nvmdav1d/Delphin

---

### `r/rust` — GPUI / Metal / Memory Hygiene Focus
**Title:**
```
Delphin: A native macOS GPU terminal built with Rust, GPUI, and alacritty_terminal (~0% idle CPU)
```
**Body:**
> I've been building **Delphin**, a native macOS terminal emulator in Rust on top of `gpui` (0.3, Metal backend) and `alacritty_terminal` (0.25), designed for multi-window workflows and parallel coding-agent CLIs.
>
> A few Rust/GPUI engineering details that might be interesting:
> - **Damage-driven Metal rendering (~0% idle CPU):** Frames only repaint on coalesced PTY `Wakeup` events or user input, while animated GIF playback uses a channel-driven ticker that sleeps completely when no GIF is visible.
> - **Text shaping fast path:** Before calling CoreText `shape_line`, `TerminalView` trims trailing invisible spaces (adjusting `TextRun` bounds), caches `ShapedLine` per row hash, and reuses a thread-local `PrepaintScratch` buffer across panes.
> - **Zero-async hook CLI:** `delphin-notify` is a synchronous Rust CLI talking over a Unix domain socket (`crates/ipc`) so agent lifecycle hooks add near-zero latency.
> - **Memory measurements (`footprint`):** ~152 MB physical footprint (~116 MB RSS, 27 MB `Malloc Small` Rust heap, ~107 MB macOS Metal/IOSurface floor). Closing tabs drains GPU textures via `window.drop_image` and calls `malloc_zone_pressure_relief`.
>
> Repo & benchmarks: https://github.com/nvmdav1d/Delphin

---

## 3. X / Twitter (2-Tweet Thread for the 15s Demo Video)

**Tweet 1 (attach `assets/demo.gif` or `.mp4`):**
```
I built Delphin — a native macOS Metal GPU terminal in Rust + GPUI for running coding agents in parallel.

• Live 5h quota & context-window bar
• ⌘⇧J jumps straight to whichever agent is waiting for approval
• ~0% idle CPU, nested splits, slide-down Quick Terminal (⌥D)

Open source ↓
```

**Tweet 2 (reply to Tweet 1):**
```
Zero Electron, zero WebView.

Install on Apple Silicon (macOS 13+):
brew tap nvmdav1d/delphin https://github.com/nvmdav1d/Delphin
brew install --cask nvmdav1d/delphin/delphin

Repo + DMG + benchmarks: https://github.com/nvmdav1d/Delphin
```

---

## 4. "Awesome" List PR Snippets

### `awesome-macos` (Terminal / Developer Tools)
```markdown
- [Delphin](https://github.com/nvmdav1d/Delphin) - Native Metal GPU terminal in Rust/GPUI (~0% idle CPU) built for parallel coding agents, live 5-hour quota tracking, and inline media. (Free, Open Source)
```

### `awesome-rust` (Applications / Terminal Emulators)
```markdown
- [Delphin](https://github.com/nvmdav1d/Delphin) - Native macOS GPU-accelerated terminal emulator built with GPUI and `alacritty_terminal`, featuring coding-agent orchestration and inline Kitty/iTerm2 graphics.
```

### `awesome-terminal` / `terminals-are-sexy`
```markdown
- [Delphin](https://github.com/nvmdav1d/Delphin) - Native macOS terminal in Rust + GPUI with ~0% idle CPU, tear-off tabs, split panes, inline GIFs, and live coding-agent status & quota tracking.
```
