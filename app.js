// =========================================================================
// 1:1 Interactive Delphin App Simulator
// =========================================================================
const THEMES = [
  { id: "catppuccin-mocha", name: "Catppuccin Mocha" },
  { id: "catppuccin-latte", name: "Catppuccin Latte" },
  { id: "tokyo-night", name: "Tokyo Night" },
  { id: "gruvbox-dark", name: "Gruvbox Dark" },
  { id: "rose-pine", name: "Rosé Pine" },
  { id: "nord", name: "Nord" },
];

const state = {
  themeIdx: 0,
  layoutPreset: "balanced",
  sidebarOpen: true,
  sidebarView: "overview",
  splitMode: null,
  activeTabId: "tab-agy",
  nextTabNum: 4,
  quotaNote: "Resets in 3h 18m",
  customWidgets: [],
  tabs: [
    {
      id: "tab-agy",
      title: "agy · proj",
      cwd: "~/Desktop/proj",
      dot: "dot-blue",
      lines: [
        `<span class="dp-c-blue">~/Desktop/proj</span> <span class="dp-c-muted">on</span> <span class="dp-c-green">main</span>`,
        `<span class="dp-c-muted">❯</span> agy --resume 22e25ada`,
        `<span class="dp-c-blue">⠋</span> Antigravity attached · context <span class="dp-c-green">31%</span> · 5h quota <span class="dp-c-green">84% left</span>`,
        `<span class="dp-c-muted">⚙ edit_file</span> crates/delphin/src/workspace.rs`,
        `<span class="dp-c-green">✓</span> cargo test --workspace: <span class="dp-c-green">37 passed, 0 failed</span>`,
        `<span class="dp-c-muted">Tip: type </span><span class="dp-c-teal">help</span><span class="dp-c-muted">, </span><span class="dp-c-teal">footprint</span><span class="dp-c-muted">, </span><span class="dp-c-teal">theme</span><span class="dp-c-muted">, or press </span><span class="dp-c-blue">⌘⇧P</span>`,
      ],
    },
    {
      id: "tab-claude",
      title: "Claude · api",
      cwd: "~/code/api",
      dot: "dot-amber",
      lines: [
        `<span class="dp-c-blue">~/code/api</span> <span class="dp-c-muted">on</span> <span class="dp-c-green">feat/auth</span>`,
        `<span class="dp-c-muted">❯</span> claude --resume 8f19c20`,
        `<span class="dp-c-yellow">●</span> Claude Code · <span class="dp-c-yellow">Waiting for approval</span> (⌘⇧J to jump)`,
        `<span class="dp-c-muted">Tool:</span> Run cargo test --test auth_flow`,
        `<span class="dp-c-muted">Allow once [y] / Always [a] / Deny [n]:</span>`,
      ],
    },
    {
      id: "tab-fish",
      title: "~",
      cwd: "~",
      dot: "dot-green",
      lines: [
        `<span class="dp-c-blue">~</span> <span class="dp-c-muted">❯</span> footprint $(pgrep -n delphin) | head -n 5`,
        `delphin [arm64, 64-bit]: <span class="dp-c-teal">Physical Footprint: ~152 MB</span>`,
        `  Malloc Small (Rust heap):   <span class="dp-c-green">27.0 MB</span>`,
        `  IOSurface + Metal Atlas:    <span class="dp-c-muted">~107 MB</span>`,
        `  Idle CPU (damage-driven):   <span class="dp-c-green">0.0%</span>`,
      ],
    },
  ],
};

function getActiveTab() {
  return state.tabs.find((t) => t.id === state.activeTabId) || state.tabs[0];
}

