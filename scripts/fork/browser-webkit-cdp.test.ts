// FORK(browser): Unit tests for src/browser/webkit.js CDP helpers (#550, #551, #231).
// Uses minimal zero-dependency DOM mocks so it runs anywhere under `bun test`.
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const WEBKIT_JS = readFileSync(join(import.meta.dir, "../../src/browser/webkit.js"), "utf8");

type Rect = { left: number; top: number; right: number; bottom: number; width: number; height: number };
const rect = (left: number, top: number, width: number, height: number): Rect => ({
  left,
  top,
  right: left + width,
  bottom: top + height,
  width,
  height,
});

type Style = { display: string; visibility: string; opacity: string; fontSize: string; overflowX: string; overflowY: string };

// The page's document, as every mock node's ownerDocument (set by loadCdp).
let mockDocument: unknown = null;
// The page's window (set by loadCdp).
let mockWindow: Record<string, any> = {};

class MockNode {
  get ownerDocument() {
    return mockDocument;
  }
  nodeType: number;
  nodeName: string;
  isConnected = true;
  parentElement: MockElement | null = null;
  childNodes: MockNode[] = [];
  constructor(nodeType: number, nodeName: string) {
    this.nodeType = nodeType;
    this.nodeName = nodeName;
  }
}

class MockText extends MockNode {
  data: string;
  _rects: Rect[];
  constructor(data: string, rects: Rect[] = []) {
    super(3, "#text");
    this.data = data;
    this._rects = rects;
  }
}

class MockElement extends MockNode {
  localName: string;
  tagName: string;
  id: string;
  hidden = false;
  type = "";
  value = "";
  attrs = new Map<string, string>();
  style: Style;
  _rects: Rect[];
  _bbox: Rect;
  _checkVisibility?: (opts?: { visibilityProperty?: boolean; opacityProperty?: boolean }) => boolean;
  shadowRoot: { childNodes: MockNode[]; elementFromPoint?: (x: number, y: number) => MockElement | null } | null = null;
  labels: MockElement[] = [];

  constructor(
    tag: string,
    opts: {
      id?: string;
      hidden?: boolean;
      attrs?: Record<string, string>;
      style?: Partial<Style>;
      rects?: Rect[];
      bbox?: Rect;
      checkVisibility?: (opts?: { visibilityProperty?: boolean; opacityProperty?: boolean }) => boolean;
      children?: MockNode[];
      type?: string;
      value?: string;
    } = {},
  ) {
    super(1, tag.toUpperCase());
    this.localName = tag.toLowerCase();
    this.tagName = tag.toUpperCase();
    this.id = opts.id ?? "";
    if (this.id) this.attrs.set("id", this.id);
    this.hidden = !!opts.hidden;
    this.type = opts.type ?? "";
    this.value = opts.value ?? "";
    for (const [k, v] of Object.entries(opts.attrs ?? {})) this.attrs.set(k, v);
    this.style = {
      display: "block",
      visibility: "visible",
      opacity: "1",
      fontSize: "16px",
      overflowX: "visible",
      overflowY: "visible",
      ...opts.style,
    };
    this._rects = opts.rects ?? [];
    this._bbox = opts.bbox ?? rect(0, 0, 0, 0);
    this._checkVisibility = opts.checkVisibility;
    if (opts.checkVisibility) {
      this.checkVisibility = opts.checkVisibility;
    }
    for (const c of opts.children ?? []) this.append(c);
  }

  checkVisibility?: (opts?: { visibilityProperty?: boolean; opacityProperty?: boolean }) => boolean;

  append(...nodes: MockNode[]) {
    for (const n of nodes) {
      n.parentElement = this;
      this.childNodes.push(n);
    }
    return this;
  }

