# Delphin — a fast, agent-aware macOS terminal (Rust + GPUI)

> Named after Delphin, the dolphin messenger of Greek myth. Fitting, since it carries messages between you and your agents.
>
> Identifiers: crate/binary `delphin`, bundle ID `dev.delphin.app`, config `~/.config/delphin/config.toml`, hook helper `delphin-notify`, env vars `DELPHIN_PANE_ID` / `DELPHIN_SOCK`.

A native macOS terminal emulator written in Rust on **GPUI** (Zed's GPU UI framework, Metal-backed). It has:
- **fish** as the default shell
- deep customization: TOML config with hot reload, plus an in-app settings UI
- macOS integration: menu bar, global-hotkey quick terminal, notifications, Finder service, Dock badge, vibrancy, light/dark mode
- **agent-aware panes** for `agy`, `claude`, `codex`, and `opencode`

Workspace: `proj/` is empty apart from your Obsidian vault `vault/delphin`. Toolchain: Rust 1.97.1, fish at `/opt/homebrew/bin/fish`, macOS 27.2, **Command Line Tools only (no full Xcode)**.

## User Review Required

> [!NOTE]
> **Builds without Xcode.** GPUI's `runtime_shaders` feature skips the `xcrun metal` build step, and the shaders compile from source at launch (a few ms, one time). Nothing else needs Xcode.

> [!NOTE]
> **GPUI comes from crates.io, not the Zed repo.** `gpui 0.3.0` and `gpui_platform 0.3.0` are published as standalone crates (repo `zed-industries/gpui`). That means no multi-GB Zed clone and no git pin, just a normal semver dependency. It is pre-1.0, so expect breaking changes when bumping minor versions.
>
> **How the Metal shaders work (checked in `gpui_platform_apple/build.rs`):** there are no precompiled `.metallib` files. The build script either calls `xcrun metal` (needs Xcode's Metal toolchain) or, with `runtime_shaders`, stitches the `.metal` source into the binary for Metal to compile at launch. We use `runtime_shaders`: no Xcode needed, and it costs a few ms once at startup.
>
> **Rust itself has no prebuilt crate binaries,** so GPUI is compiled once with your app. The first build takes roughly 2–4 min and is cached in `target/`. After that, rebuilds only recompile Delphin's own code, which takes seconds. Optionally add `sccache` to share the cache across projects.

> [!NOTE]
> **Scope is the MVP you picked**, plus the macOS integrations you selected. The quick terminal and Finder service are included because you ticked them. Search, URL detection, and session restore are deferred to milestone 2.

## Decisions

- **Agent hooks: ask once, then auto-install.** On first launch, Delphin finds which agents are installed and shows one consent dialog listing the files it will edit. If you accept, it backs up each file (`*.delphin-bak`) and merges in tagged entries. The choice is stored as `agents.hooks_consent` in config, so you're never asked again. To undo, use the palette actions "Install/Remove agent hooks".

> [!WARNING]
> **Quick-terminal hotkey is ⌥D.** A global hotkey takes the key away from every app, so ⌥D will no longer reach fish (`alt-d` = delete word forward) or type `∂` elsewhere. If that bothers you, rebind it under `quick_terminal.hotkey`.

---

## Architecture

```mermaid
flowchart TD
    subgraph App["delphin.app (GPUI, Metal)"]
        WS[Workspace window] --> Tabs --> Panes["Split tree of panes"]
        Panes --> TV[TerminalView element]
        WS --> Side["Agent sidebar"]
        WS --> Pal["Command palette / agent launcher"]
        WS --> Set["Settings UI"]
        QT["Quick-terminal panel"]
    end
    TV --> TE["term crate: alacritty_terminal Term + PTY event loop"]
    TE -->|spawns| Fish["fish -l (login shell)"]
    Fish --> Agents["agy / claude / codex / opencode"]
    Agents -->|hooks run| Notify["delphin-notify CLI"]
    Notify -->|"JSON over Unix socket $DELPHIN_SOCK"| IPC["ipc server"]
    IPC --> AS["AgentRegistry (per-pane state)"]
    TE -->|"foreground pgid + OSC 9/777/133, BEL"| AS
    AS --> Side
    AS --> MAC["macos crate: UNUserNotification, Dock badge"]
    CFG["config crate: TOML + notify watcher"] --> App
```

### Cargo workspace layout

```
proj/
├── Cargo.toml                 # workspace, gpui 0.3 from crates.io
├── crates/
│   ├── delphin/               # bin: app entry, workspace, tabs, splits, palette, settings UI
│   ├── term/                  # alacritty_terminal wrapper, PTY, TerminalView GPUI element
│   ├── agents/                # agent detection, state machine, registry, hook installers
│   ├── ipc/                   # Unix-socket server + shared message types (serde)
│   ├── config/                # schema, defaults, themes, hot reload
│   ├── macos/                 # objc2 bindings: notifications, dock, hotkey, services, vibrancy
│   └── delphin-notify/        # tiny bin called from agent hooks
├── assets/themes/*.toml       # bundled themes (e.g. Catppuccin, Tokyo Night, Gruvbox)
├── bundle/Info.plist, icon    # .app bundle (cargo-bundle)
└── vault/                     # untouched
```

---

## Proposed Changes

### Workspace root

#### [NEW] Cargo.toml
```toml
[workspace]
members = ["crates/*"]
resolver = "2"

[workspace.dependencies]
gpui = "0.3"
gpui_platform = { version = "0.3", features = ["runtime_shaders", "font-kit"] }
alacritty_terminal = "0.25"
serde = { version = "1", features = ["derive"] }
toml = "0.8"
notify = "6"            # config file watching
objc2 = "0.6"
objc2-app-kit = "0.3"
objc2-foundation = "0.3"
objc2-user-notifications = "0.3"
libc = "0.2"
anyhow = "1"
smol = "2"

[profile.release]
lto = "thin"
codegen-units = 1
strip = true
```

---

### `term`: terminal core

#### [NEW] crates/term/src/pty.rs
- Uses `alacritty_terminal::tty::new()` with `Shell { program: config.shell (default "/opt/homebrew/bin/fish", falling back to $SHELL), args: ["-l"] }`.
- Env: `TERM=xterm-256color`, `COLORTERM=truecolor`, `TERM_PROGRAM=delphin`, `DELPHIN_PANE_ID=<uuid>`, `DELPHIN_SOCK=<socket path>`.
- Runs on the alacritty `EventLoop` thread. Events are forwarded to GPUI through a channel: `Wakeup`, `Title`, `Bell`, `ChildExit`, `PtyWrite`.

#### [NEW] crates/term/src/terminal.rs
- `Terminal` entity holding `Arc<FairMutex<Term<Listener>>>`.
- Input: keystroke → bytes mapping, including Option-as-Meta, app cursor mode, and bracketed paste.
- Mouse reporting, selection, copy/paste, scrollback.
- Watches **OSC 133** (fish emits prompt marks), **OSC 7** (cwd), and **OSC 9 / OSC 777** (notifications from agents). It does this with a small pre-parser on the PTY byte stream, because alacritty ignores some of these sequences.

#### [NEW] crates/term/src/view.rs: `TerminalView` (custom GPUI `Element`)
- Batches cells into `ShapedLine` runs that share style. This is the same approach as Zed's `terminal_element.rs`, which is proven to be fast.
- Paints background rects and the cursor (block/beam/underline, with blink), and draws selection and underline/strikethrough decorations.
- Damage-driven: it only requests a frame when it gets a `Wakeup`, so idle CPU should stay around 0%.
- On resize, computes cols/rows from cell metrics and calls `pty.resize`.

---

### `config`: customization

#### [NEW] crates/config/src/lib.rs
`~/.config/delphin/config.toml`, watched with `notify`. Changes apply live without restarting.
```toml
shell = "/opt/homebrew/bin/fish"
theme = "catppuccin-mocha"        # or a path; auto-switch:
theme_light = "catppuccin-latte"  # used when macOS is in light mode
font = { family = "JetBrains Mono", size = 14, line_height = 1.2, ligatures = true }
cursor = { style = "beam", blink = true }
window = { opacity = 0.92, blur = true, padding = 10, titlebar = "transparent" }
scrollback = 10000
option_as_meta = "left"

[quick_terminal]
hotkey = "alt-d"
position = "top"
height = 0.4

[agents]
notify_on = ["needs_input", "done"]
notify_only_when_unfocused = true
long_command_seconds = 15           # notify when a normal command takes longer than this

[[keybind]]
keys = "cmd-shift-a"
action = "agent_launcher"
```
- Themes are TOML palettes (16 ANSI colours + fg/bg/cursor/selection). Bundled ones are embedded with `include_str!`, and user themes go in `~/.config/delphin/themes/`.

#### [NEW] crates/delphin/src/settings_ui.rs
- An in-app settings window (⌘,) built from GPUI elements, with sections for Appearance, Font, Shell, Keybinds, Agents, and Quick terminal.
- It **writes back to config.toml** using `toml_edit`, which keeps your comments and formatting. The file stays the single source of truth, and editing it by hand still works.

---

### `delphin`: app shell

#### [NEW] crates/delphin/src/main.rs, workspace.rs, tabs.rs, pane_tree.rs, palette.rs
- `Application::new().run(...)`: loads config, starts the IPC server, registers actions/keymap, sets up the native **menu bar** (`cx.set_menus`), and opens the window.
- Window options: transparent titlebar with tabs drawn in it, vibrancy through the `macos` crate, `WindowBackgroundAppearance::Blurred`.
- **Tabs** (⌘T, ⌘W, ⌘1–9, ⌘⇧[ ]) and a **split tree** (⌘D vertical, ⌘⇧D horizontal, ⌘⌥arrows to move focus, drag to resize).
- **Command palette** (⌘⇧P): fuzzy search over actions. **Agent launcher** (⌘⇧A): pick agy/claude/codex/opencode, choose new tab/split/current cwd, and it spawns `fish -c <agent>` in a new pane.
- Appearance observer: swaps between `theme` and `theme_light` when macOS changes appearance.

---

### `agents`: deep harness integration

The integration has two layers, so it works with no setup and gets more accurate once hooks are installed.

**Layer 1: zero-config heuristics (always on)**
- Each pane polls the PTY's foreground process group every 500 ms via `tcgetpgrp` + `proc_pidpath`/`proc_name` (libproc). Matching the name/argv against `agy|claude|codex|opencode` (and `node …/claude` etc.) tags the pane with that agent.
- OSC 9/777 and BEL coming from an agent pane → `NeedsInput`.
- No output for a while after recent activity → `Idle`. Steady output → `Working`.

**Layer 2: hook events (exact)**
The `delphin-notify` binary reads hook JSON from stdin or argv. It then sends `{pane_id, agent, event, session_id, cwd, message}` to `$DELPHIN_SOCK`. It is a no-op outside delphin because `$DELPHIN_SOCK` is unset there.

| Agent | Hook mechanism | Events mapped |
|---|---|---|
| Claude Code | `~/.claude/settings.json` `hooks` | `UserPromptSubmit`→Working, `Notification`→NeedsInput, `Stop`→Done, `SessionStart/End` |
| Codex | `~/.codex/config.toml` `notify = ["delphin-notify","codex"]` (+ hooks if enabled) | `agent-turn-complete`→Done, `approval-requested`→NeedsInput |
| OpenCode | plugin `~/.config/opencode/plugin/delphin.ts` | `session.idle`→Done, `permission.asked`→NeedsInput, `message.updated`→Working |
| agy | `~/.gemini/config/hooks.json` | pre/post tool + stop events → Working/Done, permission → NeedsInput |

```mermaid
stateDiagram-v2
    [*] --> Detected: agent process seen
    Detected --> Working: prompt submitted / output
    Working --> NeedsInput: permission / notification
    NeedsInput --> Working: user typed
    Working --> Done: Stop / turn complete / idle
    Done --> Working: new prompt
    Done --> [*]: process exits
```

#### [NEW] crates/agents/src/{detect.rs, state.rs, registry.rs, install.rs}
- `AgentRegistry` (GPUI global entity) keeps per-pane state plus session info (agent, cwd, start time, last message).
- **Per-pane status**: a coloured dot and icon on the tab (spinner for working, orange for needs input, green for done).
- **Agent sidebar** (⌘⇧S): lists every agent session across all tabs with its status, cwd, and elapsed time. Clicking a session focuses its pane.
- **Notifications**: on `NeedsInput` or `Done` while the window or pane is unfocused, it posts a `UNUserNotification` ("Claude needs approval in ~/proj"). Clicking the notification focuses that pane.
- **Dock badge**: shows how many agents are waiting for input.
- `install.rs`: **idempotent**, tagged hook entries for each agent config (with a backup written first). Runs automatically after the one-time first-launch consent dialog. Also exposed as palette actions "Install/Remove agent hooks" and as `delphin-notify --install`.

#### [NEW] crates/ipc
- `smol` Unix socket at `$TMPDIR/delphin-<pid>.sock` carrying newline-delimited JSON. The shared `Message` enum is serde-serialized.

#### [NEW] crates/delphin-notify
- Under 200 lines, no async, starts instantly. Hooks call it, so it has to stay quick.

---

### `macos`: OS integration (objc2)

#### [NEW] crates/macos/src/{notify.rs, dock.rs, hotkey.rs, services.rs, vibrancy.rs}
- **notify.rs**: `UNUserNotificationCenter` with authorization request and a click delegate that routes back to the pane. Requires a bundle, so this only works when running from the `.app`.
- **dock.rs**: `NSApp.dockTile.badgeLabel`.
- **hotkey.rs**: global hotkey via Carbon `RegisterEventHotKey` (needs no Accessibility permission). Toggles a borderless always-on-top **quick-terminal** window that slides in from the top, with its own persistent pane.
- **services.rs**: `NSServices` entry in Info.plist ("New delphin Tab Here"), plus a handler for `application:openFiles:` and folders dropped on the Dock icon. Either one opens a tab in that directory.
- **vibrancy.rs**: `NSVisualEffectView` behind the GPUI layer, when `window.blur = true`.

#### [NEW] bundle/Info.plist
Contains the bundle ID, `NSServices`, `CFBundleDocumentTypes` (folders), and `LSUIElement=false`. The bundle is built with `cargo bundle --release`.

---

## Build order (milestones inside the MVP)

1. Workspace scaffold, GPUI window, fish running in one pane with correct rendering and input
2. Config + themes + hot reload, font/cursor options
3. Tabs, splits, menu bar, palette
4. `macos` crate: vibrancy, light/dark switching, `.app` bundle, notifications, Dock badge
5. Agent layer 1 (process detection + tab status + sidebar)
6. IPC + `delphin-notify` + hook installers (layer 2)
7. Quick terminal + Finder service
8. Settings UI

## Verification Plan

### Automated Tests
```bash
cargo build --release
cargo test --workspace          # unit tests below
cargo clippy --workspace -- -D warnings
```
- `term`: key→bytes encoding table tests, OSC 7/9/133/777 pre-parser tests, and a headless test that feeds a captured fish session into `Term` and asserts the grid contents.
- `config`: parsing defaults and invalid files (falls back with an error toast instead of crashing), plus a `toml_edit` round-trip that preserves comments.
- `agents`: state-machine transitions; fixtures of real hook JSON from Claude, Codex, OpenCode, and agy → expected events; installer idempotency on temp copies of each config file.
- `ipc`: `delphin-notify` → socket → registry, end to end.

### Performance checks
- Startup to first prompt under 150 ms, measured from the launch timestamp to the first fish OSC 133 prompt mark.
- `time cat` of a 50 MB file compared against iTerm2. Idle CPU ≈ 0% in Activity Monitor. Memory under 80 MB with one tab.

### Manual Verification
1. Launch `delphin.app` and check fish opens with your config, colours, and Nerd Font glyphs. Then run `vim`, `htop`, and `fzf` and check they render correctly.
2. Edit `config.toml` and check the theme and font change live. Toggle macOS dark mode and check the theme switches.
3. Run `claude` in one split and `codex` in another, and leave a permission prompt waiting. Switch apps: you should get a notification and a Dock badge, and clicking the notification should focus the right pane.
4. Press ⌥D from another app and check the quick terminal toggles. Right-click a folder in Finder → Services → "New delphin Tab Here" and check a tab opens there.

---