function escapeHtml(str) {
  return str
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

function renderTabs() {
  const el = document.getElementById("dp-tabs");
  if (!el) return;
  el.innerHTML = state.tabs
    .map(
      (t) => `
      <div class="dp-tab-group ${t.id === state.activeTabId ? "active" : ""}">
        <button class="dp-tab" type="button" role="tab" aria-selected="${t.id === state.activeTabId}" data-tab-id="${t.id}">
          <span class="dot ${t.dot}" aria-hidden="true"></span>
          <span>${escapeHtml(t.title)}</span>
        </button>
        ${state.tabs.length > 1 ? `<button class="dp-tab-close" type="button" data-close-tab="${t.id}" aria-label="Close ${escapeHtml(t.title)}">×</button>` : ""}
      </div>`
    )
    .join("");

  el.querySelectorAll(".dp-tab").forEach((tabBtn) => {
    tabBtn.addEventListener("click", () => {
      state.activeTabId = tabBtn.dataset.tabId;
      renderDelphin();
    });
  });

  el.querySelectorAll("[data-close-tab]").forEach((btn) => {
    btn.addEventListener("click", (e) => {
      e.stopPropagation();
      const id = btn.dataset.closeTab;
      if (state.tabs.length <= 1) return;
      const idx = state.tabs.findIndex((t) => t.id === id);
      state.tabs = state.tabs.filter((t) => t.id !== id);
      if (state.activeTabId === id) {
        state.activeTabId = state.tabs[Math.max(0, idx - 1)].id;
      }
      renderDelphin();
    });
  });
}

function renderTerminal() {
  const tab = getActiveTab();
  const out = document.getElementById("dp-term-output");
  const cwdEl = document.getElementById("dp-prompt-cwd");
  const sbCwd = document.getElementById("dp-sb-cwd");
  if (!tab || !out) return;

  out.innerHTML = tab.lines.map((l) => `<div>${l}</div>`).join("");
  out.scrollTop = out.scrollHeight;
  if (cwdEl) cwdEl.textContent = tab.cwd;
  if (sbCwd) {
    sbCwd.textContent = state.splitMode ? `${tab.cwd} · 2 panes` : tab.cwd;
  }
}

function renderSidebar() {
  const sb = document.getElementById("dp-sidebar");
  const main = document.getElementById("dp-main");
  const btn = document.getElementById("dp-sidebar-btn");
  if (!sb || !main || !btn) return;

  main.classList.toggle("sidebar-closed", !state.sidebarOpen);
  btn.classList.toggle("active", state.sidebarOpen);
  btn.setAttribute("aria-pressed", String(state.sidebarOpen));

  if (state.sidebarView === "agy_details") {
    sb.innerHTML = `
      <div class="dp-sb-sec">
        <div class="dp-row-between">
          <button class="dp-sb-ghost dp-c-blue" type="button" id="dp-sb-back">← Overview</button>
          <button class="dp-sb-ghost" type="button" id="dp-sb-close-x" aria-label="Close sidebar">×</button>
        </div>
      </div>
      <div class="dp-sb-sec">
        <div class="dp-sb-hdr">
          <span>5H LIMIT</span>
          <button class="dp-sb-ghost" type="button" id="dp-refresh-quota" aria-label="Refresh 5h quota">↻</button>
        </div>
        <div class="dp-card">
          <div class="dp-row-between"><span>Claude / Opus</span><span class="dp-c-green dp-semi">84% left</span></div>
          <div class="dp-bar"><div class="dp-bar-fill dp-bg-green" style="width:84%"></div></div>
          <div class="dp-row-between dp-c-muted"><span>${escapeHtml(state.quotaNote)}</span><span>Weekly 92%</span></div>
        </div>
      </div>
      <div class="dp-sb-sec">
        <div class="dp-row-between">
          <span class="dp-c-blue dp-semi">agy</span>
          <span class="dp-tool-pill">⠋ RUNNING</span>
        </div>
        <div class="dp-c-fg">gemini-2.5-pro</div>
        <div class="dp-row-between dp-c-muted"><span>Context Window</span><span class="dp-c-green">62K / 200K (31%)</span></div>
        <div class="dp-bar"><div class="dp-bar-fill dp-bg-green" style="width:31%"></div></div>
        <div class="dp-metrics-2">
          <div class="dp-mini-box"><span class="dp-c-muted">Input</span><span class="dp-semi">18.4K</span></div>
          <div class="dp-mini-box"><span class="dp-c-muted">Output</span><span class="dp-semi">43.6K</span></div>
          <div class="dp-mini-box"><span class="dp-c-muted">Cache Hit</span><span class="dp-semi">88%</span></div>
          <div class="dp-mini-box"><span class="dp-c-muted">5h Burn</span><span class="dp-semi">1.4M</span></div>
        </div>
      </div>
    `;
    sb.querySelector("#dp-sb-back")?.addEventListener("click", () => {
      state.sidebarView = "overview";
      renderSidebar();
    });
    sb.querySelector("#dp-sb-close-x")?.addEventListener("click", () => {
      state.sidebarOpen = false;
      state.sidebarView = "overview";
      renderSidebar();
    });
    sb.querySelector("#dp-refresh-quota")?.addEventListener("click", refreshQuota);
    return;
  }

  const extraWidgetsHtml = state.customWidgets
    .map(
      (w) => `
      <div class="dp-card dp-row-between">
        <span class="dp-c-muted">${escapeHtml(w.label)}</span>
        <span class="dp-c-blue dp-semi">${escapeHtml(w.val)}</span>
      </div>`
    )
    .join("");

  sb.innerHTML = `
    <div class="dp-sb-sec">
      <div class="dp-sb-hdr">
        <span>AGENTS</span>
        <button class="dp-sb-btn" type="button" id="dp-launch-agent">+ Launch</button>
      </div>
      <div class="dp-c-muted">1 working · 1 waiting · 0 done</div>
      <button class="dp-sb-jump" type="button" id="dp-jump-waiting">Jump to Waiting (1) · ⌘⇧J</button>
      <button class="dp-card dp-card-click" type="button" data-focus-tab="tab-agy">
        <div class="dp-row-between">
          <div class="dp-row">
            <span class="dot dot-blue" aria-hidden="true"></span>
            <strong class="dp-c-fg">agy</strong>
            <span class="dp-tool-pill">⚙ edit_file</span>
          </div>
          <span class="dp-c-muted">2m</span>
        </div>
        <div class="dp-c-muted">working · proj</div>
      </button>
      <button class="dp-card dp-card-click dp-card-warn" type="button" data-focus-tab="tab-claude">
        <div class="dp-row-between">
          <div class="dp-row">
            <span class="dot dot-amber" aria-hidden="true"></span>
            <strong class="dp-c-fg">Claude</strong>
          </div>
          <span class="dp-c-muted">42s</span>
        </div>
        <div class="dp-c-muted">needs input · api</div>
      </button>
    </div>

    <div class="dp-sb-sec">
      <div class="dp-sb-hdr">
        <span>5H LIMIT</span>
        <button class="dp-sb-ghost" type="button" id="dp-refresh-quota" aria-label="Refresh 5h quota">↻</button>
      </div>
      <div class="dp-card">
        <div class="dp-row-between"><span>Claude / Opus</span><span class="dp-c-green dp-semi">84% left</span></div>
        <div class="dp-bar"><div class="dp-bar-fill dp-bg-green" style="width:84%"></div></div>
        <div class="dp-row-between dp-c-muted"><span>${escapeHtml(state.quotaNote)}</span><span>Weekly 92%</span></div>
      </div>
    </div>

    <div class="dp-sb-sec">
      <div class="dp-sb-hdr">
        <span>USAGE &amp; CONTEXT</span>
        <button class="dp-sb-ghost" type="button" id="dp-open-details">Details</button>
      </div>
      <div class="dp-card">
        <div class="dp-row-between">
          <div class="dp-row"><strong class="dp-c-fg">agy</strong><span class="dp-c-muted">gemini-2.5-pro</span></div>
          <span class="dp-c-blue">⠋</span>
        </div>
        <div class="dp-bar"><div class="dp-bar-fill dp-bg-green" style="width:31%"></div></div>
        <div class="dp-row-between dp-c-muted"><span>31% ctx</span><span>88% cache · 5h 1.4M</span></div>
      </div>
    </div>

    <div class="dp-sb-sec">
      <div class="dp-sb-hdr">
        <span>WIDGETS</span>
        <button class="dp-sb-btn" type="button" id="dp-add-widget">+ New</button>
      </div>
      <div class="dp-card">
        <div class="dp-row-between"><span class="dp-c-muted">CPU</span><span class="dp-c-teal dp-semi">1.8%</span></div>
        <div class="dp-bar"><div class="dp-bar-fill dp-bg-blue" style="width:18%"></div></div>
      </div>
      <div class="dp-card dp-row-between">
        <span class="dp-c-muted">Git</span><span class="dp-c-green dp-semi">main ✓</span>
      </div>
      ${extraWidgetsHtml}
    </div>
  `;

  sb.querySelectorAll("[data-focus-tab]").forEach((card) => {
    card.addEventListener("click", () => {
      const target = card.dataset.focusTab;
      if (state.tabs.some((t) => t.id === target)) {
        state.activeTabId = target;
        renderDelphin();
      }
    });
  });

  sb.querySelector("#dp-jump-waiting")?.addEventListener("click", () => {
    if (state.tabs.some((t) => t.id === "tab-claude")) {
      state.activeTabId = "tab-claude";
      renderDelphin();
    }
  });

  sb.querySelector("#dp-open-details")?.addEventListener("click", () => {
    state.sidebarView = "agy_details";
    renderSidebar();
  });

  sb.querySelector("#dp-launch-agent")?.addEventListener("click", () => openPalette());
  sb.querySelector("#dp-refresh-quota")?.addEventListener("click", refreshQuota);
  sb.querySelector("#dp-add-widget")?.addEventListener("click", () => {
    const presets = [
      { label: "Disk", val: "64% used" },
      { label: "Battery", val: "92%" },
      { label: "Uptime", val: "4d 11h" },
    ];
    const next = presets[state.customWidgets.length % presets.length];
    if (state.customWidgets.length < presets.length) {
      state.customWidgets.push(next);
      renderSidebar();
    }
  });
}

function refreshQuota() {
  state.quotaNote = "Refreshed just now";
  renderSidebar();
  setTimeout(() => {
    state.quotaNote = "Resets in 3h 18m";
    renderSidebar();
  }, 2200);
}

function renderSplit() {
  const panes = document.getElementById("dp-panes");
  const secondary = document.getElementById("dp-pane-secondary");
  if (!panes || !secondary) return;
  panes.classList.toggle("split-h", state.splitMode === "h");
  secondary.hidden = !state.splitMode;
}

function renderDelphin() {
  renderTabs();
  renderTerminal();
  renderSidebar();
  renderSplit();
}

function setThemeById(id) {
  const idx = THEMES.findIndex((t) => t.id === id);
  if (idx >= 0) state.themeIdx = idx;
  const theme = THEMES[state.themeIdx];
  const app = document.getElementById("delphin-app");
  if (app) app.dataset.theme = theme.id;
  document.querySelectorAll("[data-set-theme]").forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.setTheme === theme.id);
  });
}

