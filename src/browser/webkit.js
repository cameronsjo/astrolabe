// The CDP helper for Herdr's WKWebView engine (webkit.rs). It runs in an
// isolated WKContentWorld ("herdr-cdp"): it shares the DOM with the page but
// none of the page's globals, and the page can't see globalThis.__cdp.
// One id space: backendNodeId == nodeId == the number in a node objectId ("n:<id>").
// The accessibility tree goes out as raw rows; translate.rs shapes them for CDP.
(() => {
  if (globalThis.__cdp) return;
  const byId = new Map(), ids = new WeakMap(), objs = new Map();
  const byIdCleanup = typeof FinalizationRegistry === "function" ? new FinalizationRegistry((i) => { byId.delete(i); }) : null;
  let next = 1, nextObj = 1;
  const idOf = (n) => {
    let i = ids.get(n);
    if (!i) {
      i = next++;
      ids.set(n, i);
      byId.set(i, new WeakRef(n));
      if (byIdCleanup) byIdCleanup.register(n, i);
    }
    return i;
  };
  const node = (i) => { const n = byId.get(i)?.deref(); if (!n || !n.isConnected) throw new Error("No node with given id found"); return n; };
  const fromOid = (oid) => {
    if (typeof oid !== "string") throw new Error("Invalid remote object id");
    if (oid.startsWith("n:")) return node(+oid.slice(2));
    const k = +oid.slice(2); if (!objs.has(k)) throw new Error("Could not find object with given id"); return objs.get(k).v;
  };
  const pick = (p) => p.objectId ? fromOid(p.objectId) : node(p.backendNodeId ?? p.nodeId);
  const descr = (n) => n.nodeType === 1 ? n.localName + (n.id ? "#" + n.id : "") : n.nodeName;
  // By brand, not `instanceof`: a frame's nodes come from another realm.
  const nodeType = Object.getOwnPropertyDescriptor(Node.prototype, "nodeType")?.get;
  const isNode = (v) => { if (v instanceof Node) return true; try { nodeType.call(v); return true; } catch (_) { return false; } };

  // --- same-origin frames ---
  // WebKit gives its host no frame ids, so a frame's is its iframe element's
  // ("E<node id>"; the page's own is "F1"). It outlives the frame's navigations,
  // as in CDP. A cross-origin frame has no contentDocument here: it has no id.
  const MAIN = "F1";
  const frameDoc = (el) => { try { return (el.nodeType === 1 && (el.localName === "iframe" || el.localName === "frame") && el.contentDocument) || null; } catch (_) { return null; } };
  const docOf = (n) => n.nodeType === 9 ? n : n.ownerDocument;
  // The iframe element showing `doc`, or null for the page's own document or one that is gone.
  // Through the prototype's getter: `<iframe name="defaultView">` in a page
  // makes `document.defaultView` that iframe's window, in this world too.
  const view = typeof Document === "function" ? Object.getOwnPropertyDescriptor(Document.prototype, "defaultView")?.get : null;
  const windowOf = (doc) => doc === document ? window : view ? view.call(doc) : doc.defaultView;
  const holder = (doc) => { const f = doc === document ? null : windowOf(doc)?.frameElement; return f && f.isConnected && f.contentDocument === doc ? f : null; };
  const live = (doc) => { for (let d = doc; d !== document; d = docOf(holder(d))) if (!holder(d)) return false; return true; };
  const frameId = (doc) => { const f = holder(doc); return f ? "E" + idOf(f) : MAIN; };
  const docById = (id) => {
    if (id === undefined || id === MAIN) return document;
    let doc = null;
    try { doc = /^E\d+$/.test(id) ? frameDoc(node(+id.slice(1))) : null; } catch (_) {}
    if (!doc || !live(doc)) throw new Error("No frame for given id found");
    return doc;
  };
  const childFrames = (doc) => [...doc.querySelectorAll("iframe, frame")].flatMap((el) => { const d = frameDoc(el); return d ? [{ el, doc: d }] : []; });
  const allFrames = (doc) => childFrames(doc).flatMap((f) => [f, ...allFrames(f.doc)]);
  // Execution contexts: one document each. 1 is the page's own (translate.rs
  // CONTEXT), then the frames' page contexts; from ISOLATED up, contexts of
  // this world (translate.rs ISOLATED), which plan() tells apart by number.
  const ISOLATED = 1000000;
  const contexts = new Map();
  let nextContext = 2;
  const contextFor = (doc, isolated) => {
    for (const [id, c] of contexts) {
      const d = c.doc.deref();
      if (!d || !live(d)) contexts.delete(id);
      else if (d === doc && c.isolated === isolated) return id;
    }
    const id = (isolated ? ISOLATED : 0) + nextContext++;
    contexts.set(id, { doc: new WeakRef(doc), isolated });
    return id;
  };
  const docInContext = (id) => {
    if (id === undefined || id === null || id === 1) return document;
    const doc = contexts.get(id)?.doc.deref();
    if (!doc || !live(doc)) throw new Error("Cannot find context with specified id");
    return doc;
  };
  // Where `doc`'s viewport starts in the page's: input goes to the page's view.
  const origin = (doc) => {
    let x = 0, y = 0;
    for (let f = holder(doc); f; f = holder(docOf(f))) {
      const r = f.getBoundingClientRect(), cs = getComputedStyle(f);
      x += r.left + f.clientLeft + (parseFloat(cs.paddingLeft) || 0);
      y += r.top + f.clientTop + (parseFloat(cs.paddingTop) || 0);
    }
    return { x, y };
  };

  // `doc`: the document whose code gave `v`; `scopeDoc` runs its functions there.
  // `group`: the caller's objectGroup, for `releaseObjectGroup`.
  const remote = (v, byValue, doc = document, group = undefined) => {
    const t = typeof v;
    if (v === undefined) return { type: "undefined" };
    if (v === null) return { type: "object", subtype: "null", value: null };
    if (t === "string" || t === "boolean") return { type: t, value: v };
    if (t === "number") return Number.isFinite(v) && !Object.is(v, -0) ? { type: t, value: v, description: String(v) } : { type: t, unserializableValue: String(v), description: String(v) };
    if (t === "bigint") return { type: t, unserializableValue: v + "n" };
    if (byValue) { let value; try { value = JSON.parse(JSON.stringify(v)); } catch (_) {} return { type: t === "function" ? "function" : "object", value }; }
    if (isNode(v)) return { type: "object", subtype: "node", className: v.constructor.name, description: descr(v), objectId: "n:" + idOf(v) };
    const k = nextObj++; objs.set(k, { v, doc: new WeakRef(doc), group });
    const sub = Array.isArray(v) ? "array" : v instanceof Error ? "error" : undefined;
    return { type: t === "function" ? "function" : "object", subtype: sub, className: v.constructor?.name, description: v instanceof Error ? v.name + ": " + v.message : (v.constructor?.name || "Object"), objectId: "o:" + k };
  };
  // CDP's unserializable values, parsed (not eval'd).
  const unserializable = (s) => {
    if (s === "NaN") return NaN;
    if (s === "Infinity") return Infinity;
    if (s === "-Infinity") return -Infinity;
    if (s === "-0") return -0;
    if (typeof s === "string" && /^-?\d+n$/.test(s)) return BigInt(s.slice(0, -1));
    throw new Error("Couldn't parse value object in call argument");
  };
  const exc = (e, group) => ({ result: remote(e, false, document, group), exceptionDetails: { exceptionId: 1, text: "Uncaught", lineNumber: 0, columnNumber: 0,
    exception: { type: "object", subtype: "error", className: e?.name || "Error", description: e instanceof Error ? e.name + ": " + e.message : String(e) } } });

  // --- accessibility tree (a small HTML-AAM/accname subset; Chromium role names) ---
  // Strip zero-width, bidi override/isolate, and Unicode Tag smuggling chars (prompt-injection defense).
  const INVISIBLE = /[\u200B-\u200F\u202A-\u202E\u2060\u2066-\u2069\uFEFF\u{E0000}-\u{E007F}]/gu;
  const text = (s) => (s || "").replace(INVISIBLE, "").replace(/\s+/g, " ").trim();
  let hiddenCache = null, zeroFontCache = null;
  const hidden = (el) => {
    if (!el || el.nodeType !== 1) return false;
    if (hiddenCache && hiddenCache.has(el)) return hiddenCache.get(el);
    let res;
    if (el.localName === "option") {
      res = !!el.closest("[hidden],[aria-hidden=true]");
    } else if (
      el.hidden ||
      el.getAttribute("aria-hidden") === "true" ||
      ["SCRIPT", "STYLE", "TEMPLATE", "NOSCRIPT", "HEAD", "SVG"].includes(el.tagName)
    ) {
      res = true;
    } else if (el.checkVisibility) {
      if (el.checkVisibility({ visibilityProperty: true, opacityProperty: true })) {
        res = false;
      } else {
        const cs = getComputedStyle(el);
        if (cs.display === "contents") {
          // WebKit's checkVisibility() returns false for display:contents (no own box).
          const p = el.parentElement || el.parentNode?.host || null;
          res = cs.visibility !== "visible" || (p && p !== el ? hidden(p) : false);
        } else {
          res = true;
        }
      }
    } else {
      const cs = getComputedStyle(el);
      if (cs.display === "contents") {
        const p = el.parentElement || el.parentNode?.host || null;
        res = cs.visibility !== "visible" || (p && p !== el ? hidden(p) : false);
      } else {
        res = cs.display === "none" || cs.visibility !== "visible" || parseFloat(cs.opacity) === 0;
      }
    }
    if (hiddenCache) hiddenCache.set(el, res);
    return res;
  };
  const textHidden = (dom) => {
    const p = dom.parentElement;
    if (!p) return false;
    if (zeroFontCache && zeroFontCache.has(p)) return zeroFontCache.get(p);
    const res = parseFloat(getComputedStyle(p).fontSize) === 0;
    if (zeroFontCache) zeroFontCache.set(p, res);
    return res;
  };
  const INPUT_ROLE = { checkbox: "checkbox", radio: "radio", range: "slider", number: "spinbutton", search: "searchbox", button: "button", submit: "button", reset: "button", image: "button" };
  const role = (el) => {
    const r = el.getAttribute("role"); if (r) return r.split(" ")[0];
    switch (el.localName) {
      case "a": case "area": return el.hasAttribute("href") ? "link" : "generic";
      case "button": return "button";
      case "input": return el.type === "hidden" ? null : INPUT_ROLE[el.type] || (el.list ? "combobox" : "textbox");
      case "textarea": return "textbox";
      case "select": return el.multiple || el.size > 1 ? "listbox" : "combobox";
      case "option": return "option";
      case "h1": case "h2": case "h3": case "h4": case "h5": case "h6": return "heading";
      case "ul": case "ol": case "menu": return "list";
      case "li": return "listitem";
      case "p": return "paragraph";
      case "label": return "LabelText";
      case "form": return "form";
      case "img": return el.getAttribute("alt") === "" ? "presentation" : "image";
      case "nav": return "navigation";
      case "main": return "main";
      case "header": return "banner";
      case "footer": return "contentinfo";
      case "aside": return "complementary";
      case "article": return "article";
      case "section": return el.hasAttribute("aria-label") || el.hasAttribute("aria-labelledby") ? "region" : "generic";
      case "table": return "table";
      case "tr": return "row";
      case "td": return "cell";
      case "th": return "columnheader";
      case "dialog": return "dialog";
      case "iframe": return null; // walk() goes into it
      default: return "generic";
    }
  };
  const FROM_CONTENT = new Set(["button", "link", "heading", "option", "cell", "columnheader", "rowheader", "tab", "menuitem", "menuitemcheckbox", "menuitemradio", "treeitem", "switch", "radio", "checkbox", "tooltip"]);
  const contentText = (el, skip) => {
    let s = "";
    for (const c of el.childNodes) {
      if (c.nodeType === 3) s += c.data;
      else if (c.nodeType === 1 && c !== skip && !hidden(c) && !["INPUT", "SELECT", "TEXTAREA"].includes(c.tagName)) s += " " + (c.getAttribute("aria-label") || contentText(c, skip)) + " ";
      else if (c.nodeType === 1 && c.tagName === "INPUT" && c !== skip && ["submit", "button"].includes(c.type)) s += c.value;
    }
    return s;
  };
  const name = (el, r) => {
    const lb = el.getAttribute("aria-labelledby");
    if (lb) { const t = lb.split(/\s+/).map((id) => docOf(el).getElementById(id)).filter(Boolean).map((e) => contentText(e)).join(" "); if (text(t)) return text(t); }
    const al = el.getAttribute("aria-label"); if (al && text(al)) return text(al);
    if (el.labels && el.labels.length) { const t = [...el.labels].map((l) => contentText(l, el)).join(" "); if (text(t)) return text(t); }
    if (el.localName === "input" && ["submit", "button", "reset"].includes(el.type)) return el.value || (el.type === "submit" ? "Submit" : el.type === "reset" ? "Reset" : "");
    if (el.localName === "img") return text(el.getAttribute("alt"));
    if (FROM_CONTENT.has(r)) return text(contentText(el));
    return text(el.getAttribute("title") || el.getAttribute("placeholder") || "");
  };
  const props = (el, r) => {
    const p = {};
    if (r === "heading") p.level = +(el.getAttribute("aria-level") || el.localName.slice(1)) || 2;
    if (r === "checkbox" || r === "radio" || r === "switch") p.checked = el.indeterminate ? "mixed" : String(el.checked ?? el.getAttribute("aria-checked") === "true");
    if (r === "combobox") p.expanded = el.getAttribute("aria-expanded") === "true";
    if (r === "option" && (el.selected || el.getAttribute("aria-selected") === "true")) p.selected = true;
    if (el.disabled || el.getAttribute("aria-disabled") === "true") p.disabled = true;
    if (el.required) p.required = true;
    return p;
  };
  const value = (el, r) => {
    if (r === "textbox" || r === "searchbox" || r === "spinbutton" || r === "slider") return el.value ?? null;
    if (r === "combobox" && el.localName === "select") return el.selectedOptions[0]?.text ?? null;
    return null;
  };
  // Rows: [id, role, name, value|null, {props}, [child ids]], parents first.
  // Compact output: collapses nameless generic wrappers, avoids duplicating
  // StaticText under named leaf controls, and expands same-origin iframes.
  const axTree = (doc) => {
    hiddenCache = new WeakMap();
    zeroFontCache = new WeakMap();
    try {
    const nodes = [];
    const emit = (dom, r, nm, el, pr) => { const row = [idOf(dom), r, nm, el ? value(el, r) : null, pr ?? (el ? props(el, r) : {}), []]; nodes.push(row); return row; };
    // The AX ids this DOM node gives its parent (an element with no role passes its children up).
    const walk = (dom) => {
      if (dom.nodeType === 3) {
        const t = dom.data.replace(INVISIBLE, "").replace(/\s+/g, " ");
        if (!t.trim() || textHidden(dom)) return [];
        return [emit(dom, "StaticText", t, null, {})[0]];
      }
      if (dom.nodeType !== 1 || hidden(dom)) return [];
      if (dom.localName === "iframe") {
        try { const b = dom.contentDocument?.body; return b ? walk(b) : []; } catch (_) { return []; }
      }
      const r = role(dom);
      const kidsOf = () => dom.localName === "select" ? [...dom.options].flatMap(walk) : [...dom.childNodes, ...(dom.shadowRoot ? dom.shadowRoot.childNodes : [])].flatMap(walk);
      if (!r || r === "presentation" || r === "none") return kidsOf();
      const nm = name(dom, r);
      const pr = props(dom, r);
      if (r === "generic" && !nm && Object.keys(pr).length === 0) return kidsOf();
      const row = emit(dom, r, nm, dom, pr);
      // A text field's own text is its value, not children; a named leaf control needs no duplicate StaticText.
      const leafLabel = FROM_CONTENT.has(r) && nm && !dom.querySelector("a[href],button,input,select,textarea,[role]");
      const kids = (r === "textbox" || (r === "combobox" && dom.localName !== "select") || leafLabel) ? [] : kidsOf();
      row[5] = kids;
      return [row[0]];
    };
    const root = emit(doc, "RootWebArea", text(doc.title), null, {});
    root[5] = doc.body ? walk(doc.body) : [];
    return { nodes };
    } finally {
      hiddenCache = null;
      zeroFontCache = null;
    }
  };

  const describe = (n, depth) => {
    const d = { nodeId: idOf(n), backendNodeId: idOf(n), nodeType: n.nodeType, nodeName: n.nodeName, localName: n.localName || "", nodeValue: n.nodeType === 3 ? n.data : "" };
    if (n.nodeType === 1) { d.attributes = [...n.attributes].flatMap((a) => [a.name, a.value]); d.childNodeCount = n.childNodes.length; }
    const inner = frameDoc(n);
    if (inner) { d.frameId = frameId(inner); d.contentDocument = { ...describe(inner, 0), frameId: d.frameId }; }
    if (depth !== 0 && n.childNodes.length) d.children = [...n.childNodes].map((c) => describe(c, depth - 1));
    return d;
  };
  const scrollable = (el) => {
    for (let e = el; e && e !== document.documentElement; e = e.parentElement) {
      const s = getComputedStyle(e);
      if (/(auto|scroll)/.test(s.overflowY + s.overflowX) && (e.scrollHeight > e.clientHeight || e.scrollWidth > e.clientWidth)) return e;
    }
    return null;
  };

  // `at`: `origin` of the rects' document.
  const quad = (r, at) => [r.left + at.x, r.top + at.y, r.right + at.x, r.top + at.y, r.right + at.x, r.bottom + at.y, r.left + at.x, r.bottom + at.y];
  const toQuads = (rects, at) => [...rects].filter((r) => r && r.width > 0 && r.height > 0).map((r) => quad(r, at));
  const offscreen = (r, w) => r.top < 0 || r.left < 0 || r.bottom > w.innerHeight || r.right > w.innerWidth;

  const scopeDoc = (p) => {
    const context = p.contextId ?? p.executionContextId;
    if (context !== undefined || !p.objectId) return docInContext(context);
    // An object that is gone is callFunctionOn's to report.
    let v = null;
    try { v = fromOid(p.objectId); } catch (_) {}
    const doc = isNode(v) ? docOf(v) : objs.get(+String(p.objectId).slice(2))?.doc.deref();
    return doc && live(doc) ? doc : document;
  };

  // For what the code gave: that code may have taken its own frame away.
  const homeDoc = (p) => { try { return scopeDoc(p); } catch (_) { return document; } };

  globalThis.__cdp = {
    getFullAXTree: (p) => axTree(docById(p?.frameId)),
    // The page's same-origin frames, for translate.rs `frame_tree`.
    frames: () => {
      const under = (doc) => childFrames(doc).map((f) => ({ id: frameId(f.doc), loader: "D" + idOf(f.doc), url: f.doc.URL, origin: windowOf(f.doc).origin, name: f.el.name || "", children: under(f.doc) }));
      return { frames: under(document) };
    },
    // Their page contexts, for translate.rs `contexts`.
    contexts: () => ({ contexts: allFrames(document).map((f) => ({ id: contextFor(f.doc, false), frame: frameId(f.doc), origin: windowOf(f.doc).origin })) }),
    createIsolatedWorld: (p) => ({ executionContextId: contextFor(docById(p.frameId), true) }),
    // A context's window as indexes from the page's (`window[0][1]`): the page
    // world, which has none of this world's ids, finds it that way.
    framePath: (p) => {
      const path = [];
      for (let f = holder(docInContext(p.contextId)); f; f = holder(docOf(f))) {
        const w = windowOf(docOf(f));
        let i = 0;
        while (i < w.length && w[i] !== f.contentWindow) i++;
        if (i >= w.length) throw new Error("Cannot find context with specified id");
        path.unshift(i);
      }
      return { path };
    },
    // The window an agent's code runs in: its context's, or its object's.
    // Not CDP: webkit.rs calls it for `translate::spliced_in`.
    scope: (p) => windowOf(scopeDoc(p)),
    resolveNode: (p) => ({ object: remote(pick(p), false) }),
    getDocument: (p) => ({ root: describe(document, p.depth ?? 1) }),
    querySelectorAll: (p) => ({ nodeIds: [...node(p.nodeId).querySelectorAll(p.selector)].map(idOf) }),
    querySelector: (p) => ({ nodeId: (() => { const e = node(p.nodeId).querySelector(p.selector); return e ? idOf(e) : 0; })() }),
    describeNode: (p) => ({ node: describe(pick(p), p.depth ?? 0) }),
    focus: (p) => { pick(p).focus(); return {}; },
    scrollIntoViewIfNeeded: (p) => {
      const n = pick(p), el = n.nodeType === 1 ? n : n.parentElement, r = el.getBoundingClientRect(), at = origin(docOf(el));
      const inPage = { top: r.top + at.y, left: r.left + at.x, bottom: r.bottom + at.y, right: r.right + at.x };
      if (offscreen(r, windowOf(docOf(el))) || offscreen(inPage, window)) el.scrollIntoView({ block: "center", inline: "center" });
      return {};
    },
    getBoxModel: (p) => {
      const el = pick(p), r = (el.nodeType === 1 ? el : el.parentElement).getBoundingClientRect();
      if (!r.width && !r.height) throw new Error("Could not compute box model.");
      const q = quad(r, origin(docOf(el)));
      return { model: { content: q, padding: q, border: q, margin: q, width: Math.round(r.width), height: Math.round(r.height) } };
    },
    getContentQuads: (p) => {
      const n = pick(p), at = origin(docOf(n));
      let quads = [];
      if (n.nodeType === 3) {
        const range = docOf(n).createRange();
        range.selectNodeContents(n);
        quads = toQuads(range.getClientRects(), at);
      } else if (n.nodeType === 1) {
        if (n.getClientRects) quads = toQuads(n.getClientRects(), at);
        if (!quads.length && n.getBoundingClientRect) quads = toQuads([n.getBoundingClientRect()], at);
        if (!quads.length && n.childNodes) {
          const prevHidden = hiddenCache;
          const prevZeroFont = zeroFontCache;
          if (!hiddenCache) hiddenCache = new WeakMap();
          if (!zeroFontCache) zeroFontCache = new WeakMap();
          try {
            if (!hidden(n)) {
              const collect = (dom) => {
                if (dom.nodeType === 3) {
                  if (!dom.data.trim() || textHidden(dom)) return;
                  const range = docOf(n).createRange();
                  range.selectNodeContents(dom);
                  for (const q of toQuads(range.getClientRects(), at)) quads.push(q);
                } else if (dom.nodeType === 1) {
                  if (hidden(dom)) return;
                  const cq = dom.getClientRects ? toQuads(dom.getClientRects(), at) : [];
                  if (cq.length) {
                    for (const q of cq) quads.push(q);
                    return;
                  }
                  if (dom.childNodes) {
                    for (const child of dom.childNodes) collect(child);
                  }
                }
              };
              for (const child of n.childNodes) collect(child);
            }
          } finally {
            hiddenCache = prevHidden;
            zeroFontCache = prevZeroFont;
          }
        }
      }
      return { quads };
    },
    // Note: in CSSOM View, both elementFromPoint and elementsFromPoint still
    // skip pointer-events: none elements; ignorePointerEventsNone cannot bypass
    // that from isolated-world DOM APIs alone.
    getNodeForLocation: (p) => {
      const x = +p.x || 0, y = +p.y || 0;
      let el = p.ignorePointerEventsNone === true && document.elementsFromPoint
        ? document.elementsFromPoint(x, y)[0] || null
        : document.elementFromPoint(x, y);
      const seen = new Set();
      // Into shadow roots and same-origin frames, whose points count from their own corner.
      for (;;) {
        const framed = el && frameDoc(el), root = framed || el?.shadowRoot;
        if (!root || !root.elementFromPoint) break;
        seen.add(el);
        const at = origin(framed || docOf(el));
        const inner = root.elementFromPoint(x - at.x, y - at.y);
        if (!inner || seen.has(inner)) break;
        el = inner;
      }
      if (!el) throw new Error("No node found at given location");
      const id = idOf(el);
      return { backendNodeId: id, frameId: frameId(docOf(el)), nodeId: id };
    },
    layoutMetrics: () => {
      const se = document.scrollingElement || document.documentElement;
      const vp = { pageX: scrollX, pageY: scrollY, clientWidth: innerWidth, clientHeight: innerHeight };
      const vv = { offsetX: 0, offsetY: 0, pageX: scrollX, pageY: scrollY, clientWidth: innerWidth, clientHeight: innerHeight, scale: 1, zoom: 1 };
      const cs = { x: 0, y: 0, width: se.scrollWidth, height: se.scrollHeight };
      return { layoutViewport: vp, visualViewport: vv, contentSize: cs, cssLayoutViewport: vp, cssVisualViewport: vv, cssContentSize: cs };
    },
    // A wheel at (x, y): the nearest scrollable box under it scrolls, else the page.
    wheel: (p) => {
      const at = document.elementFromPoint(+p.x || 0, +p.y || 0);
      (scrollable(at) || window).scrollBy(+p.deltaX || 0, +p.deltaY || 0);
      return {};
    },
    // No string eval here: a page's CSP would refuse it. webkit.rs puts the
    // agent's expression or function in the call's own script, which WebKit
    // compiles itself, and hands over what it gave: { ok: value } or { err: thrown }.
    evaluate: async (p, got) => {
      try { if ("err" in got) throw got.err; let v = got.ok; const doc = homeDoc(p); if (p.awaitPromise) v = await v; return { result: remote(v, p.returnByValue, doc, p.objectGroup) }; } catch (e) { return exc(e, p.objectGroup); }
    },
    callFunctionOn: async (p, got) => {
      // With no group of its own, a result joins the group of the object it was called on. A node ("n:") is in none.
      const on = String(p.objectId);
      const group = p.objectGroup ?? (on.startsWith("o:") ? objs.get(+on.slice(2))?.group : undefined);
      try {
        if ("err" in got) throw got.err;
        const fn = got.ok;
        if (typeof fn !== "function") throw new Error("Given expression does not evaluate to a function");
        const doc = homeDoc(p);
        const self = p.objectId ? fromOid(p.objectId) : undefined;
        const args = (p.arguments || []).map((a) => a.objectId ? fromOid(a.objectId) : "unserializableValue" in a ? unserializable(a.unserializableValue) : a.value);
        let v = fn.apply(self, args); if (p.awaitPromise) v = await v;
        return { result: remote(v, p.returnByValue, doc, group) };
      } catch (e) { return exc(e, group); }
    },
    releaseObject: (p) => { if (typeof p.objectId === "string" && p.objectId.startsWith("o:")) objs.delete(+p.objectId.slice(2)); return {}; },
    // With no group named, every object goes: webkit.rs asks that when an agent leaves.
    releaseObjectGroup: (p) => {
      if (typeof p.objectGroup !== "string") objs.clear();
      else for (const [k, o] of objs) if (o.group === p.objectGroup) objs.delete(k);
      return {};
    },
  };
})();
