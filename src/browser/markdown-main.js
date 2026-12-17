// browser.markdown "main" scope with Defuddle (FORK(browser)). One arrow
// function, called by markdown-script.js with the Defuddle library and the
// builtin converter (markdown.js). It answers { title, markdown, truncated, via }
// or the builtin's answer with via: "builtin".
//
// Defuddle never sees the live page: it runs on an inert copy
// (document.cloneNode(true)), so nothing it does loads a resource or changes
// the page. Its HTML then goes through a pass of our own in a DOMParser
// document before Turndown, and the markdown through a final check. Any
// doubt falls back to the builtin converter on the live page.
(lib, builtin) => {
  const LIMIT = 1000000;
  const SEEN = 0.9; // share of the answer's words that must appear in the page's visible text
  const SAFE_SCHEMES = new Set(["http:", "https:", "mailto:"]);
  const URL_ATTRS = new Set(["href", "src", "action", "formaction", "poster", "xlink:href", "data", "cite", "background",
    "longdesc", "ping", "manifest", "codebase", "archive", "usemap", "icon", "profile", "itemtype", "dynsrc", "lowsrc"]);
  const EMBEDS = new Set(["IFRAME", "FRAME", "VIDEO", "AUDIO", "OBJECT", "EMBED", "PORTAL", "FENCEDFRAME"]);
  const DROP = new Set(["SVG", "CANVAS", "TEMPLATE", "SCRIPT", "STYLE", "LINK", "META", "BASE", "FORM", "INPUT", "BUTTON",
    "SELECT", "TEXTAREA", "DIALOG", "NOSCRIPT", "SOURCE", "TRACK", "PICTURE-SOURCE", "PARAM", "APPLET", "FRAMESET"]);
  const LANGS = new Set(["bash", "sh", "shell", "zsh", "fish", "powershell", "ps1", "bat", "console", "c", "h", "cpp", "c++", "cc",
    "hpp", "cs", "csharp", "java", "kotlin", "kt", "scala", "groovy", "go", "golang", "rust", "rs", "swift", "objc", "objective-c",
    "python", "py", "ruby", "rb", "php", "perl", "pl", "lua", "r", "julia", "dart", "elixir", "ex", "erlang", "haskell", "hs",
    "ocaml", "fsharp", "clojure", "lisp", "scheme", "zig", "nim", "javascript", "js", "jsx", "mjs", "typescript", "ts", "tsx",
    "json", "jsonc", "json5", "yaml", "yml", "toml", "ini", "xml", "html", "css", "scss", "sass", "less", "sql", "graphql", "gql",
    "markdown", "md", "tex", "latex", "diff", "patch", "dockerfile", "docker", "makefile", "make", "cmake", "nix", "hcl",
    "terraform", "tf", "proto", "protobuf", "regex", "text", "txt", "plaintext", "plain", "csv", "log", "vim", "asm", "nasm",
    "wasm", "solidity", "vue", "svelte", "astro", "matlab", "fortran", "cobol", "pascal", "ada", "vb", "vbnet", "http", "nginx",
    "apache", "properties", "mermaid", "math"]);

  const hidden = (el) => {
    if (el.hidden) return true;
    const s = () => el.ownerDocument.defaultView?.getComputedStyle(el);
    if (typeof el.checkVisibility === "function") {
      if (el.checkVisibility({ visibilityProperty: true, opacityProperty: true, checkOpacity: true, checkVisibilityCSS: true })) return false;
      return s()?.display !== "contents";
    }
    const st = s();
    return !!st && (st.display === "none" || st.visibility === "hidden" || st.opacity === "0");
  };

  // A URL we let through: http(s) or mailto once the URL parser has had its
  // say (it drops tabs, newlines and leading spaces, so "JaVa\tscript:" is
  // javascript:). A relative URL resolves against the page.
  const safeUrl = (v) => {
    if (typeof v !== "string") return null;
    try {
      const u = new URL(v.trim(), document.baseURI);
      return SAFE_SCHEMES.has(u.protocol) ? u.href : null;
    } catch { return null; }
  };

  // 1. The inert copy, without what the reader can't see.
  const copy = document.cloneNode(true);
  if (!document.body || !copy.body) return builtin("main", "no body");
  const drop = [];
  const stack = [[document.body, copy.body]];
  while (stack.length) {
    const [a, b] = stack.pop();
    const ac = a.children, bc = b.children;
    if (ac.length !== bc.length) return builtin("main", "copy differs"); // the copy is not the page: don't guess
    for (let i = 0; i < ac.length; i++) {
      if (ac[i].tagName !== bc[i].tagName) return builtin("main", "copy differs");
      if (hidden(ac[i])) drop.push(bc[i]);
      else stack.push([ac[i], bc[i]]);
    }
  }
  for (const n of drop) n.remove();
  // Page scripts the reader never sees (JSON-LD, app state, config) are no
  // article: some extractors build the whole answer from them. Math scripts stay.
  for (const s of copy.querySelectorAll("script")) {
    if (!/^\s*math\//i.test(s.getAttribute("type") || "")) s.remove();
  }
  const visible = new Set((copy.body.textContent || "").toLowerCase().match(/[\p{L}\p{N}]{3,}/gu) || []);

  // 2. Defuddle, synchronous only: the async extractors are the only callers of fetch.
  const Defuddle = typeof lib === "function" ? lib : lib && lib.default;
  const toMarkdown = (Defuddle && Defuddle.createMarkdownContent) || (lib && lib.createMarkdownContent);
  if (typeof Defuddle !== "function" || typeof toMarkdown !== "function") return builtin("main", "no library");
  const noFetch = () => Promise.reject(new Error("browser.markdown makes no requests"));
  const d = new Defuddle(copy, { url: location.href, useAsync: false, fetch: noFetch });
  // parse() answers the whole body when extraction finds nothing or throws
  // (_fallbackResponse in 0.19.13): note it and use the builtin instead.
  let fellBack = false;
  const inner = d.defuddle;
  if (!inner || typeof inner._fallbackResponse !== "function") return builtin("main", "library shape");
  const fallback = inner._fallbackResponse;
  inner._fallbackResponse = function (...a) { fellBack = true; return fallback.apply(this, a); };
  const res = d.parse();
  if (fellBack || !res || typeof res.content !== "string" || !res.content.trim() || !(res.wordCount > 0)) return builtin("main", fellBack ? "no article" : "empty");
  // The answer must be the page the reader sees: an extractor that read an
  // attribute or a hidden store would bring words the page never shows.
  const said = (new DOMParser().parseFromString(res.content, "text/html").body.textContent || "").toLowerCase().match(/[\p{L}\p{N}]{3,}/gu) || [];
  if (said.length && said.filter((w) => visible.has(w)).length / said.length < SEEN) return builtin("main", "not on page");

  // 3. Our pass, in a document that runs and loads nothing.
  const doc = new DOMParser().parseFromString("<!doctype html><html><head></head><body></body></html>", "text/html");
  const body = doc.body;
  body.innerHTML = res.content;
  const link = (el, href) => {
    const label = (el.getAttribute("title") || el.getAttribute("aria-label") || "").replace(/\s+/g, " ").trim();
    const a = doc.createElement("a");
    a.setAttribute("href", href);
    a.textContent = label || href;
    const p = doc.createElement("p");
    p.appendChild(a);
    return p;
  };
  for (const el of [...body.querySelectorAll("*")]) {
    if (!el.isConnected) continue;
    const tag = el.tagName.toUpperCase();
    if (EMBEDS.has(tag)) {
      const src = el.getAttribute("src") || el.getAttribute("data") || el.querySelector("source[src]")?.getAttribute("src");
      const href = safeUrl(src);
      if (href) el.replaceWith(link(el, href)); else el.remove();
      continue;
    }
    if (DROP.has(tag) || el.namespaceURI === "http://www.w3.org/2000/svg") { el.remove(); continue; }
    // A merged cell makes Defuddle keep the whole table as HTML; unmerged, it is a markdown table.
    if (tag === "TD" || tag === "TH") { el.removeAttribute("colspan"); el.removeAttribute("rowspan"); }
    if (tag === "SUP" || tag === "SUB") {
      for (const at of [...el.attributes]) if (!(at.name === "id" && /^fnref/.test(at.value))) el.removeAttribute(at.name);
      continue;
    }
    for (const at of [...el.attributes]) {
      const name = at.name.toLowerCase();
      if (name.startsWith("on") || name === "style" || name === "srcset" || name === "srcdoc" || name === "formaction") { el.removeAttribute(at.name); continue; }
      if (URL_ATTRS.has(name) || name.endsWith(":href")) {
        const v = at.value.trim();
        if (name === "href" && v.startsWith("#")) continue; // footnotes
        const ok = safeUrl(v);
        if (ok) el.setAttribute(at.name, ok); else el.removeAttribute(at.name);
      }
    }
    if (tag === "IMG" && !el.getAttribute("src")) { el.remove(); continue; }
    if (tag === "CODE" || tag === "PRE") {
      const langs = [el.getAttribute("data-lang"), el.getAttribute("data-language"),
        ...[...el.classList].filter((c) => /^(lang|language)-/.test(c)).map((c) => c.replace(/^(lang|language)-/, ""))].filter(Boolean);
      if (langs.some((l) => !LANGS.has(l.toLowerCase()))) {
        el.removeAttribute("data-lang");
        el.removeAttribute("data-language");
        for (const c of [...el.classList]) if (/^(lang|language)-/.test(c)) el.classList.remove(c);
      }
    }
  }

  // 4. Markdown.
  let md = toMarkdown(body.innerHTML, location.href);
  if (typeof md !== "string" || md.startsWith("Partial conversion completed with errors")) return builtin("main", "conversion error");

  // 5. The final check, outside code: no tag but a bare <sup>/<sub>, no URL
  // we would not let through.
  // Math ($…$) stays in: a tag needs the HTML shape (name, then space, / or >), so $k<n$ passes.
  const prose = md.replace(/^(`{3,}|~{3,})[^\n]*\n[\s\S]*?^\1[ \t]*$/gm, "").replace(/(`+)[^`]*?\1/g, "");
  for (const m of prose.matchAll(/(^|[^\\])<(\/?)([A-Za-z][A-Za-z0-9:-]*)(?=[\s\/>])([^>]*)>/g)) {
    const tag = m[3].toLowerCase();
    const autolink = !m[2] && /^[a-z][a-z0-9+.-]*:/i.test(m[3] + m[4]);
    if (autolink) { if (!safeUrl(m[3] + m[4])) return builtin("main", "check: url"); continue; }
    if (!(((tag === "sup" || tag === "sub") && m[4] === "") || (tag === "br" && !m[2] && /^\s*\/?$/.test(m[4])))) return builtin("main", "check: tag " + tag);
  }
  // Comments and processing instructions: a renderer hides them, an agent reads them.
  if (/(^|[^\\])<[!?]/.test(prose)) return builtin("main", "check: comment");
  // Autolinks of any scheme, dots and pluses included (<web+x:…>, <x-apple.systempreferences:…>).
  for (const m of prose.matchAll(/(^|[^\\])<([a-z][a-z0-9+.-]*:[^>\s]*)>/gi)) {
    if (!safeUrl(m[2])) return builtin("main", "check: url");
  }
  for (const m of prose.matchAll(/\]\(\s*<?([^)\s>]+)/g)) {
    const dest = m[1];
    if (dest.startsWith("#")) continue;
    if (!safeUrl(dest) || /^\s*[a-z][a-z0-9+.-]*:/i.test(dest) && !/^(https?|mailto):/i.test(dest)) return builtin("main", "check: url");
  }

  // 6. The same shape as the builtin's answer.
  let title = (res.title || document.title || "").replace(/\s+/g, " ").trim();
  if (typeof title.toWellFormed === "function") title = title.toWellFormed();
  md = md.replace(/\n{3,}/g, "\n\n").trim();
  if (title && !/^# /m.test(md)) md = "# " + title.replace(/([\\`*_[\]<>#])/g, "\\$1") + (md ? "\n\n" + md : "");
  if (!md) return builtin("main", "empty");
  const truncated = md.length > LIMIT;
  if (truncated) md = md.slice(0, LIMIT);
  if (typeof md.toWellFormed === "function") md = md.toWellFormed();
  return { title, markdown: md, truncated, via: "defuddle" };
}