function setLayoutPreset(preset) {
  state.layoutPreset = preset;
  const app = document.getElementById("delphin-app");
  if (app) app.dataset.layout = preset;
  if (preset === "minimal" || preset === "zen") {
    state.sidebarOpen = false;
    state.splitMode = null;
  } else if (preset === "agent_center") {
    state.sidebarOpen = true;
    state.splitMode = "v";
  } else {
    state.sidebarOpen = true;
    state.splitMode = null;
  }
  document.querySelectorAll("[data-set-layout]").forEach((btn) => {
    btn.classList.toggle("active", btn.dataset.setLayout === preset);
  });
  renderDelphin();
}

function runFastfetchDemo() {
  const tab = getActiveTab();
  if (!tab) return;
  tab.lines.push(
    `<span class="dp-c-blue">${escapeHtml(tab.cwd)}</span> <span class="dp-c-green">❯</span> fastfetch <span class="dp-c-muted"># startup.on_new_tab</span>`,
    `<span class="dp-c-blue">   ▄▄▄▄▄   </span>  <span class="dp-c-blue dp-semi">david@macbook-pro</span>`,
    `<span class="dp-c-blue">  ███████  </span>  <span class="dp-c-muted">OS:</span> macOS 15+ (Apple Silicon arm64)`,
    `<span class="dp-c-teal"> █████████ </span>  <span class="dp-c-muted">Terminal:</span> <span class="dp-c-green">Delphin (Rust + Metal GPUI)</span>`,
    `<span class="dp-c-teal">  ▀▀▀▀▀▀▀  </span>  <span class="dp-c-muted">Memory:</span> ~116 MB RSS · 27 MB Rust heap`,
    `<span class="dp-c-green">   ●●●●●   </span>  <span class="dp-c-muted">Idle CPU:</span> <span class="dp-c-green">~0.0%</span> · <span class="dp-c-muted">Layout:</span> ${escapeHtml(state.layoutPreset)}`
  );
  renderTerminal();
}