  get attributes() {
    return [...this.attrs.entries()].map(([name, value]) => ({ name, value }));
  }
  getAttribute(k: string) {
    return this.attrs.has(k) ? this.attrs.get(k)! : null;
  }
  hasAttribute(k: string) {
    return this.attrs.has(k);
  }
  closest(selector: string): MockElement | null {
    // Only handles "[hidden],[aria-hidden=true]" used by webkit.js for <option>.
    const wantsHidden = selector.includes("[hidden]");
    const wantsAria = selector.includes("[aria-hidden=true]");
    for (let cur: MockElement | null = this; cur; cur = cur.parentElement) {
      if (wantsHidden && (cur.hidden || cur.hasAttribute("hidden"))) return cur;
      if (wantsAria && cur.getAttribute("aria-hidden") === "true") return cur;
    }
    return null;
  }
  getClientRects() {
    return this._rects;
  }
  getBoundingClientRect() {
    return this._bbox;
  }
  querySelectorAll(selector: string): MockElement[] {
    const out: MockElement[] = [];
    const visit = (el: MockElement) => {
      for (const c of el.childNodes) {
        if (c instanceof MockElement) {
          if (selector === "*") out.push(c);
          else if (selector.startsWith("#") && c.id === selector.slice(1)) out.push(c);
          else if (selector.includes("a[href]") && (c.localName === "button" || (c.localName === "a" && c.hasAttribute("href")))) out.push(c);
          visit(c);
        }
      }
    };
    visit(this);
    return out;
  }
  querySelector(selector: string): MockElement | null {
    return this.querySelectorAll(selector)[0] ?? null;
  }
}

type Cdp = {
  getFullAXTree: () => { nodes: [number, string, string, string | null, Record<string, unknown>, number[]][] };
  resolveNode: (p: Record<string, unknown>) => { object: { objectId?: string } };
  getDocument: (p: Record<string, unknown>) => { root: { nodeId: number } };
  querySelector: (p: { nodeId: number; selector: string }) => { nodeId: number };
  getContentQuads: (p: Record<string, unknown>) => { quads: number[][] };
  getNodeForLocation: (p: Record<string, unknown>) => { backendNodeId: number; frameId: string; nodeId: number };
};

function loadCdp(body: MockElement, opts: {
  elementFromPoint?: (x: number, y: number) => MockElement | null;
  elementsFromPoint?: (x: number, y: number) => MockElement[];
  title?: string;
} = {}): Cdp {
  const doc = {
    nodeType: 9,
    nodeName: "#document",
    isConnected: true,
    title: opts.title ?? "Test",
    body,
    documentElement: body,
    childNodes: [body],
    getElementById: (id: string) => body.querySelector("#" + id),
    querySelector: (selector: string) => body.querySelector(selector),
    querySelectorAll: (selector: string) => body.querySelectorAll(selector),
    elementFromPoint: opts.elementFromPoint ?? (() => null),
    elementsFromPoint: opts.elementsFromPoint ?? (() => []),
    createRange: () => {
      let target: MockNode | null = null;
      return {
        selectNodeContents(n: MockNode) {
          target = n;
        },
        getClientRects() {
          return target instanceof MockText ? target._rects : [];
        },
      };
    },
  };
  mockDocument = doc;
  const g: Record<string, unknown> = {
    Node: MockNode,
    document: doc,
    getComputedStyle: (el: MockElement) => el.style,
    innerWidth: 800,
    innerHeight: 600,
    scrollX: 0,
    scrollY: 0,
  };
  const fn = new Function("window", "globalThis", "document", "Node", "getComputedStyle", "innerWidth", "innerHeight", "scrollX", "scrollY", WEBKIT_JS);
  mockWindow = { innerWidth: 800, innerHeight: 600, document: doc };
  fn(mockWindow, g, doc, MockNode, g.getComputedStyle, 800, 600, 0, 0);
  return g.__cdp as Cdp;
}

