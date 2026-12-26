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
  // Extractors that build their answer from the page's visible DOM, with the
  // site each is for. Any other extractor (some read data attributes or page
  // stores) must add no word the page doesn't show; these may add their own
  // metadata: any number (dates, scores, ids) and up to 5% other words
  // ("points", "comments"). Defuddle picks an extractor by a substring of the
  // host, so news.ycombinator.com.example.net gets the HN one: the host must be
  // the site or under it.
  const READS_PAGE = new Map([["wikipedia", "wikipedia.org"], ["hackernews", "news.ycombinator.com"], ["reddit", "reddit.com"],
    ["github", "github.com"], ["substack", "substack.com"]]);
  const SLACK = { generic: 0.01, readsPage: 0.05 };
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
  // Words, counted per text node: textContent runs blocks together
  // ("notes" + "Paragraph"), which would count words neither side has.
  const WORD = /[\p{L}\p{N}]+/gu;
  const counts = (root) => {
    const m = new Map();
    const add = (text) => { for (const w of (text || "").toLowerCase().match(WORD) || []) m.set(w, (m.get(w) || 0) + 1); };
    if (typeof root === "string") { add(root); return m; }
    const stack = [root];
    while (stack.length) {
      const n = stack.pop();
      if (n.nodeType === 3) add(n.data);
      else if (!/^(SCRIPT|STYLE|NOSCRIPT|TEMPLATE)$/i.test(n.nodeName || "")) for (const c of n.childNodes) stack.push(c);
    }
    return m;
  };
  const seen = counts(copy.body);
  // The visible text as one line (text nodes joined by spaces), for the title.
  const parts = [];
  for (const stack = [copy.body]; stack.length;) {
    const n = stack.pop();
    if (n.nodeType === 3) parts.push(n.data);
    else if (!/^(SCRIPT|STYLE|NOSCRIPT|TEMPLATE)$/i.test(n.nodeName || "")) for (let i = n.childNodes.length - 1; i >= 0; i--) stack.push(n.childNodes[i]);
  }
  const shownText = parts.join(" ").toLowerCase().replace(/\s+/g, " ");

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
  // The answer must be the page the reader sees: each word at most as often
  // as the page shows it. An extractor that read an attribute or a hidden store
  // would bring words, or more copies of them, than the page has.
  const ext = typeof res.extractorType === "string" ? res.extractorType : "";
  // Any other extractor may read page data the reader never sees (a store in
  // an attribute, link addresses, short tokens the word count can't weigh).
  const site = READS_PAGE.get(ext);
  const host = location.hostname.toLowerCase();
  if (ext && !(site && (host === site || host.endsWith("." + site)))) return builtin("main", "extractor " + ext);
  const slack = ext ? SLACK.readsPage : SLACK.generic;
  let total = 0, excess = 0;
  for (const [w, n] of counts(new DOMParser().parseFromString(res.content, "text/html").body)) {
    if (slack === SLACK.readsPage && /^\p{N}+$/u.test(w)) continue;
    total += n;
    excess += Math.max(0, n - (seen.get(w) || 0));
  }
  if (total && excess > total * slack) return builtin("main", "not on page");

  // 3. Our pass, in a document that runs and loads nothing.
  const doc = new DOMParser().parseFromString("<!doctype html><html><head></head><body></body></html>", "text/html");
  const body = doc.body;
  body.innerHTML = res.content;
  // An embed becomes a link labelled with its address: its title or
  // aria-label is page text the seen-words check never counted.
  const link = (href) => {
    const a = doc.createElement("a");
    a.setAttribute("href", href);
    a.textContent = href;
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
      if (href) el.replaceWith(link(href)); else el.remove();
      continue;
    }
    if (DROP.has(tag) || el.namespaceURI === "http://www.w3.org/2000/svg") { el.remove(); continue; }
    // A merged cell makes Defuddle keep the whole table as HTML; unmerged, it is a markdown table.
    if (tag === "TD" || tag === "TH") { el.removeAttribute("colspan"); el.removeAttribute("rowspan"); }
    if (tag === "SUP" || tag === "SUB") {
      // A footnote reference keeps its id: Defuddle's Turndown rules write
      // <sup id="fnref:N"> as [^N]; without it the footnote stays HTML.
      for (const at of [...el.attributes]) if (!(at.name === "id" && /^fnref/.test(at.value))) el.removeAttribute(at.name);
      continue;
    }
    for (const at of [...el.attributes]) {
      const name = at.name.toLowerCase();
      if (name.startsWith("on") || name === "style" || name === "srcset" || name === "srcdoc" || name === "formaction") { el.removeAttribute(at.name); continue; }
      if (URL_ATTRS.has(name) || name.endsWith(":href")) {
        const v = at.value.trim();
        if (name === "href" && v.startsWith("#")) { el.setAttribute(at.name, v.replace(/`/g, "%60")); continue; } // footnotes
        // A backtick in a URL would open a code span the renderer never sees
        // (it reads the link first), hiding what follows from the final check.
        const ok = safeUrl(v);
        if (ok) el.setAttribute(at.name, ok.replace(/`/g, "%60")); else el.removeAttribute(at.name);
        continue;
      }
      if (name === "title") { el.removeAttribute(at.name); continue; }
      if (name === "alt") {
        el.setAttribute(at.name, at.value.replace(/`/g, "'"));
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

  // 5. The same shape as the builtin's answer, finished before the check, so
  // the check reads exactly what is handed over: nothing is added or cut after it.
  // The title too: a hidden og:title or headline is not the page's.
  const norm = (t) => String(t || "").toLowerCase().replace(/\s+/g, " ").trim();
  const shown = (t) => { const n = norm(t); return !!n && (shownText.includes(n) || norm(document.title).includes(n)); };
  let title = (res.title && shown(res.title) ? res.title : document.title || "").replace(/\s+/g, " ").trim();
  if (typeof title.toWellFormed === "function") title = title.toWellFormed();
  md = md.replace(/\n{3,}/g, "\n\n").trim();
  if (title && !/^# /m.test(md)) md = "# " + title.replace(/([\\`*_[\]<>#])/g, "\\$1") + (md ? "\n\n" + md : "");
  if (!md) return builtin("main", "empty");
  const truncated = md.length > LIMIT;
  if (truncated) md = md.slice(0, LIMIT);
  if (typeof md.toWellFormed === "function") md = md.toWellFormed();

  // 6. The final check, outside code: no tag but a bare <sup>, <sub> or <br>,
  // no comment or processing instruction, no URL we would not let through.
  // Code is found as CommonMark finds it: a backslash escapes the next
  // character (so \\< is a live <), and a backtick run is a code span only when
  // unescaped and closed by a run of the same length.
  // A fence closes on a run at least as long as its opener.
  const noFences = md.replace(/^(`{3,})[^`\n]*\n[\s\S]*?^\1`*[ \t]*$/gm, "").replace(/^(~{3,})[^\n]*\n[\s\S]*?^\1~*[ \t]*$/gm, "");
  let outside = "";
  const live = [];
  for (let i = 0; i < noFences.length;) {
    const c = noFences[i];
    if (c === "\\") { outside += noFences.slice(i, i + 2); i += 2; continue; }
    if (c === "`") {
      let j = i;
      while (noFences[j] === "`") j++;
      const run = j - i;
      let k = j, close = -1;
      // A code span ends at its paragraph: a blank line leaves the run unclosed.
      while (k < noFences.length) {
        if (noFences[k] === "\n" && /^\n[ \t]*\n/.test(noFences.slice(k, k + 64))) break;
        if (noFences[k] !== "`") { k++; continue; }
        let e = k;
        while (noFences[e] === "`") e++;
        if (e - k === run) { close = k; break; }
        k = e;
      }
      if (close < 0) { outside += noFences.slice(i, j); i = j; continue; }
      outside += " ".repeat(close + run - i);
      i = close + run;
      continue;
    }
    if (c === "<") live.push(outside.length);
    outside += c;
    i++;
  }
  for (const p of live) {
    const rest = outside.slice(p + 1, p + 2049);
    if (/^[!?]/.test(rest)) return builtin("main", "check: comment");
    const auto = /^([a-z][a-z0-9+.-]*:[^>\s]*)>/i.exec(rest);
    if (auto) { if (!safeUrl(auto[1])) return builtin("main", "check: url"); continue; }
    const t = /^(\/?)([A-Za-z][A-Za-z0-9:-]*)(?=[\s\/>])([^>]*)>/.exec(rest);
    if (!t) continue; // a bare < (a < b) is text
    const tag = t[2].toLowerCase();
    if (!(((tag === "sup" || tag === "sub") && t[3] === "") || (tag === "br" && !t[1] && /^\s*\/?$/.test(t[3])))) return builtin("main", "check: tag " + tag);
  }
  for (const m of outside.matchAll(/\]\(\s*<?([^)\s>]+)/g)) {
    const dest = m[1];
    if (dest.startsWith("#")) continue;
    if (!safeUrl(dest) || /^\s*[a-z][a-z0-9+.-]*:/i.test(dest) && !/^(https?|mailto):/i.test(dest)) return builtin("main", "check: url");
  }

  return { title, markdown: md, truncated, via: "defuddle" };
}