function cycleTheme() {
  state.themeIdx = (state.themeIdx + 1) % THEMES.length;
  const theme = THEMES[state.themeIdx];
  setThemeById(theme.id);
  const tab = getActiveTab();
  if (tab) {
    tab.lines.push(`<span class="dp-c-muted">Theme switched to</span> <span class="dp-c-blue">${theme.name}</span>`);
    renderTerminal();
  }
}

function createNewTab() {
  const id = `tab-new-${state.nextTabNum++}`;
  state.tabs.push({
    id,
    title: "~",
    cwd: "~",
    dot: "dot-green",
    lines: [
      `<span class="dp-c-blue">~</span> <span class="dp-c-muted">Welcome to Delphin (fish 3.7 · Metal GPUI)</span>`,
      `<span class="dp-c-muted">Type </span><span class="dp-c-teal">help</span><span class="dp-c-muted"> to try interactive commands.</span>`,
    ],
  });
  state.activeTabId = id;
  renderDelphin();
  document.getElementById("dp-term-input")?.focus();
}

function runCommand(raw) {
  const cmd = raw.trim();
  const tab = getActiveTab();
  if (!tab) return;

  tab.lines.push(`<span class="dp-c-blue">${escapeHtml(tab.cwd)}</span> <span class="dp-c-green">❯</span> ${escapeHtml(cmd)}`);
  const lower = cmd.toLowerCase();

  if (!cmd) {
    // blank enter
  } else if (lower === "clear") {
    tab.lines = [];
  } else if (lower === "help") {
    tab.lines.push(
      `<span class="dp-c-blue">Available demo commands:</span>`,
      `  <span class="dp-c-teal">fastfetch</span>: run startup script preview`,
      `  <span class="dp-c-teal">projects</span>: preview Project / Git Repo Switcher (⌘⇧O)`,
      `  <span class="dp-c-teal">history</span>: preview Fuzzy Shell History (⌃⌘R)`,
      `  <span class="dp-c-teal">layouts</span>: preview Saved Workspace Layouts (⌘⇧L)`,
      `  <span class="dp-c-teal">zen</span>: toggle Zen Focus Mode (⌘⇧Z)`,
      `  <span class="dp-c-teal">footprint</span>: show Apple M3 memory footprint breakdown`,
      `  <span class="dp-c-teal">theme</span>: cycle bundled themes (Mocha, Latte, Tokyo Night, Nord...)`,
      `  <span class="dp-c-teal">split</span>: toggle vertical split pane`,
      `  <span class="dp-c-teal">clear</span>: clear terminal output`
    );
  } else if (lower === "fastfetch") {
    tab.lines.pop();
    runFastfetchDemo();
    return;
  } else if (lower === "projects") {
    tab.lines.push(
      `<span class="dp-c-blue">Project Switcher (⌘⇧O)</span> · zero-subprocess git discovery:`,
      `  <span class="dp-c-blue">◆</span> <strong>Delphin</strong>  <span class="dp-c-muted">~/Desktop/proj</span>  <span class="dp-c-green">⎇ main</span>  <span class="dp-c-teal">[OPEN]</span>`,
      `  <span class="dp-c-blue">◆</span> <strong>api-server</strong>  <span class="dp-c-muted">~/code/api</span>  <span class="dp-c-green">⎇ feat/auth</span>`,
      `  <span class="dp-c-blue">◆</span> <strong>design-system</strong>  <span class="dp-c-muted">~/Projects/ui</span>  <span class="dp-c-green">⎇ main</span>`
    );
  } else if (lower === "history") {
    tab.lines.push(
      `<span class="dp-c-blue">Fuzzy Shell History (⌃⌘R)</span> · zsh + fish + bash:`,
      `  <span class="dp-c-fg">cargo test --workspace</span>  <span class="dp-c-muted">×14</span>`,
      `  <span class="dp-c-fg">agy --resume 22e25ada</span>  <span class="dp-c-muted">×6</span>`,
      `  <span class="dp-c-fg">fastfetch</span>  <span class="dp-c-muted">×9</span>`
    );
  } else if (lower === "layouts") {
    tab.lines.push(
      `<span class="dp-c-blue">Workspace Layouts (⌘⇧L)</span>:`,
      `  <span class="dp-c-green">●</span> <strong>Dev + Coding Agent</strong>  <span class="dp-c-muted">1 tab · 2 panes (60/40)</span>`,
      `  <span class="dp-c-green">●</span> <strong>3-Pane Fullstack</strong>  <span class="dp-c-muted">1 tab · 3 panes</span>`
    );
  } else if (lower === "zen") {
    setLayoutPreset(state.layoutPreset === "zen" ? "balanced" : "zen");
    return;
  } else if (lower === "ls") {
    tab.lines.push(
      `<span class="dp-c-blue">Cargo.toml</span>  <span class="dp-c-blue">README.md</span>  <span class="dp-c-teal">bundle/</span>  <span class="dp-c-teal">crates/</span>  <span class="dp-c-teal">scripts/</span>`
    );
  } else if (lower === "footprint") {
    tab.lines.push(
      `delphin [arm64]: <span class="dp-c-teal">~152 MB</span> physical footprint · <span class="dp-c-teal">~116 MB</span> RSS`,
      `  Rust Heap: <span class="dp-c-green">27 MB</span> · Metal GPU: <span class="dp-c-muted">~107 MB</span> · Idle CPU: <span class="dp-c-green">~0%</span>`
    );
  } else if (lower === "theme") {
    cycleTheme();
    return;
  } else if (lower === "split") {
    state.splitMode = state.splitMode ? null : "v";
    renderSplit();
    renderTerminal();
    return;
  } else if (lower === "agy") {
    tab.title = "agy · proj";
    tab.dot = "dot-blue";
    tab.lines.push(`<span class="dp-c-blue">⠋</span> Antigravity (agy) attached · 5h limit <span class="dp-c-green">84% left</span>`);
    renderTabs();
  } else if (lower === "claude") {
    if (state.tabs.some((t) => t.id === "tab-claude")) {
      state.activeTabId = "tab-claude";
      renderDelphin();
      return;
    }
    tab.title = "Claude · proj";
    tab.dot = "dot-amber";
    tab.lines.push(`<span class="dp-c-yellow">●</span> Claude Code ready`);
    renderTabs();
  } else {
    tab.lines.push(`<span class="dp-c-muted">Interactive preview: try </span><span class="dp-c-teal">help</span><span class="dp-c-muted">, </span><span class="dp-c-teal">footprint</span><span class="dp-c-muted">, or </span><span class="dp-c-teal">theme</span>`);
  }

  renderTerminal();
}