describe("webkit.js display:contents (#550)", () => {
  test("treats display:contents as visible when checkVisibility returns false (WebKit quirk)", () => {
    const visibleBtn = new MockElement("button", {
      id: "vis",
      children: [new MockText("Visible In Contents")],
      checkVisibility: () => true,
    });
    const contentsVisible = new MockElement("div", {
      style: { display: "contents" },
      // Simulates WebKit returning false for display:contents (no box of its own).
      checkVisibility: () => false,
      children: [visibleBtn],
    });
    const hiddenByDisplayNone = new MockElement("div", {
      style: { display: "none" },
      checkVisibility: () => false,
      children: [
        new MockElement("div", {
          style: { display: "contents" },
          checkVisibility: () => false,
          children: [new MockElement("button", { children: [new MockText("Hidden Display None")], checkVisibility: () => false })],
        }),
      ],
    });
    const hiddenByVisibility = new MockElement("div", {
      style: { display: "contents", visibility: "hidden" },
      checkVisibility: () => false,
      children: [new MockElement("button", { children: [new MockText("Hidden Visibility")], checkVisibility: () => false })],
    });
    const hiddenByCollapse = new MockElement("div", {
      style: { display: "contents", visibility: "collapse" },
      checkVisibility: () => false,
      children: [new MockElement("button", { children: [new MockText("Hidden Collapse")], checkVisibility: () => false })],
    });
    const hiddenByAria = new MockElement("div", {
      style: { display: "contents" },
      attrs: { "aria-hidden": "true" },
      checkVisibility: () => false,
      children: [new MockElement("button", { children: [new MockText("Hidden Aria")], checkVisibility: () => true })],
    });
    const hiddenByAttr = new MockElement("div", {
      style: { display: "contents" },
      hidden: true,
      checkVisibility: () => false,
      children: [new MockElement("button", { children: [new MockText("Hidden Attr")], checkVisibility: () => true })],
    });
    const hiddenByOpacityParent = new MockElement("div", {
      style: { opacity: "0" },
      checkVisibility: () => false,
      children: [
        new MockElement("div", {
          style: { display: "contents" },
          checkVisibility: () => false,
          children: [new MockElement("button", { children: [new MockText("Hidden Opacity")], checkVisibility: () => true })],
        }),
      ],
    });
    const body = new MockElement("body", {
      checkVisibility: () => true,
      children: [contentsVisible, hiddenByDisplayNone, hiddenByVisibility, hiddenByCollapse, hiddenByAria, hiddenByAttr, hiddenByOpacityParent],
    });

    const cdp = loadCdp(body);
    const names = cdp.getFullAXTree().nodes.map((row) => row[2]);
    expect(names).toContain("Visible In Contents");
    for (const h of ["Hidden Display None", "Hidden Visibility", "Hidden Collapse", "Hidden Aria", "Hidden Attr", "Hidden Opacity"]) {
      expect(names).not.toContain(h);
    }
  });

  test("fallback path without checkVisibility handles display:contents, collapse, and opacity:0", () => {
    const body = new MockElement("body", {
      children: [
        new MockElement("div", {
          style: { display: "contents" },
          children: [new MockElement("button", { children: [new MockText("Fallback Visible")] })],
        }),
        new MockElement("div", {
          style: { visibility: "collapse" },
          children: [new MockElement("button", { children: [new MockText("Fallback Collapse")] })],
        }),
        new MockElement("div", {
          style: { opacity: "0" },
          children: [new MockElement("button", { children: [new MockText("Fallback Opacity")] })],
        }),
      ],
    });
    const cdp = loadCdp(body);
    const names = cdp.getFullAXTree().nodes.map((row) => row[2]);
    expect(names).toContain("Fallback Visible");
    expect(names).not.toContain("Fallback Collapse");
    expect(names).not.toContain("Fallback Opacity");
  });

  test("preserves option ancestor check and skipped tag list", () => {
    const optVisible = new MockElement("option", { children: [new MockText("Opt Visible")], checkVisibility: () => false });
    const optHidden = new MockElement("option", { children: [new MockText("Opt Hidden")], checkVisibility: () => true });
    const body = new MockElement("body", {
      checkVisibility: () => true,
      children: [
        optVisible,
        new MockElement("div", { attrs: { "aria-hidden": "true" }, checkVisibility: () => false, children: [optHidden] }),
        new MockElement("script", { children: [new MockText("var secret = 1;")], checkVisibility: () => true }),
        new MockElement("svg", { children: [new MockText("svg text")], checkVisibility: () => true }),
      ],
    });
    const cdp = loadCdp(body);
    const names = cdp.getFullAXTree().nodes.map((row) => row[2]);
    expect(names).toContain("Opt Visible");
    expect(names).not.toContain("Opt Hidden");
    expect(names.join(" ")).not.toContain("secret");
    expect(names.join(" ")).not.toContain("svg text");
  });
});

