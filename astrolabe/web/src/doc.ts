import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { markdown } from "@codemirror/lang-markdown";
import { HighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { Compartment, EditorState, StateEffect, StateField, type Extension } from "@codemirror/state";
import { Decoration, EditorView, highlightActiveLine, keymap, lineNumbers } from "@codemirror/view";
import { tags as t } from "@lezer/highlight";
import { createSaver, lineEnding } from "./save.ts";
import {
  parseTextfoldDocument,
  setAllLevels,
  setTextfoldDoc,
  TEXTFOLD_LEVELS,
  textfoldExtension,
  type TextfoldLevel,
} from "./textfold-extension.ts";

interface FileApiPayload {
  path: string;
  content: string;
  sha256: string;
  isInstructionFile: boolean;
}

export interface FindMatch {
  from: number;
  to: number;
}

export interface FindState {
  query: string;
  activeIndex: number;
  matches: readonly FindMatch[];
}

// "İ" is the one character whose lower case is longer, which would move every match after it.
const lowered = (text: string): string => text.replace(/\u0130/g, "i").toLowerCase();

/** Case-insensitive substring search returning document byte/char offsets. */
export function findMatchesInText(text: string, query: string): FindMatch[] {
  if (!query) return [];
  const needle = lowered(query);
  const haystack = lowered(text);
  const out: FindMatch[] = [];
  let start = 0;
  while (start <= haystack.length - needle.length) {
    const idx = haystack.indexOf(needle, start);
    if (idx === -1) break;
    out.push({ from: idx, to: idx + needle.length });
    start = idx + needle.length;
  }
  return out;
}

export const setFindQuery = StateEffect.define<{ query: string; activeIndex?: number }>();

const matchMark = Decoration.mark({ class: "cm-find-match" });
const activeMatchMark = Decoration.mark({ class: "cm-find-match-active" });

export const findStateField = StateField.define<FindState>({
  create: () => ({ query: "", activeIndex: 0, matches: [] }),
  update(value, tr) {
    let query = value.query;
    let activeIndex = value.activeIndex;
    let changed = tr.docChanged;

    for (const effect of tr.effects) {
      if (effect.is(setFindQuery)) {
        query = effect.value.query;
        activeIndex = effect.value.activeIndex ?? 0;
        changed = true;
      }
    }

    if (!changed) return value;
    if (!query) return { query: "", activeIndex: 0, matches: [] };

    const matches = findMatchesInText(tr.state.doc.toString(), query);
    const clampedIndex = matches.length === 0 ? 0 : ((activeIndex % matches.length) + matches.length) % matches.length;
    return { query, activeIndex: clampedIndex, matches };
  },
});

const findDecorations = EditorView.decorations.compute([findStateField], (state) => {
  const fs = state.field(findStateField);
  if (fs.matches.length === 0) return Decoration.none;
  return Decoration.set(
    fs.matches.map((m, i) => (i === fs.activeIndex ? activeMatchMark : matchMark).range(m.from, m.to)),
    true,
  );
});

const artificerMarkdownHighlight = HighlightStyle.define([
  { tag: t.heading1, fontSize: "1.62em", fontWeight: "700", color: "#e8e6e1", letterSpacing: "-0.02em", lineHeight: "1.35" },
  { tag: t.heading2, fontSize: "1.3em", fontWeight: "650", color: "#e8e6e1", letterSpacing: "-0.015em", lineHeight: "1.4" },
  { tag: t.heading3, fontSize: "1.12em", fontWeight: "600", color: "#dbbb6f" },
  { tag: [t.heading4, t.heading5, t.heading6], fontWeight: "600", color: "#c5c8c6" },
  { tag: t.processingInstruction, color: "#737b8c" },
  { tag: t.strong, fontWeight: "650", color: "#e8e6e1" },
  { tag: t.emphasis, fontStyle: "italic", color: "#c5c8c6" },
  { tag: t.strikethrough, textDecoration: "line-through", color: "#9aa2b3" },
  { tag: t.link, color: "#9bc1bf", textDecoration: "underline", textUnderlineOffset: "3px" },
  { tag: t.url, color: "#7da6a4", fontFamily: "var(--mono)", fontSize: "0.9em" },
  { tag: t.monospace, fontFamily: "var(--mono)", fontSize: "0.88em", color: "#dbbb6f", backgroundColor: "rgba(232,230,225,0.06)", borderRadius: "4px", padding: "1px 4px" },
  { tag: t.quote, color: "#9aa2b3", fontStyle: "italic" },
  { tag: t.list, color: "#dbbb6f" },
  { tag: t.meta, color: "#737b8c" },
]);

/** Create a headless/browser CodeMirror 6 state for lossless canonical Markdown editing. */
export function createMarkdownEditorState(initialContent: string, extraExtensions: readonly Extension[] = []): EditorState {
  return EditorState.create({
    doc: initialContent,
    extensions: [
      EditorView.lineWrapping,
      highlightActiveLine(),
      history(),
      markdown(),
      syntaxHighlighting(artificerMarkdownHighlight),
      keymap.of([...defaultKeymap, ...historyKeymap]),
      findStateField,
      findDecorations,
      textfoldExtension(),
      ...extraExtensions,
    ],
  });
}

function splitBreadcrumb(fullPath: string): { dir: string; name: string } {
  const parts = fullPath.split("/").filter(Boolean);
  const name = parts.pop() || fullPath || "Untitled.md";
  const parent = parts.slice(-2).join("/");
  return { dir: parent ? `${parent}/` : "", name };
}

function mountDocApp(): void {
  const root = document.getElementById("app");
  if (!root || root.dataset.pane !== "doc") return;

  const docPath = root.dataset.docPath || "";
  let eol: "\r\n" | "\n" = "\n";
  let isInstructionFile = false;
  let focusMode = false;
  let typewriterMode = false;
  let showLineNumbers = false;
  const lineNumberCompartment = new Compartment();
  let view: EditorView | null = null;

  const shell = document.createElement("div");
  shell.className = "shell";

  const topbar = document.createElement("div");
  topbar.className = "topbar";

  const dot = document.createElement("span");
  dot.className = "status-dot";

  const titleEl = document.createElement("span");
  titleEl.className = "title";
  const { dir, name } = splitBreadcrumb(docPath);
  if (dir) {
    const dirSpan = document.createElement("span");
    dirSpan.className = "path-muted";
    dirSpan.textContent = dir;
    titleEl.append(dirSpan);
  }
  titleEl.append(document.createTextNode(name));

  const statusPill = document.createElement("span");
  statusPill.className = "pill subtle";
  statusPill.textContent = "loading";

  const setStatus = (tone: "ok" | "warn" | "err" | "", label: string): void => {
    dot.className = tone ? `status-dot ${tone}` : "status-dot";
    statusPill.className = tone ? `pill subtle ${tone}` : "pill subtle";
    statusPill.textContent = label;
  };

  const spacer = document.createElement("div");
  spacer.className = "spacer";

  const viewGroup = document.createElement("div");
  viewGroup.className = "topbar-group";

  const focusBtn = document.createElement("button");
  focusBtn.type = "button";
  focusBtn.className = "btn";
  focusBtn.textContent = "Focus";
  focusBtn.addEventListener("click", () => {
    focusMode = !focusMode;
    focusBtn.classList.toggle("active", focusMode);
    editorHost.classList.toggle("focus-mode", focusMode);
  });

  const typeBtn = document.createElement("button");
  typeBtn.type = "button";
  typeBtn.className = "btn";
  typeBtn.textContent = "Typewriter";
  typeBtn.addEventListener("click", () => {
    typewriterMode = !typewriterMode;
    typeBtn.classList.toggle("active", typewriterMode);
  });

  const linesBtn = document.createElement("button");
  linesBtn.type = "button";
  linesBtn.className = "btn";
  linesBtn.textContent = "Lines";
  linesBtn.addEventListener("click", () => {
    showLineNumbers = !showLineNumbers;
    linesBtn.classList.toggle("active", showLineNumbers);
    view?.dispatch({
      effects: lineNumberCompartment.reconfigure(showLineNumbers ? lineNumbers() : []),
    });
  });

  const findBtn = document.createElement("button");
  findBtn.type = "button";
  findBtn.className = "btn";
  findBtn.textContent = "Find";
  findBtn.title = "Find in document (Cmd+F)";

  viewGroup.append(focusBtn, typeBtn, linesBtn, findBtn);

  const divider = document.createElement("span");
  divider.className = "topbar-divider";

  const actionGroup = document.createElement("div");
  actionGroup.className = "topbar-group";

  const levelSelect = document.createElement("select");
  levelSelect.className = "btn";
  for (const lvl of TEXTFOLD_LEVELS) {
    const opt = document.createElement("option");
    opt.value = lvl;
    opt.textContent = `Fold: ${lvl}`;
    levelSelect.append(opt);
  }
  levelSelect.addEventListener("change", () => {
    view?.dispatch({ effects: setAllLevels.of(levelSelect.value as TextfoldLevel) });
  });

  const saveBtn = document.createElement("button");
  saveBtn.type = "button";
  saveBtn.className = "btn primary";
  saveBtn.textContent = "Save";

  const saver = createSaver({
    content: () => view?.state.doc.sliceString(0, undefined, eol) ?? "",
    send: async (content, expectedSha256) => {
      const resp = await fetch("/doc/api/files", {
        method: "PUT",
        headers: { "content-type": "application/json" },
        // An instruction file was confirmed in saveFile.
        body: JSON.stringify({ path: docPath, content, expectedSha256, confirmInstructionWrite: isInstructionFile }),
        // The next save waits for this one, so one that gets no answer has to end.
        signal: AbortSignal.timeout(30_000),
      });
      if (resp.status === 409) return { error: "conflict" };
      if (!resp.ok) return { error: `error ${resp.status}` };
      return { sha256: ((await resp.json()) as FileApiPayload).sha256 };
    },
    read: async () => {
      const resp = await fetch(`/doc/api/files?path=${encodeURIComponent(docPath)}`, { signal: AbortSignal.timeout(30_000) });
      if (!resp.ok) throw new Error(`error ${resp.status}`);
      return (await resp.json()) as FileApiPayload;
    },
    status: setStatus,
  });

  const saveFile = async (): Promise<void> => {
    if (!view || !docPath) return;
    if (
      isInstructionFile &&
      !window.confirm(`You are modifying an agent instruction file (${docPath}). Confirm write?`)
    ) {
      return;
    }
    await saver.save();
  };

  saveBtn.addEventListener("click", () => void saveFile());
  actionGroup.append(levelSelect, saveBtn);
  topbar.append(dot, titleEl, statusPill, spacer, viewGroup, divider, actionGroup);

  const editorHost = document.createElement("div");
  editorHost.className = "editor-host";

  // Built-in floating Find-in-Doc bar (Cmd+F)
  const findBar = document.createElement("div");
  findBar.className = "find-bar hidden";

  const findInput = document.createElement("input");
  findInput.type = "text";
  findInput.className = "find-input";
  findInput.placeholder = "Find in document…";

  const findCount = document.createElement("span");
  findCount.className = "find-count";

  const prevBtn = document.createElement("button");
  prevBtn.type = "button";
  prevBtn.className = "btn";
  prevBtn.textContent = "↑";
  prevBtn.title = "Previous match (Shift+Enter)";

  const nextBtn = document.createElement("button");
  nextBtn.type = "button";
  nextBtn.className = "btn";
  nextBtn.textContent = "↓";
  nextBtn.title = "Next match (Enter)";

  const closeFindBtn = document.createElement("button");
  closeFindBtn.type = "button";
  closeFindBtn.className = "btn";
  closeFindBtn.textContent = "✕";
  closeFindBtn.title = "Close (Esc)";

  findBar.append(findInput, findCount, prevBtn, nextBtn, closeFindBtn);
  editorHost.append(findBar);

  const updateFindDisplay = (): void => {
    if (!view) return;
    const fs = view.state.field(findStateField);
    if (!fs.query) {
      findCount.textContent = "";
      return;
    }
    if (fs.matches.length === 0) {
      findCount.textContent = "0 / 0";
      return;
    }
    findCount.textContent = `${fs.activeIndex + 1} / ${fs.matches.length}`;
    const active = fs.matches[fs.activeIndex];
    if (active) {
      view.dispatch({
        effects: EditorView.scrollIntoView(active.from, { y: "center" }),
      });
    }
  };

  const applyFind = (query: string, activeIndex = 0): void => {
    if (!view) return;
    view.dispatch({ effects: setFindQuery.of({ query, activeIndex }) });
    updateFindDisplay();
  };

  const stepFind = (delta: number): void => {
    if (!view) return;
    const fs = view.state.field(findStateField);
    if (!fs.query) return;
    applyFind(fs.query, fs.activeIndex + delta);
  };

  const openFindBar = (): void => {
    findBar.classList.remove("hidden");
    findBtn.classList.add("active");
    if (view) {
      const sel = view.state.selection.main;
      if (!sel.empty && sel.to - sel.from <= 120) {
        const selected = view.state.doc.sliceString(sel.from, sel.to);
        if (!selected.includes("\n")) {
          findInput.value = selected;
        }
      }
    }
    applyFind(findInput.value, 0);
    findInput.focus();
    findInput.select();
  };

  const closeFindBar = (): void => {
    findBar.classList.add("hidden");
    findBtn.classList.remove("active");
    if (view) {
      view.dispatch({ effects: setFindQuery.of({ query: "", activeIndex: 0 }) });
      view.focus();
    }
    findCount.textContent = "";
  };

  findBtn.addEventListener("click", () => {
    if (findBar.classList.contains("hidden")) openFindBar();
    else closeFindBar();
  });
  findInput.addEventListener("input", () => applyFind(findInput.value, 0));
  findInput.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      stepFind(e.shiftKey ? -1 : 1);
    } else if (e.key === "Escape") {
      e.preventDefault();
      closeFindBar();
    }
  });
  prevBtn.addEventListener("click", () => stepFind(-1));
  nextBtn.addEventListener("click", () => stepFind(1));
  closeFindBtn.addEventListener("click", closeFindBar);

  shell.append(topbar, editorHost);
  root.append(shell);

  const typewriterExt = EditorView.updateListener.of((update) => {
    if (update.docChanged) {
      setStatus("warn", "modified");
      if (!findBar.classList.contains("hidden")) {
        updateFindDisplay();
      }
    }
    if (typewriterMode && update.selectionSet) {
      const head = update.state.selection.main.head;
      update.view.dispatch({
        effects: EditorView.scrollIntoView(head, { y: "center" }),
      });
    }
  });

  const docKeymap = keymap.of([
    {
      key: "Mod-s",
      run: () => {
        void saveFile();
        return true;
      },
    },
    {
      key: "Mod-f",
      run: () => {
        openFindBar();
        return true;
      },
    },
  ]);

  window.addEventListener("keydown", (e) => {
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "f") {
      e.preventDefault();
      openFindBar();
    }
  });

  void (async () => {
    try {
      const res = await fetch(`/doc/api/files?path=${encodeURIComponent(docPath)}`);
      if (!res.ok) {
        setStatus("err", `error ${res.status}`);
        return;
      }
      const data = (await res.json()) as FileApiPayload;
      saver.opened(data.sha256);
      eol = lineEnding(data.content);
      isInstructionFile = data.isInstructionFile;
      setStatus("ok", isInstructionFile ? "instruction" : "saved");

      view = new EditorView({
        state: createMarkdownEditorState(data.content, [
          lineNumberCompartment.of([]),
          typewriterExt,
          docKeymap,
        ]),
        parent: editorHost,
      });

      const tfRes = await fetch(`/doc/api/textfold?path=${encodeURIComponent(docPath)}`);
      if (tfRes.ok) {
        const tfJson = parseTextfoldDocument(await tfRes.json());
        if (tfJson) view.dispatch({ effects: setTextfoldDoc.of(tfJson) });
      }
    } catch {
      setStatus("err", "offline");
    }
  })();
}

if (typeof document !== "undefined") {
  mountDocApp();
}