const PALETTE_COMMANDS = [
  { label: "New Tab", shortcut: "⌘T", run: () => createNewTab() },
  { label: "Split Vertically", shortcut: "⌘D", run: () => { state.splitMode = "v"; renderDelphin(); } },
  { label: "Split Horizontally", shortcut: "⌘⇧D", run: () => { state.splitMode = "h"; renderDelphin(); } },
  { label: "Toggle Agent & Widget Sidebar", shortcut: "⌘⇧S", run: () => { state.sidebarOpen = !state.sidebarOpen; renderSidebar(); } },
  { label: "Jump to Next Waiting Agent", shortcut: "⌘⇧J", run: () => { if (state.tabs.some((t) => t.id === "tab-claude")) { state.activeTabId = "tab-claude"; renderDelphin(); } } },
  { label: "Cycle Bundled Theme", shortcut: "⚙", run: () => cycleTheme() },
  { label: "Inspect 5h Quota & Context", shortcut: "◎", run: () => { state.sidebarOpen = true; state.sidebarView = "agy_details"; renderSidebar(); } },
];

function renderPaletteList(query = "") {
  const list = document.getElementById("dp-palette-list");
  if (!list) return;
  const q = query.trim().toLowerCase();
  const matches = PALETTE_COMMANDS.filter((c) => c.label.toLowerCase().includes(q));
  list.innerHTML = matches
    .map(
      (c, i) => `
      <button class="dp-pal-item" type="button" data-pal-idx="${i}">
        <span>${c.label}</span>
        <kbd>${c.shortcut}</kbd>
      </button>`
    )
    .join("");

  list.querySelectorAll(".dp-pal-item").forEach((btn, idx) => {
    btn.addEventListener("click", () => {
      closePalette();
      matches[idx].run();
    });
  });
}

