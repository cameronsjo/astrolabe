import { expect, test } from "bun:test";
import { createMarkdownEditorState, findMatchesInText, findStateField, setFindQuery } from "../src/doc.ts";
import { lineEnding } from "../src/save.ts";
import {
  formatToolPreview,
  formatWidgetPill,
  inferHarnessLabel,
  stripAnsi,
  unwrapRelayEnvelope,
  wsUrlForSession,
} from "../src/session.ts";
import {
  findHeadingLine,
  parseTextfoldDocument,
  setAllLevels,
  setSectionLevel,
  setTextfoldDoc,
  textfoldStateField,
} from "../src/textfold-extension.ts";

test("a file goes through the editor unchanged, in its own line endings, whatever the fold levels show", () => {
  const files = [
    "",
    "no newline at the end",
    "# Title\n\n- item\n  - `code` & _nuance_\n\n\n```ts\nconst a = 1;\t// tab\n```\n",
    "---\ntitle: caf\u00e9 \u{1f600}\n---\n\ntrailing spaces  \n",
    "# Windows\r\n\r\nline\r\n",
  ];

  const sampleFold = parseTextfoldDocument({
    sections: [
      {
        id: "s1",
        heading: "Overview",
        levels: {
          full: "Full text",
          brief: "Brief summary",
          key: "Key point",
          takeaway: "Takeaway",
          topic: "Topic",
        },
      },
    ],
  });
  expect(sampleFold).not.toBeNull();

  for (const raw of files) {
    const text = () => state.doc.sliceString(0, undefined, lineEnding(raw));
    let state = createMarkdownEditorState(raw);
    expect(text()).toBe(raw);

    // Apply textfold document + level switching effects: canonical markdown bytes MUST remain untouched.
    state = state.update({ effects: setTextfoldDoc.of(sampleFold) }).state;
    state = state.update({ effects: setSectionLevel.of({ sectionId: "s1", level: "takeaway" }) }).state;
    state = state.update({ effects: setAllLevels.of("brief") }).state;
    expect(state.field(textfoldStateField).sectionLevels.s1).toBe("brief");
    expect(text()).toBe(raw);
  }
});

test("textfold parser and heading matcher handle all 5 disclosure levels", () => {
  const doc = parseTextfoldDocument({
    sections: [
      {
        id: "sec_arch",
        heading: "Architecture",
        levels: { full: "A", brief: "B", key: "K", takeaway: "T", topic: "Top" },
      },
    ],
  });
  expect(doc?.sections.length).toBe(1);
  expect(doc?.sections[0]?.levels.takeaway).toBe("T");
  expect(findHeadingLine("# Intro\n\n## Architecture\nBody", "Architecture")).toBe(3);
  expect(findHeadingLine("# Intro\nBody", "Missing")).toBeNull();
});

test("session SPA builds lastSeq replay WebSocket URLs and unwraps logged envelopes", () => {
  expect(wsUrlForSession({ host: "127.0.0.1:48110", protocol: "http:" }, "ses_42", 7)).toBe(
    "ws://127.0.0.1:48110/session/ses_42/ws?lastSeq=7",
  );
  const unwrapped = unwrapRelayEnvelope({ seq: 9, event: { type: "turn.delta", delta: "hi" } });
  expect(unwrapped).toEqual({ seq: 9, event: { type: "turn.delta", delta: "hi" } });
  const raw = unwrapRelayEnvelope({ type: "turn.delta", delta: "live" });
  expect(raw).toEqual({ seq: null, event: { type: "turn.delta", delta: "live" } });
});

test("session helpers infer harness labels and format compact tool previews", () => {
  expect(inferHarnessLabel("pi-live")).toBe("Pi");
  expect(inferHarnessLabel("claude-42")).toBe("Claude Code");
  expect(inferHarnessLabel("cc-5e6f7a8b")).toBe("Claude Code");
  expect(inferHarnessLabel("cx-5e6f7a8b")).toBe("Codex");
  expect(inferHarnessLabel("custom-1", "codex")).toBe("Codex");
  expect(inferHarnessLabel("ses_99")).toBe("Astrolabe");

  expect(formatToolPreview({ command: "bun test test/" })).toBe("bun test test/");
  expect(formatToolPreview({ file_path: "/tmp/example.md" })).toBe("/tmp/example.md");
  expect(formatToolPreview({})).toBe("");
  expect(formatToolPreview("a".repeat(100)).length).toBe(72);
  expect(formatToolPreview("\x1b[32mok\x1b[39m done")).toBe("ok done");
});

test("stripAnsi and formatWidgetPill strip CSI/OSC escapes and avoid duplicate key prefixes", () => {
  expect(stripAnsi("\x1b[38;5;5mworktree: non-git\x1b[39m")).toBe("worktree: non-git");
  expect(stripAnsi("\x1b]8;;https://example.com\x07link\x1b]8;;\x07")).toBe("link");
  expect(stripAnsi("\x1b]0;title\x1b\\\x1b[1;33mready\x1b[0m")).toBe("ready");

  // Duplicate prefix already present (case-insensitive)
  expect(formatWidgetPill("worktree", ["\x1b[38;5;5mworktree: non-git\x1b[39m"])).toBe("worktree: non-git");
  expect(formatWidgetPill("worktree", ["Worktree: feat-branch"])).toBe("Worktree: feat-branch");

  // No prefix in value -> prepend key
  expect(formatWidgetPill("pi-voice", ["\x1b[32mlistening\x1b[39m", "mic-1"])).toBe("pi-voice: listening · mic-1");

  // Empty/ANSI-only lines -> empty string (removes pill)
  expect(formatWidgetPill("worktree", ["\x1b[39m   "])).toBe("");
});

test("doc find-in-doc highlights matches with wrap-around navigation and leaves canonical markdown bytes untouched", () => {
  const sample = "# Astrolabe\n\nAlpha beta alpha.\nALPHA again.\n";
  expect(findMatchesInText(sample, "alpha")).toEqual([
    { from: 13, to: 18 },
    { from: 24, to: 29 },
    { from: 31, to: 36 },
  ]);

  // "İ" is longer in lower case: matches after it stay where they are in the document.
  expect(findMatchesInText("\u0130zmir \u0130 end", "end")).toEqual([{ from: 8, to: 11 }]);
  expect(findMatchesInText("\u0130zmir", "izmir")).toEqual([{ from: 0, to: 5 }]);

  let state = createMarkdownEditorState(sample);
  state = state.update({ effects: setFindQuery.of({ query: "alpha", activeIndex: 0 }) }).state;
  expect(state.field(findStateField).matches.length).toBe(3);
  expect(state.field(findStateField).activeIndex).toBe(0);

  // Wrap backwards from 0 -> 2
  state = state.update({ effects: setFindQuery.of({ query: "alpha", activeIndex: -1 }) }).state;
  expect(state.field(findStateField).activeIndex).toBe(2);

  // Clear find query
  state = state.update({ effects: setFindQuery.of({ query: "", activeIndex: 0 }) }).state;
  expect(state.field(findStateField).matches.length).toBe(0);
  expect(state.doc.toString()).toBe(sample);
});