describe("webkit.js getContentQuads (#551)", () => {
  test("returns 8-number quads and filters out zero-area rects", () => {
    const btn = new MockElement("button", {
      id: "b",
      rects: [rect(10, 20, 0, 10), rect(10, 20, 100, 40)],
      checkVisibility: () => true,
    });
    const body = new MockElement("body", { children: [btn], checkVisibility: () => true });
    const cdp = loadCdp(body);
    const docId = cdp.getDocument({ depth: 0 }).root.nodeId;
    const id = cdp.querySelector({ nodeId: docId, selector: "#b" }).nodeId;
    expect(cdp.getContentQuads({ backendNodeId: id })).toEqual({
      quads: [[10, 20, 110, 20, 110, 60, 10, 60]],
    });
  });

  test("falls back to getBoundingClientRect when getClientRects is empty", () => {
    const box = new MockElement("div", {
      id: "box",
      rects: [],
      bbox: rect(5, 8, 50, 25),
      checkVisibility: () => true,
    });
    const body = new MockElement("body", { children: [box], checkVisibility: () => true });
    const cdp = loadCdp(body);
    const docId = cdp.getDocument({ depth: 0 }).root.nodeId;
    const id = cdp.querySelector({ nodeId: docId, selector: "#box" }).nodeId;
    expect(cdp.getContentQuads({ nodeId: id })).toEqual({
      quads: [[5, 8, 55, 8, 55, 33, 5, 33]],
    });
  });

  test("collects visible descendant rects for display:contents anchor without duplicating nested rects", () => {
    const nested = new MockElement("b", {
      rects: [rect(35, 42, 40, 16)],
      checkVisibility: () => true,
      children: [new MockText("Link")],
    });
    const span = new MockElement("span", {
      rects: [rect(30, 40, 80, 20)],
      checkVisibility: () => true,
      children: [nested],
    });
    const hiddenChild = new MockElement("span", {
      style: { display: "none" },
      rects: [rect(0, 0, 99, 99)],
      checkVisibility: () => false,
    });
    const link = new MockElement("a", {
      id: "lnk",
      attrs: { href: "https://example.com" },
      style: { display: "contents" },
      rects: [],
      bbox: rect(0, 0, 0, 0),
      checkVisibility: () => false,
      children: [span, hiddenChild],
    });
    const body = new MockElement("body", { children: [link], checkVisibility: () => true });
    const cdp = loadCdp(body);
    const docId = cdp.getDocument({ depth: 0 }).root.nodeId;
    const id = cdp.querySelector({ nodeId: docId, selector: "#lnk" }).nodeId;
    expect(cdp.getContentQuads({ backendNodeId: id })).toEqual({
      quads: [[30, 40, 110, 40, 110, 60, 30, 60]],
    });
  });

  test("collects direct text node rects inside display:contents anchor", () => {
    const link = new MockElement("a", {
      id: "direct-lnk",
      attrs: { href: "https://example.com" },
      style: { display: "contents" },
      rects: [],
      bbox: rect(0, 0, 0, 0),
      checkVisibility: () => false,
      children: [new MockText("Direct Text Link", [rect(15, 25, 110, 18)])],
    });
    const body = new MockElement("body", { children: [link], checkVisibility: () => true });
    const cdp = loadCdp(body);
    const docId = cdp.getDocument({ depth: 0 }).root.nodeId;
    const id = cdp.querySelector({ nodeId: docId, selector: "#direct-lnk" }).nodeId;
    expect(cdp.getContentQuads({ backendNodeId: id })).toEqual({
      quads: [[15, 25, 125, 25, 125, 43, 15, 43]],
    });
  });

  test("returns empty quads for display:none element without throwing", () => {
    const hidden = new MockElement("div", {
      id: "gone",
      style: { display: "none" },
      rects: [],
      bbox: rect(0, 0, 0, 0),
      checkVisibility: () => false,
      children: [new MockElement("span", { rects: [rect(1, 2, 10, 10)], checkVisibility: () => false })],
    });
    const body = new MockElement("body", { children: [hidden], checkVisibility: () => true });
    const cdp = loadCdp(body);
    const docId = cdp.getDocument({ depth: 0 }).root.nodeId;
    const id = cdp.querySelector({ nodeId: docId, selector: "#gone" }).nodeId;
    expect(cdp.getContentQuads({ backendNodeId: id })).toEqual({ quads: [] });
  });

  test("handles text nodes via Range.getClientRects()", () => {
    const txt = new MockText("Hello", [rect(12, 14, 40, 16)]);
    const body = new MockElement("body", { children: [txt], checkVisibility: () => true });
    const cdp = loadCdp(body);
    const tree = cdp.getFullAXTree();
    const textRow = tree.nodes.find((r) => r[1] === "StaticText");
    expect(textRow).toBeDefined();
    expect(cdp.getContentQuads({ backendNodeId: textRow![0] })).toEqual({
      quads: [[12, 14, 52, 14, 52, 30, 12, 30]],
    });
  });
});