function openPalette() {
  const backdrop = document.getElementById("dp-palette-backdrop");
  const input = document.getElementById("dp-palette-input");
  if (!backdrop || !input) return;
  backdrop.hidden = false;
  input.value = "";
  renderPaletteList("");
  input.focus();
}

function closePalette() {
  const backdrop = document.getElementById("dp-palette-backdrop");
  if (backdrop) backdrop.hidden = true;
}

document.getElementById("dp-new-tab")?.addEventListener("click", createNewTab);
document.getElementById("dp-split-v")?.addEventListener("click", () => {
  state.splitMode = state.splitMode === "v" ? null : "v";
  renderDelphin();
});
document.getElementById("dp-split-h")?.addEventListener("click", () => {
  state.splitMode = state.splitMode === "h" ? null : "h";
  renderDelphin();
});
document.getElementById("dp-close-split")?.addEventListener("click", () => {
  state.splitMode = null;
  renderDelphin();
});
document.getElementById("dp-sidebar-btn")?.addEventListener("click", () => {
  state.sidebarView = "overview";
  state.sidebarOpen = !state.sidebarOpen;
  renderSidebar();
});
document.getElementById("dp-sb-agy")?.addEventListener("click", () => {
  if (state.sidebarOpen && state.sidebarView === "agy_details") {
    state.sidebarOpen = false;
    state.sidebarView = "overview";
  } else {
    state.sidebarOpen = true;
    state.sidebarView = "agy_details";
  }
  renderSidebar();
});
document.getElementById("dp-theme-btn")?.addEventListener("click", cycleTheme);
document.getElementById("dp-palette-btn")?.addEventListener("click", openPalette);
document.getElementById("dp-palette-backdrop")?.addEventListener("click", (e) => {
  if (e.target.id === "dp-palette-backdrop") closePalette();
});
document.getElementById("dp-palette-input")?.addEventListener("input", (e) => {
  renderPaletteList(e.target.value);
});
document.getElementById("dp-palette-input")?.addEventListener("keydown", (e) => {
  if (e.key === "Escape") closePalette();
});
document.getElementById("dp-pane-primary")?.addEventListener("click", () => {
  document.getElementById("dp-term-input")?.focus();
});
document.getElementById("dp-prompt-form")?.addEventListener("submit", (e) => {
  e.preventDefault();
  const input = document.getElementById("dp-term-input");
  if (!input) return;
  runCommand(input.value);
  input.value = "";
});
document.getElementById("delphin-app")?.addEventListener("keydown", (e) => {
  if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "p") {
    e.preventDefault();
    openPalette();
  }
});

