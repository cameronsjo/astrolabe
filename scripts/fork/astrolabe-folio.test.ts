// FORK(astrolabe-folio): unit tests for the pure Study Folio helpers.
import { test, expect } from "bun:test";
import { readFileSync } from "node:fs";
import { isValidFolioId, parseIndex, filterItems, sanitizePreviewMarkdown, openInDocArgs } from "../../defaults/mods/astrolabe-folio/folio.js";

test("astrolabe-folio: id validation rejects traversal and bad characters", () => {
  expect(isValidFolioId("brief-1")).toBe(true);
  expect(isValidFolioId("note_2")).toBe(true);
  for (const bad of ["", "../evil", "-lead", "a/b", "a b", "x".repeat(65)]) {
    expect(isValidFolioId(bad)).toBe(false);
  }
});

test("astrolabe-folio: parseIndex normalizes, deduplicates, sanitizes, and sorts newest first", () => {
  const raw = JSON.stringify({
    version: 1,
    items: [
      { id: "old", kind: "brief", title: "Old\u202e Brief", version: 2, updatedAtMs: 100, nodeId: "compute-east" },
      { id: "../bad", kind: "note", title: "Ignored", updatedAtMs: 999 },
      { id: "new", kind: "unknown", title: "New Note", summary: "Summary", room: "desk", updatedAtMs: 500, nodeId: "../bad" },
      { id: "new", kind: "brief", title: "Duplicate", updatedAtMs: 600 },
    ],
  });
  const items = parseIndex(raw);
  expect(items.map((i) => i.id)).toEqual(["new", "old"]);
  expect(items[0]).toMatchObject({ kind: "note", version: 1, nodeId: "local", room: "desk" });
  expect(items[1]).toMatchObject({ kind: "brief", title: "Old Brief", version: 2, nodeId: "compute-east" });
  expect(parseIndex("{bad")).toEqual([]);
  expect(parseIndex("")).toEqual([]);
});

test("astrolabe-folio: filterItems matches kind and text query across fields", () => {
  const items = parseIndex(JSON.stringify({
    items: [
      { id: "a", kind: "brief", title: "Morning Brief", room: "desk", nodeId: "local", updatedAtMs: 2 },
      { id: "b", kind: "proposal", title: "Vault Edit", room: "library", nodeId: "compute-east", updatedAtMs: 1 },
    ],
  }));
  expect(filterItems(items, "brief", "").map((i) => i.id)).toEqual(["a"]);
  expect(filterItems(items, "all", "compute-east").map((i) => i.id)).toEqual(["b"]);
  expect(filterItems(items, "all", "missing")).toEqual([]);
});

test("astrolabe-folio: sanitizePreviewMarkdown neutralizes inline, reference, and local images", () => {
  const input = "Hi ![track](https://example.com/p.png) ![ref][r] ![esc\\]x](file:///etc/passwd) ![angle](<https://evil.test/x>) **ok**";
  const out = sanitizePreviewMarkdown(input);
  expect(out).not.toContain("![");
  expect(out.match(/!\u2060\[/g)?.length).toBe(4);
  expect(out).toContain("**ok**");
});

test("astrolabe-folio: main.js disables raw HTML and awaits FolderWatch directly", () => {
  const src = readFileSync(new URL("../../defaults/mods/astrolabe-folio/main.js", import.meta.url), "utf8");
  expect(src).toContain(".raw_html(false)");
  expect(src).toContain("await this.watch");
  expect(src).not.toContain("this.watch.next");
  expect(src).not.toContain('"transparent"');
  expect(src).not.toContain("'transparent'");
});

test("astrolabe-folio: openInDocArgs always marks untrusted true and rejects bad ids/paths", () => {
  expect(openInDocArgs("/home/op/.local/state/astrolabe/folio", "brief-1", "down")).toEqual({
    direction: "down",
    mod: "astrolabe-doc",
    props: { file: "/home/op/.local/state/astrolabe/folio/brief-1.md", untrusted: true },
  });
  expect(openInDocArgs("/home/op/.local/state/astrolabe/folio", "../evil")).toBeNull();
  expect(openInDocArgs("relative/dir", "brief-1")).toBeNull();
});