describe("webkit.js getNodeForLocation (#551)", () => {
  test("returns matching backendNodeId/nodeId and frameId F1", () => {
    const btn = new MockElement("button", { id: "target", checkVisibility: () => true });
    const body = new MockElement("body", { children: [btn], checkVisibility: () => true });
    const cdp = loadCdp(body, {
      elementFromPoint: (x, y) => (x === 50 && y === 60 ? btn : null),
    });
    const docId = cdp.getDocument({ depth: 0 }).root.nodeId;
    const targetId = cdp.querySelector({ nodeId: docId, selector: "#target" }).nodeId;
    expect(cdp.getNodeForLocation({ x: 50, y: 60 })).toEqual({
      backendNodeId: targetId,
      frameId: "F1",
      nodeId: targetId,
    });
  });

  test("uses elementsFromPoint branch when ignorePointerEventsNone is true (branch check only)", () => {
    // Verifies the elementsFromPoint code path only; real CSSOM View still skips
    // pointer-events: none in both elementFromPoint and elementsFromPoint.
    const top = new MockElement("div", { id: "top" });
    const other = new MockElement("div", { id: "other" });
    const body = new MockElement("body", { children: [top, other] });
    let usedAll = false;
    const cdp = loadCdp(body, {
      elementFromPoint: () => other,
      elementsFromPoint: () => {
        usedAll = true;
        return [top, other];
      },
    });
    const docId = cdp.getDocument({ depth: 0 }).root.nodeId;
    const topId = cdp.querySelector({ nodeId: docId, selector: "#top" }).nodeId;
    expect(cdp.getNodeForLocation({ x: 1, y: 2, ignorePointerEventsNone: true })).toEqual({
      backendNodeId: topId,
      frameId: "F1",
      nodeId: topId,
    });
    expect(usedAll).toBe(true);
  });

  test("descends into open shadow roots and guards against self-loops", () => {
    const leaf = new MockElement("button", { id: "inner" });
    const mid = new MockElement("div", { id: "mid" });
    mid.shadowRoot = { childNodes: [leaf], elementFromPoint: () => leaf };
    const host = new MockElement("div", { id: "host" });
    host.shadowRoot = { childNodes: [mid], elementFromPoint: () => mid };
    // Self-loop guard: leaf returns host again.
    leaf.shadowRoot = { childNodes: [], elementFromPoint: () => host };
    const body = new MockElement("body", { children: [host] });
    const cdp = loadCdp(body, { elementFromPoint: () => host });
    const hit = cdp.getNodeForLocation({ x: 5, y: 5 });
    expect(hit.frameId).toBe("F1");
    expect(hit.backendNodeId).toBe(hit.nodeId);
    const resolved = cdp.resolveNode({ objectId: "n:" + hit.nodeId });
    expect(resolved.object.objectId).toBe("n:" + hit.nodeId);
  });

  test("throws when no element exists at the location", () => {
    const body = new MockElement("body");
    const cdp = loadCdp(body, { elementFromPoint: () => null });
    expect(() => cdp.getNodeForLocation({ x: 999, y: 999 })).toThrow("No node found at given location");
  });
});