// =========================================================================
// Benchmarks & Copy Buttons
// =========================================================================
const BENCHMARKS = {
  footprint: {
    caption:
      "Measured on Apple M3 (macOS 27.2.1): ~152 MB physical footprint (~116 MB RSS), leaving plenty of RAM free for builds and AI assistants.",
    items: [
      { label: "Delphin (RSS / Footprint)", value: "116–152 MB", pct: 43, delphin: true },
      { label: "macOS Terminal.app (1 tab)", value: "123 MB", pct: 41, delphin: false },
      { label: "iTerm2 (typical)", value: "150–300 MB", pct: 76, delphin: false },
      { label: "Electron-based Terminals", value: "350–700+ MB", pct: 100, delphin: false },
    ],
  },
  tabs: {
    caption:
      "Shared prepaint scratch buffers and 27 MB Rust heap keep multi-tab and multi-project work fast.",
    items: [
      { label: "Delphin (RSS)", value: "~116 MB", pct: 45, delphin: true },
      { label: "Delphin (Physical Footprint)", value: "~152 MB", pct: 58, delphin: true },
      { label: "iTerm2 (multi-tab)", value: "~250+ MB", pct: 100, delphin: false },
    ],
  },
};

function moveSegmentedIndicator(activeBtn) {
  const indicator = document.getElementById("seg-indicator");
  if (!indicator || !activeBtn) return;
  indicator.style.width = `${activeBtn.offsetWidth}px`;
  indicator.style.transform = `translateX(${activeBtn.offsetLeft - 4}px)`;
}

function renderBenchmark(key) {
  const data = BENCHMARKS[key];
  const container = document.getElementById("bench-bars");
  const caption = document.getElementById("bench-caption");
  if (!data || !container || !caption) return;

  container.innerHTML = data.items
    .map(
      (item) => `
      <div>
        <div class="bar-head">
          <span>${item.label}</span>
          <strong>${item.value}</strong>
        </div>
        <div class="bar-track">
          <div class="bar-fill ${item.delphin ? "bar-fill-delphin" : "bar-fill-other"}" data-target="${item.pct}"></div>
        </div>
      </div>`
    )
    .join("");

  caption.textContent = data.caption;

  requestAnimationFrame(() => {
    container.querySelectorAll(".bar-fill").forEach((bar) => {
      bar.style.width = `${bar.dataset.target}%`;
    });
  });
}

document.querySelectorAll(".seg-btn").forEach((btn) => {
  btn.addEventListener("click", () => {
    document.querySelectorAll(".seg-btn").forEach((b) => {
      b.classList.remove("active");
      b.setAttribute("aria-selected", "false");
    });
    btn.classList.add("active");
    btn.setAttribute("aria-selected", "true");
    moveSegmentedIndicator(btn);
    renderBenchmark(btn.dataset.metric);
  });
});

const siteNav = document.getElementById("site-nav");
window.addEventListener(
  "scroll",
  () => {
    if (siteNav) siteNav.classList.toggle("scrolled", window.scrollY > 12);
  },
  { passive: true }
);

document.querySelectorAll(".copy-btn").forEach((btn) => {
  btn.addEventListener("click", async () => {
    const text = btn.dataset.copy;
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      const prev = btn.textContent;
      btn.textContent = "Copied";
      setTimeout(() => {
        btn.textContent = prev;
      }, 1600);
    } catch {
      // Clipboard unavailable
    }
  });
});

renderDelphin();
renderBenchmark("footprint");
window.addEventListener("load", () => {
  moveSegmentedIndicator(document.querySelector(".seg-btn.active"));
});
window.addEventListener("resize", () => {
  moveSegmentedIndicator(document.querySelector(".seg-btn.active"));
});

