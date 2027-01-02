// Rich Session & Diff WebKit SPA (served at /session/:id under strict CSP).

export interface LoggedEnvelope {
  seq?: number;
  event?: Record<string, unknown>;
  type?: string;
  [key: string]: unknown;
}

export function wsUrlForSession(locationObj: { host: string; protocol: string }, sessionId: string, lastSeq: number): string {
  const proto = locationObj.protocol === "https:" ? "wss:" : "ws:";
  return `${proto}//${locationObj.host}/session/${encodeURIComponent(sessionId)}/ws?lastSeq=${Math.max(0, Math.floor(lastSeq))}`;
}

export function unwrapRelayEnvelope(raw: LoggedEnvelope): { seq: number | null; event: Record<string, unknown> } {
  if (typeof raw.seq === "number" && raw.event && typeof raw.event === "object") {
    return { seq: raw.seq, event: raw.event };
  }
  return { seq: null, event: raw };
}

export function inferHarnessLabel(sessionId: string, harness?: string): string {
  const raw = (harness || "").trim().toLowerCase();
  if (raw === "pi") return "Pi";
  if (raw === "claude" || raw === "claude_code" || raw === "claude-code") return "Claude Code";
  if (raw === "codex") return "Codex";
  if (raw) return raw.charAt(0).toUpperCase() + raw.slice(1);

  // The relay makes `pi-`, `cc-` (Claude Code) and `cx-` (Codex) ids.
  const id = sessionId.toLowerCase();
  if (id === "pi" || id.startsWith("pi-") || id.startsWith("pi_")) return "Pi";
  if (id.startsWith("cc-") || id === "claude" || id.startsWith("claude-") || id.startsWith("claude_")) return "Claude Code";
  if (id.startsWith("cx-") || id === "codex" || id.startsWith("codex-") || id.startsWith("codex_")) return "Codex";
  return "Astrolabe";
}

