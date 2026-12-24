// FORK(browser): runs the browser.markdown "main" script that ships
// (markdown-script.js filled from the same three files markdown.rs fills it
// from, in the same order) on happy-dom. Shared by browser-markdown.test.ts and
// browser-markdown-pages.test.ts.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { Window } from "happy-dom";
import SelectorItem from "happy-dom/lib/query-selector/SelectorItem.js";

// happy-dom 21.0.4 leaves the nodes of a cloned document owned by the original,
// so a child or descendant selector walks past the clone's <html> to the
// document itself and throws; a browser finds no match. Without this, Defuddle
// (which reads a clone) throws on any page with a footnote-like link, and the
// test would see the builtin fallback a browser never takes.
const match = SelectorItem.prototype.match;
SelectorItem.prototype.match = function (scope, element, ...rest) {
  return element?.nodeType === 9 ? null : match.call(this, scope, element, ...rest);
};

const SRC = join(import.meta.dir, "../../src/browser");
const read = (f: string) => readFileSync(join(SRC, f), "utf8");
const BUNDLE = read("defuddle/index.full.js");

/** The main-scope script, filled as markdown.rs fills it; `patch` is appended to the bundle. */
export function compose(patch = ""): string {
  return read("markdown-script.js")
    .replace("/*@MAIN@*/", () => read("markdown-main.js"))
    .replace("/*@BUILTIN@*/", () => read("markdown.js"))
    .replace("/*@DEFUDDLE@*/", () => BUNDLE + patch);
}
const SCRIPT = compose();

export type Answer = { title?: string; markdown?: string; truncated?: boolean; via?: string; why?: string; error?: string };
const windows: Window[] = [];
export const calls: string[] = [];
/** Closes every window clip() opened and forgets the recorded requests: an afterEach. */
export async function closeWindows(): Promise<void> {
  for (const w of windows.splice(0)) await w.happyDOM.close();
  calls.length = 0;
}

/** Loads `html` at `url` and runs the script with the page's globals; any request is recorded. */
export function clip(html: string, { url = "https://blog.example/post", script = SCRIPT } = {}): Answer {
  const w = new Window({
    url,
    width: 1280,
    height: 900,
    settings: { disableJavaScriptEvaluation: true, disableJavaScriptFileLoading: true, disableCSSFileLoading: true, disableIframePageLoading: true },
  });
  windows.push(w);
  w.document.write(html);
  const spy = (name: string) => (...a: unknown[]) => {
    calls.push(name + " " + String(a[0]));
    throw new Error("no requests");
  };
  const fetch = spy("fetch");
  class XMLHttpRequest { open(...a: unknown[]) { spy("xhr")(...a); } }
  (w as unknown as Record<string, unknown>).fetch = fetch;
  (w as unknown as Record<string, unknown>).XMLHttpRequest = XMLHttpRequest;
  const run = new Function("window", "self", "document", "location", "DOMParser", "URL", "Node", "NodeFilter", "getComputedStyle", "fetch", "XMLHttpRequest", "navigator", script);
  const out = run(w, w, w.document, w.location, w.DOMParser, w.URL, w.Node, w.NodeFilter, w.getComputedStyle.bind(w), fetch, XMLHttpRequest, w.navigator);
  return JSON.parse(out as string) as Answer;
}