// =========================================================================
// Interactive Cursor-Tracking Halftone + Blur Backdrop (0% idle CPU)
// =========================================================================
(function initHalftoneBackdrop() {
  const canvas = document.getElementById("halftone-canvas");
  const blurEl = document.getElementById("halftone-blur");
  if (!canvas || !blurEl) return;
  const ctx = canvas.getContext("2d");
  if (!ctx) return;

  const reducedMotion = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  let width = 0;
  let height = 0;
  let dpr = 1;

  const target = { x: window.innerWidth * 0.5, y: window.innerHeight * 0.28 };
  const current = { x: target.x, y: target.y };
  let rafId = null;

  function resize() {
    dpr = Math.min(window.devicePixelRatio || 1, 2);
    width = window.innerWidth;
    height = window.innerHeight;
    canvas.width = Math.floor(width * dpr);
    canvas.height = Math.floor(height * dpr);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    draw();
  }

  function draw() {
    ctx.clearRect(0, 0, width, height);
    const spacing = 18;
    const radius = 270;
    const radiusSq = radius * radius;
    const cols = Math.ceil(width / spacing) + 1;
    const rows = Math.ceil(height / spacing) + 1;

    for (let r = 0; r < rows; r++) {
      const y = r * spacing;
      const offsetX = (r % 2) * (spacing * 0.5);
      for (let c = 0; c < cols; c++) {
        const x = c * spacing + offsetX;
        const dx = x - current.x;
        const dy = y - current.y;
        const distSq = dx * dx + dy * dy;

        if (distSq < radiusSq) {
          const t = 1 - Math.sqrt(distSq) / radius;
          const ease = t * t * (3 - 2 * t);
          const dotR = 0.6 + ease * 1.6;
          const alpha = 0.1 + ease * 0.42;
          const red = Math.round(244 - ease * (244 - 104));
          const green = Math.round(241 - ease * (241 - 184));
          const blue = Math.round(234 + ease * (248 - 234));
          ctx.fillStyle = `rgba(${red}, ${green}, ${blue}, ${alpha.toFixed(3)})`;
          ctx.beginPath();
          ctx.arc(x, y, dotR, 0, Math.PI * 2);
          ctx.fill();
        } else {
          ctx.fillStyle = "rgba(244, 241, 234, 0.09)";
          ctx.beginPath();
          ctx.arc(x, y, 0.6, 0, Math.PI * 2);
          ctx.fill();
        }
      }
    }

    blurEl.style.transform = `translate3d(${current.x.toFixed(1)}px, ${current.y.toFixed(1)}px, 0) translate(-50%, -50%)`;
  }

  function step() {
    const dx = target.x - current.x;
    const dy = target.y - current.y;
    current.x += dx * 0.1;
    current.y += dy * 0.1;
    draw();

    if (dx * dx + dy * dy > 0.15) {
      rafId = requestAnimationFrame(step);
    } else {
      current.x = target.x;
      current.y = target.y;
      draw();
      rafId = null;
    }
  }

  function schedule() {
    if (reducedMotion || rafId !== null) return;
    rafId = requestAnimationFrame(step);
  }

  window.addEventListener(
    "pointermove",
    (e) => {
      target.x = e.clientX;
      target.y = e.clientY;
      schedule();
    },
    { passive: true }
  );

  window.addEventListener("resize", resize, { passive: true });
  resize();
})();


// =========================================================================
// Live Theme, Layout Preset, Startup Script & Customization Tabs Wiring
// =========================================================================
(function initCustomizationShowcase() {
  document.querySelectorAll("[data-set-theme]").forEach((btn) => {
    btn.addEventListener("click", () => {
      setThemeById(btn.dataset.setTheme);
    });
  });

  document.querySelectorAll("[data-set-layout]").forEach((btn) => {
    btn.addEventListener("click", () => {
      setLayoutPreset(btn.dataset.setLayout);
    });
  });

  document.getElementById("dp-run-fastfetch")?.addEventListener("click", () => {
    runFastfetchDemo();
  });

  const custTabs = document.querySelectorAll("[data-cust-panel]");
  const custPanels = document.querySelectorAll("[data-cust-content]");
  custTabs.forEach((tab) => {
    tab.addEventListener("click", () => {
      const target = tab.dataset.custPanel;
      custTabs.forEach((t) => {
        const active = t === tab;
        t.classList.toggle("active", active);
        t.setAttribute("aria-selected", String(active));
      });
      custPanels.forEach((p) => {
        p.classList.toggle("active", p.dataset.custContent === target);
      });
    });
  });
})();