describe("webkit.js same-origin frames (#231)", () => {
  // The page holds an iframe whose content box starts at (60, 150); in it, a
  // button at (8, 10) of the frame's own viewport.
  function page() {
    const btn = new MockElement("button", { id: "send", attrs: { "aria-label": "Send" }, checkVisibility: () => true, rects: [rect(8, 10, 40, 20)], bbox: rect(8, 10, 40, 20) });
    const frameBody = new MockElement("body", { children: [btn], checkVisibility: () => true });
    const iframe = new MockElement("iframe", { id: "chat", checkVisibility: () => true, bbox: rect(57, 145, 400, 200) });
    const cross = new MockElement("iframe", { id: "cross", checkVisibility: () => true });
    const body = new MockElement("body", { children: [cross, iframe], checkVisibility: () => true });
    const cdp = loadCdp(body, { elementFromPoint: () => iframe }) as unknown as Record<string, (p: Record<string, unknown>, got?: unknown) => any>;
    const top = mockDocument as Record<string, any>;
    // The frames of a document, as `querySelectorAll("iframe, frame")` finds them.
    const all = top.querySelectorAll;
    top.querySelectorAll = (s: string) => (s === "iframe, frame" ? [cross, iframe] : all(s));
    const show = (url: string) => {
      const doc: Record<string, any> = {
        nodeType: 9, nodeName: "#document", isConnected: true, title: "Chat", URL: url, body: frameBody, childNodes: [frameBody],
        querySelectorAll: () => [],
        elementFromPoint: (x: number, y: number) => (x === 20 && y === 15 ? btn : null),
      };
      doc.defaultView = { frameElement: iframe, origin: "https://a.test", document: doc, innerWidth: 400, innerHeight: 200 };
      for (const n of [frameBody, btn]) Object.defineProperty(n, "ownerDocument", { value: doc, configurable: true });
      const old = (iframe as any).contentDocument;
      if (old) old.defaultView = null; // a frame's navigation takes the old document's window
      Object.assign(iframe, { contentDocument: doc, contentWindow: doc.defaultView, clientLeft: 3, clientTop: 5 });
      return doc;
    };
    // Cross-origin: no document from here.
    Object.assign(cross, { contentDocument: null, contentWindow: {} });
    const first = show("https://a.test/chat/");
    Object.defineProperties(mockWindow, { length: { value: 2 }, 0: { get: () => (cross as any).contentWindow }, 1: { get: () => (iframe as any).contentWindow } });
    // `<iframe name="defaultView">` in the page: the name takes the property.
    top.defaultView = (cross as any).contentWindow;
    const idOf = (selector: string) => cdp.querySelector({ nodeId: cdp.getDocument({ depth: 0 }).root.nodeId, selector }).nodeId;
    return { cdp, show, first, idOf };
  }

  test("an iframe is described with its frame id, and the tree lists it; a cross-origin one has none", () => {
    const { cdp, idOf } = page();
    const { frames } = cdp.frames({});
    expect(frames).toHaveLength(1);
    expect(frames[0]).toMatchObject({ id: "E" + idOf("#chat"), url: "https://a.test/chat/", origin: "https://a.test", children: [] });
    const { node } = cdp.describeNode({ backendNodeId: idOf("#chat") });
    expect(node.frameId).toBe(frames[0].id);
    expect(node.contentDocument.frameId).toBe(frames[0].id);
    expect(cdp.describeNode({ backendNodeId: idOf("#cross") }).node.frameId).toBeUndefined();
  });

  test("a node in a frame has its box in the page's coordinates, and a point there finds it", () => {
    const { cdp } = page();
    const { nodes } = cdp.getFullAXTree({});
    const btn = nodes.find((n: unknown[]) => n[1] === "button")[0];
    // 57 + border 3 + 8, 145 + border 5 + 10.
    expect(cdp.getContentQuads({ backendNodeId: btn }).quads).toEqual([[68, 160, 108, 160, 108, 180, 68, 180]]);
    expect(cdp.getBoxModel({ backendNodeId: btn }).model.content.slice(0, 2)).toEqual([68, 160]);
    // (20, 15) in the frame.
    expect(cdp.getNodeForLocation({ x: 80, y: 165 })).toEqual({ backendNodeId: btn, nodeId: btn, frameId: cdp.frames({}).frames[0].id });
  });

  test("a frame's snapshot holds that frame only", () => {
    const { cdp } = page();
    const { nodes } = cdp.getFullAXTree({ frameId: cdp.frames({}).frames[0].id });
    expect(nodes.map((n: unknown[]) => [n[1], n[2]])).toEqual([["RootWebArea", "Chat"], ["button", "Send"]]);
    expect(() => cdp.getFullAXTree({ frameId: "E999" })).toThrow("No frame for given id found");
  });

  test("a function on an object a frame's code gave runs in that frame", async () => {
    const { cdp, first } = page();
    const { executionContextId } = cdp.createIsolatedWorld({ frameId: cdp.frames({}).frames[0].id });
    const inFrame = (await cdp.evaluate({ contextId: executionContextId }, { ok: { infos: [1] } })).result.objectId;
    expect(cdp.scope({ objectId: inFrame })).toBe(first.defaultView);
    // What that function returns belongs to the frame too.
    const next = (await cdp.callFunctionOn({ objectId: inFrame }, { ok: function (this: { infos: number[] }) { return this.infos; } })).result.objectId;
    expect(cdp.scope({ objectId: next })).toBe(first.defaultView);
    // Code that took its own frame away still answers.
    expect((await cdp.evaluate({ contextId: 999 }, { ok: 7 })).result.value).toBe(7);
    const inPage = (await cdp.evaluate({}, { ok: {} })).result.objectId;
    expect(cdp.scope({ objectId: inPage })).toBe(mockWindow);
  });

  test("a context names one document: code in it gets that window until the frame navigates", () => {
    const { cdp, show, first } = page();
    const [context] = cdp.contexts({}).contexts;
    const { executionContextId } = cdp.createIsolatedWorld({ frameId: context.frame });
    // translate.rs plan() tells the worlds apart by number.
    expect(context.id).toBeLessThan(1_000_000);
    expect(executionContextId).toBeGreaterThanOrEqual(1_000_000);
    expect(cdp.contexts({}).contexts[0].id).toBe(context.id);
    expect(cdp.scope({ contextId: executionContextId })).toBe(first.defaultView);
    expect(cdp.scope({})).toBe(mockWindow);
    // The second window of the page: the cross-origin frame is the first.
    expect(cdp.framePath({ contextId: context.id })).toEqual({ path: [1] });
    const second = show("https://a.test/chat/2");
    for (const contextId of [context.id, executionContextId]) expect(() => cdp.scope({ contextId })).toThrow("Cannot find context with specified id");
    // The frame keeps its id; its document's context is a new one.
    const [next] = cdp.contexts({}).contexts;
    expect(next.frame).toBe(context.frame);
    expect(next.id).not.toBe(context.id);
    expect(cdp.scope({ contextId: next.id })).toBe(second.defaultView);
  });

  test("releasing a group frees that group's objects only, and with no group named, all of them", async () => {
    const { cdp } = page();
    const made = async (objectGroup?: string) => (await cdp.evaluate({ objectGroup }, { ok: { a: [1] } })).result.objectId;
    const held = async (objectId: string) => {
      const r = await cdp.callFunctionOn({ objectId, returnByValue: true }, { ok: function () { return true; } });
      return !r.exceptionDetails;
    };
    const [console, kept, loose] = [await made("console"), await made("mine"), await made()];
    // What a function gives for a grouped object is in that group; what it throws is too.
    const inner = (await cdp.callFunctionOn({ objectId: console }, { ok: function (this: { a: number[] }) { return this.a; } })).result.objectId;
    const thrown = (await cdp.callFunctionOn({ objectId: kept, objectGroup: "console" }, { ok: function () { throw new Error("no"); } })).result.objectId;
    expect(await Promise.all([console, kept, loose, inner, thrown].map(held))).toEqual([true, true, true, true, true]);
    // A node is in no group, though its number is also that of an object in one.
    const onNode: string[] = [];
    for (const n of cdp.getFullAXTree().nodes) onNode.push((await cdp.callFunctionOn({ objectId: `n:${n[0]}` }, { ok: () => ({}) })).result.objectId);
    expect(onNode.length).toBeGreaterThan(0);
    cdp.releaseObjectGroup({ objectGroup: "console" });
    expect(await Promise.all(onNode.map(held))).toEqual(onNode.map(() => true));
    expect(await Promise.all([console, kept, loose, inner, thrown].map(held))).toEqual([false, true, true, false, false]);
    cdp.releaseObjectGroup({});
    expect(await Promise.all([kept, loose].map(held))).toEqual([false, false]);
  });
});