export function stripAnsi(input: string): string {
  return input
    .replace(/\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g, "")
    .replace(/\x1b\[[0-9;?]*[ -/]*[@-~]/g, "")
    .replace(/\x1b[()][0-9A-Za-z]|\x1b[@-Z\\-_]/g, "");
}

export function formatWidgetPill(key: string, lines: readonly unknown[]): string {
  const cleanKey = stripAnsi(key).trim();
  const joined = lines
    .map((line) => stripAnsi(String(line)).trim())
    .filter((line) => line.length > 0)
    .join(" · ");
  if (!joined) return "";
  if (!cleanKey) return joined;
  if (joined.toLowerCase().startsWith(`${cleanKey.toLowerCase()}:`)) {
    return joined;
  }
  return `${cleanKey}: ${joined}`;
}

export function formatToolPreview(input: unknown): string {
  if (input == null) return "";
  if (typeof input === "string") {
    const oneLine = stripAnsi(input).replace(/\s+/g, " ").trim();
    return oneLine.length > 72 ? `${oneLine.slice(0, 71)}…` : oneLine;
  }
  if (typeof input === "object" && !Array.isArray(input)) {
    const rec = input as Record<string, unknown>;
    for (const key of ["command", "cmd", "path", "file_path", "filePath", "query", "pattern", "url"]) {
      const val = rec[key];
      if (typeof val === "string" && val.trim()) {
        const oneLine = stripAnsi(val).replace(/\s+/g, " ").trim();
        return oneLine.length > 72 ? `${oneLine.slice(0, 71)}…` : oneLine;
      }
    }
    const keys = Object.keys(rec);
    if (keys.length === 0) return "";
    const compact = stripAnsi(JSON.stringify(rec));
    return compact.length > 72 ? `${compact.slice(0, 71)}…` : compact;
  }
  const serialized = stripAnsi(JSON.stringify(input));
  return serialized.length > 72 ? `${serialized.slice(0, 71)}…` : serialized;
}

interface QuickPrompt {
  label: string;
  prompt: string;
}

const QUICK_PROMPTS: readonly QuickPrompt[] = [
  {
    label: "Repo status",
    prompt: "Summarize the current repository status, recent commits, and any uncommitted changes.",
  },
  {
    label: "Review diff",
    prompt: "Review the uncommitted diff and call out any bugs, regressions, or edge cases.",
  },
  {
    label: "Run tests",
    prompt: "Run the test suite and report any failures with their root causes.",
  },
  {
    label: "Explain codebase",
    prompt: "Give a concise overview of this repository's architecture and main entry points.",
  },
];

interface ToolCardNodes {
  details: HTMLDetailsElement;
  statusEl: HTMLSpanElement;
  bodyEl: HTMLDivElement;
}

interface AssistantTurnNodes {
  card: HTMLDivElement;
  bodyEl: HTMLDivElement;
  bodyText: Text;
  thinkingPre?: HTMLPreElement;
  thinkingText?: Text;
}

function makeKbd(label: string): HTMLElement {
  const el = document.createElement("kbd");
  el.textContent = label;
  return el;
}

function mountSessionApp(): void {
  const root = document.getElementById("app");
  if (!root || root.dataset.pane !== "session") return;

  const sessionId = root.dataset.sessionId || "unknown";
  let lastSeq = 0;
  let ws: WebSocket | null = null;
  let isConnected = false;
  let reconnectDelayMs = 400;
  let harnessLabel = inferHarnessLabel(sessionId);

  const shell = document.createElement("div");
  shell.className = "shell";

  // Compact topbar
  const topbar = document.createElement("div");
  topbar.className = "topbar";

  const statusDot = document.createElement("span");
  statusDot.className = "status-dot warn";

  const titleEl = document.createElement("span");
  titleEl.className = "title";
  titleEl.textContent = sessionId;

  const harnessPill = document.createElement("span");
  harnessPill.className = "pill";
  harnessPill.textContent = harnessLabel;

  const connPill = document.createElement("span");
  connPill.className = "pill subtle warn";
  connPill.textContent = "connecting";

  const spacer = document.createElement("div");
  spacer.className = "spacer";

  const abortBtn = document.createElement("button");
  abortBtn.type = "button";
  abortBtn.className = "btn";
  abortBtn.textContent = "Abort";
  abortBtn.title = "Abort current turn (Esc)";

  const handoffBtn = document.createElement("button");
  handoffBtn.type = "button";
  handoffBtn.className = "btn";
  handoffBtn.textContent = "Terminal";
  handoffBtn.title = "Switch session to terminal";
  handoffBtn.addEventListener("click", () => {
    if (ws?.readyState === WebSocket.OPEN) {
      ws.send(JSON.stringify({ type: "handoff.request", sessionId, target: "terminal" }));
    }
  });

  topbar.append(statusDot, titleEl, harnessPill, connPill, spacer, abortBtn, handoffBtn);

  // Scrollable stream area
  const streamWrap = document.createElement("div");
  streamWrap.className = "stream-wrap";

  const streamEl = document.createElement("div");
  streamEl.className = "stream";
  streamWrap.append(streamEl);

  // Purposeful Empty State
  const emptyState = document.createElement("div");
  emptyState.className = "empty-state";

  const emptyBadge = document.createElement("div");
  emptyBadge.className = "empty-badge";
  const emptyBadgeDot = document.createElement("span");
  emptyBadgeDot.className = "status-dot warn";
  const emptyBadgeText = document.createElement("span");
  emptyBadgeText.textContent = `${harnessLabel} · ${sessionId}`;
  emptyBadge.append(emptyBadgeDot, emptyBadgeText);

  const emptyTitle = document.createElement("h2");
  emptyTitle.className = "empty-title";
  emptyTitle.textContent = "Ready when you are";

  const emptySubtitle = document.createElement("p");
  emptySubtitle.className = "empty-subtitle";
  emptySubtitle.textContent = "Send a prompt below or pick a quick starter to begin this session.";

  const promptChipsEl = document.createElement("div");
  promptChipsEl.className = "prompt-chips";

  const shortcutHintsEl = document.createElement("div");
  shortcutHintsEl.className = "shortcut-hints";

  const addShortcutHint = (keys: string, label: string): void => {
    const span = document.createElement("span");
    span.className = "shortcut-hint";
    span.append(makeKbd(keys), document.createTextNode(label));
    shortcutHintsEl.append(span);
  };
  addShortcutHint("⌘↵", "Send");
  addShortcutHint("⎋", "Abort");
  addShortcutHint("⇧↵", "New line");

  emptyState.append(emptyBadge, emptyTitle, emptySubtitle, promptChipsEl, shortcutHintsEl);
  streamEl.append(emptyState);

  const hideEmptyState = (): void => {
    if (emptyState.parentElement) {
      emptyState.remove();
    }
  };

  // Composer dock + subtle status/voice strip
  const composerDock = document.createElement("div");
  composerDock.className = "composer-dock";

  const composerInner = document.createElement("div");
  composerInner.className = "composer-inner";

  const composer = document.createElement("div");
  composer.className = "composer";

  const input = document.createElement("textarea");
  input.rows = 1;
  input.placeholder = "Ask anything…";

  const sendBtn = document.createElement("button");
  sendBtn.type = "button";
  sendBtn.className = "send-btn";
  sendBtn.textContent = "Send";
  sendBtn.disabled = true;

  const autoResize = (): void => {
    input.style.height = "auto";
    input.style.height = `${Math.min(input.scrollHeight, 160)}px`;
  };

  const syncSendEnabled = (): void => {
    sendBtn.disabled = !isConnected || input.value.trim().length === 0;
  };

  input.addEventListener("input", () => {
    autoResize();
    syncSendEnabled();
  });

  const statusStrip = document.createElement("div");
  statusStrip.className = "status-strip";

  const statusLeft = document.createElement("div");
  statusLeft.className = "status-strip-left";

  const statusRight = document.createElement("div");
  statusRight.className = "status-strip-right";
  statusRight.append(makeKbd("⌘↵"), document.createTextNode("send"), makeKbd("⎋"), document.createTextNode("abort"));

  statusStrip.append(statusLeft, statusRight);

  composer.append(input, sendBtn);
  composerInner.append(composer, statusStrip);
  composerDock.append(composerInner);

  shell.append(topbar, streamWrap, composerDock);
  root.append(shell);

  let scrollQueued = false;
  const scrollToBottom = (): void => {
    if (scrollQueued) return;
    scrollQueued = true;
    const flush = (): void => {
      scrollQueued = false;
      streamWrap.scrollTop = streamWrap.scrollHeight;
    };
    if (typeof requestAnimationFrame === "function") {
      requestAnimationFrame(flush);
    } else {
      flush();
    }
  };

  const widgets = new Map<string, string>();
  let transientNote: string | null = null;
  let transientTimer: ReturnType<typeof setTimeout> | null = null;

  const renderStatusStrip = (): void => {
    statusLeft.textContent = "";
    if (transientNote) {
      const noteEl = document.createElement("span");
      noteEl.className = "voice-chip";
      const dot = document.createElement("span");
      dot.className = "status-dot warn";
      noteEl.append(dot, document.createTextNode(transientNote));
      statusLeft.append(noteEl);
      return;
    }

    if (widgets.size === 0) {
      const voiceChip = document.createElement("span");
      voiceChip.className = "voice-chip";
      const dot = document.createElement("span");
      dot.className = "status-dot";
      voiceChip.append(dot, document.createTextNode("Voice idle"));
      statusLeft.append(voiceChip);
      return;
    }

    for (const text of widgets.values()) {
      const item = document.createElement("span");
      item.className = "widget-item";
      item.textContent = text;
      statusLeft.append(item);
    }
  };

  const flashNote = (msg: string): void => {
    transientNote = msg;
    renderStatusStrip();
    if (transientTimer) clearTimeout(transientTimer);
    transientTimer = setTimeout(() => {
      transientNote = null;
      renderStatusStrip();
    }, 2200);
  };

  renderStatusStrip();

  const requestAbort = (): void => {
    if (!ws || ws.readyState !== WebSocket.OPEN) return;
    ws.send(JSON.stringify({ type: "turn.abort", sessionId, cancelQueued: false }));
    flashNote("Abort requested");
  };

  abortBtn.addEventListener("click", requestAbort);

  const sendPrompt = (): void => {
    const text = input.value.trim();
    if (!text || !ws || ws.readyState !== WebSocket.OPEN) return;
    hideEmptyState();
    ws.send(JSON.stringify({ type: "prompt.send", sessionId, text }));

    const userCard = document.createElement("div");
    userCard.className = "turn-card user";
    const hdr = document.createElement("div");
    hdr.className = "turn-header";
    hdr.textContent = "Cameron";
    const body = document.createElement("div");
    body.className = "turn-body";
    body.textContent = text;
    userCard.append(hdr, body);
    streamEl.append(userCard);
    scrollToBottom();

    input.value = "";
    autoResize();
    syncSendEnabled();
  };

  sendBtn.addEventListener("click", sendPrompt);
  input.addEventListener("keydown", (e) => {
    if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
      e.preventDefault();
      sendPrompt();
    } else if (e.key === "Escape") {
      e.preventDefault();
      requestAbort();
    }
  });

  window.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && document.activeElement !== input) {
      requestAbort();
    }
  });

  // Wire quick prompt chips
  for (const item of QUICK_PROMPTS) {
    const chip = document.createElement("button");
    chip.type = "button";
    chip.className = "prompt-chip";
    chip.textContent = item.label;
    chip.addEventListener("click", (e) => {
      input.value = item.prompt;
      autoResize();
      syncSendEnabled();
      input.focus();
      if ((e.metaKey || e.ctrlKey) && isConnected) {
        sendPrompt();
      }
    });
    promptChipsEl.append(chip);
  }

  const messageNodes = new Map<string, AssistantTurnNodes>();
  const toolCards = new Map<string, ToolCardNodes>();

  const setConnectionState = (tone: "ok" | "warn" | "err", label: string): void => {
    isConnected = tone === "ok";
    statusDot.className = `status-dot ${tone}`;
    emptyBadgeDot.className = `status-dot ${tone}`;
    connPill.className = `pill subtle ${tone}`;
    connPill.textContent = label;
    syncSendEnabled();
  };

  const renderEvent = (ev: Record<string, unknown>): void => {
    const type = String(ev.type || "");

    if (type === "session.state") {
      harnessLabel = inferHarnessLabel(sessionId, typeof ev.harness === "string" ? ev.harness : undefined);
      const model = typeof ev.model === "string" && ev.model.trim() ? ev.model.trim() : "";
      const cwd = typeof ev.cwd === "string" && ev.cwd.trim() ? ev.cwd.trim() : "";
      harnessPill.textContent = model ? `${harnessLabel} · ${model}` : harnessLabel;
      emptyBadgeText.textContent = `${harnessLabel} · ${sessionId}`;
      if (cwd) {
        emptySubtitle.textContent = model ? `${model} · ${cwd}` : cwd;
      }
      return;
    }

    if (type === "turn.delta") {
      hideEmptyState();
      const msgId = String(ev.messageId || "stream");
      const kind = String(ev.kind || "text");
      let nodes = messageNodes.get(msgId);
      if (!nodes) {
        const card = document.createElement("div");
        card.className = "turn-card assistant";
        const hdr = document.createElement("div");
        hdr.className = "turn-header";
        hdr.textContent = harnessLabel;
        const bodyEl = document.createElement("div");
        bodyEl.className = "turn-body";
        const bodyText = document.createTextNode("");
        bodyEl.append(bodyText);
        card.append(hdr, bodyEl);
        streamEl.append(card);
        nodes = { card, bodyEl, bodyText };
        messageNodes.set(msgId, nodes);
      }

      const delta = String(ev.delta || "");
      if (kind === "thinking") {
        if (!nodes.thinkingPre || !nodes.thinkingText) {
          const details = document.createElement("details");
          details.className = "turn-thinking";
          const summary = document.createElement("summary");
          summary.textContent = "Reasoning";
          const pre = document.createElement("pre");
          const thinkingText = document.createTextNode("");
          pre.append(thinkingText);
          details.append(summary, pre);
          nodes.card.insertBefore(details, nodes.bodyEl);
          nodes.thinkingPre = pre;
          nodes.thinkingText = thinkingText;
        }
        nodes.thinkingText.appendData(delta);
      } else {
        nodes.bodyText.appendData(delta);
      }
      scrollToBottom();
      return;
    }

    if (type === "tool.call") {
      hideEmptyState();
      const toolUseId = String(ev.toolUseId || `tool_${toolCards.size + 1}`);
      const name = String(ev.name || "tool");
      const preview = formatToolPreview(ev.input);

      const details = document.createElement("details");
      details.className = "tool-card";

      const summary = document.createElement("summary");
      const chevron = document.createElement("span");
      chevron.className = "tool-chevron";
      chevron.textContent = "▸";

      const nameEl = document.createElement("span");
      nameEl.className = "tool-name";
      nameEl.textContent = name;

      const previewEl = document.createElement("span");
      previewEl.className = "tool-preview";
      previewEl.textContent = preview;

      const statusEl = document.createElement("span");
      statusEl.className = "tool-status pending";
      statusEl.textContent = "running";

      summary.append(chevron, nameEl, previewEl, statusEl);

      const bodyEl = document.createElement("div");
      bodyEl.className = "tool-body";
      const inLabel = document.createElement("div");
      inLabel.className = "tool-section-label";
      inLabel.textContent = "Input";
      const inPre = document.createElement("pre");
      inPre.textContent =
        typeof ev.input === "string" ? ev.input : JSON.stringify(ev.input ?? {}, null, 2);
      bodyEl.append(inLabel, inPre);

      details.append(summary, bodyEl);
      streamEl.append(details);
      toolCards.set(toolUseId, { details, statusEl, bodyEl });
      scrollToBottom();
      return;
    }

    if (type === "tool.result") {
      hideEmptyState();
      const toolUseId = typeof ev.toolUseId === "string" ? ev.toolUseId : "";
      const isError = Boolean(ev.isError);
      const outputText = stripAnsi(
        typeof ev.output === "string" ? ev.output : JSON.stringify(ev.output ?? "", null, 2),
      );

      const existing = toolUseId ? toolCards.get(toolUseId) : undefined;
      if (existing) {
        existing.statusEl.className = `tool-status ${isError ? "err" : "ok"}`;
        existing.statusEl.textContent = isError ? "error" : "ok";

        const outLabel = document.createElement("div");
        outLabel.className = "tool-section-label";
        outLabel.textContent = isError ? "Error" : "Output";
        const outPre = document.createElement("pre");
        outPre.textContent = outputText;
        existing.bodyEl.append(outLabel, outPre);
        scrollToBottom();
        return;
      }

      const details = document.createElement("details");
      details.className = "tool-card";
      const summary = document.createElement("summary");
      const chevron = document.createElement("span");
      chevron.className = "tool-chevron";
      chevron.textContent = "▸";
      const nameEl = document.createElement("span");
      nameEl.className = "tool-name";
      nameEl.textContent = "tool.result";
      const previewEl = document.createElement("span");
      previewEl.className = "tool-preview";
      previewEl.textContent = formatToolPreview(outputText);
      const statusEl = document.createElement("span");
      statusEl.className = `tool-status ${isError ? "err" : "ok"}`;
      statusEl.textContent = isError ? "error" : "ok";
      summary.append(chevron, nameEl, previewEl, statusEl);

      const bodyEl = document.createElement("div");
      bodyEl.className = "tool-body";
      const outPre = document.createElement("pre");
      outPre.textContent = outputText;
      bodyEl.append(outPre);

      details.append(summary, bodyEl);
      streamEl.append(details);
      scrollToBottom();
      return;
    }

    if (type === "turn.summary") {
      hideEmptyState();
      const card = document.createElement("div");
      card.className = "turn-card summary";
      const hdr = document.createElement("div");
      hdr.className = "turn-header";
      hdr.textContent = "Turn summary";
      const body = document.createElement("div");
      body.className = "turn-body";
      body.textContent = String(ev.summary || "");
      card.append(hdr, body);

      if (Array.isArray(ev.filesChanged) && ev.filesChanged.length > 0) {
        const chips = document.createElement("div");
        chips.className = "file-chips";
        for (const f of ev.filesChanged) {
          const chip = document.createElement("span");
          chip.className = "file-chip";
          chip.textContent = String(f);
          chips.append(chip);
        }
        card.append(chips);
      }

      streamEl.append(card);
      scrollToBottom();
      return;
    }

    if (type === "widget.update") {
      const key = String(ev.key || "widget");
      const formatted = Array.isArray(ev.lines) ? formatWidgetPill(key, ev.lines) : "";
      if (formatted) widgets.set(key, formatted);
      else widgets.delete(key);
      renderStatusStrip();
    }
  };

  const connect = (): void => {
    const url = wsUrlForSession(window.location, sessionId, lastSeq);
    ws = new WebSocket(url);
    ws.addEventListener("open", () => {
      reconnectDelayMs = 400;
      setConnectionState("ok", "connected");
    });
    ws.addEventListener("message", (msg) => {
      try {
        const parsed = JSON.parse(String(msg.data)) as LoggedEnvelope;
        const { seq, event } = unwrapRelayEnvelope(parsed);
        if (seq !== null && seq > lastSeq) lastSeq = seq;
        renderEvent(event);
      } catch {
        // Ignore malformed frames.
      }
    });
    ws.addEventListener("close", () => {
      setConnectionState("warn", "reconnecting…");
      setTimeout(connect, reconnectDelayMs);
      reconnectDelayMs = Math.min(reconnectDelayMs * 2, 5000);
    });
  };

  connect();
}

if (typeof document !== "undefined") {
  mountSessionApp();
}
