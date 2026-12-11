# Delphin Launch Assets & Recording Guide

## 1. 15-Second Hero Demo GIF (`assets/demo.gif`)

### Recording Specs
- **Window size:** `1280 × 800` px (exact logical resolution; record at 1× or 2× and downscale to `1280 × 800` for crisp text)
- **Frame rate:** `20 fps` (smooth motion while keeping GIF under ~4–6 MB)
- **Theme:** `tokyo-night` or `catppuccin-mocha` (`assets/themes/tokyo-night.toml`)
- **Pre-flight setup (before hitting Record):**
  1. Open Delphin in a clean project directory (e.g., `~/code/delphin-demo`).
  2. Have **Tab 1** running an active coding agent (e.g., `claude` or `agy`) that is mid-output, and **Tab 2** waiting on an agent approval prompt (`Allow once [y] / Always [a] / Deny [n]`).
  3. Keep the statusbar visible so the live **5h quota remaining**, **context-window bar**, and **CPU/MEM** widgets are legible.
  4. Hide desktop icons / notifications from unrelated apps.

### Second-by-Second Shot List (15 Seconds, One Take)

| Time | Action / Shortcut | What the Viewer Sees |
| --- | --- | --- |
| **0:00 – 0:03** | Idle → Active output in Tab 1 | Clean Tokyo Night workspace, live agent tool badge spinning in the tab bar, 5-hour quota & context-window bar in the statusbar. |
| **0:03 – 0:06** | Press `⌘D` (Split Vertically) | Instant vertical split pane opens in the same directory; type a quick command (e.g., `cargo test` or `git status`) to show snappy Metal rendering. |
| **0:06 – 0:09** | Press `⌘⇧S` (Toggle Agent Sidebar) | Agent & Widget Sidebar slides open showing live CPU/Memory sparklines, active agent sessions, and 5-hour subscription quota breakdown. |
| **0:09 – 0:12** | Press `⌘⇧J` (Jump to Waiting Agent) | Delphin immediately jumps focus across tabs/panes to Tab 2 where the waiting agent needs input (highlighted with the amber/red waiting badge). |
| **0:12 – 0:15** | Press `⌥D` (Quick Terminal) → `⌥D` | Always-on-top slide-down Quick Terminal drops smoothly from the top, run `echo "ready"`, then dismiss with `⌥D`. |

### Convert Screen Recording to Optimized `assets/demo.gif`

If you record a `.mov` with macOS QuickTime (`⌘⇧5`), convert it with `ffmpeg`:

```sh
ffmpeg -y -i delphin-recording.mov \
  -vf "fps=20,scale=1280:800:flags=lanczos,split[s0][s1];[s0]palettegen=max_colors=128:stats_mode=diff[p];[s1][p]paletteuse=dither=bayer:bayer_scale=3" \
  assets/demo.gif
```

---

## 2. GitHub Social Preview Image (`1280 × 640` PNG)

Upload under **GitHub Repo → Settings → General → Social preview → Edit → Upload an image**.

### Exact Design Specs
- **Dimensions:** `1280 × 640 px` PNG (sRGB, 72 DPI)
- **Background:** Deep Tokyo Night slate gradient (`#11131C` → `#191E2E`) with subtle teal (`#38BDF8` at 15% opacity) and indigo (`#6366F1` at 12% opacity) radial glow behind the terminal card.
- **Left Column (42% width, padded `72px`):**
  - **App Icon:** `bundle/icon.icns` exported at `72×72px`
  - **Headline:** `Delphin` (SF Pro Display Bold, `56px`, `#F8FAFC`)
  - **Subhead:** `Native Metal GPU Mac Terminal for Coding Agents` (SF Pro Text Medium, `24px`, `#94A3B8`)
  - **3 Pill Badges:** `Rust + GPUI (Metal)` · `~0% Idle CPU` · `Live 5h Quota & ⌘⇧J`
- **Right Column (58% width):**
  - Angled or straight floating Delphin window (`tokyo-night` theme) showing:
    - Tab bar with active agent spinner + waiting dot
    - Split pane (`⌘D`) with clean syntax output
    - Agent Sidebar (`⌘⇧S`) showing `5h Limit: 84% left` + CPU/MEM sparklines
