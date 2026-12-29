// FORK(web-links): the address field on Home (astrolabe-asks/webfield.js), its copy of the browser
// bar's rules (address.js), and the schemes the published app declares.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import * as A from "../../defaults/mods/astrolabe-asks/address.js";

const read = (p: string) => readFile(new URL(`../../${p}`, import.meta.url), "utf8");

test("web links: Home's address rules are the browser bar's", async () => {
  const [bar, copy] = [await read("defaults/mods/sheet-pane/browser.js"), await read("defaults/mods/astrolabe-asks/address.js")];
  const rules = copy.slice(copy.indexOf("/** Whether `text` is a hostname"));
  expect(rules.length).toBeGreaterThan(2000);
  expect(bar).toContain(rules);
});

// The field with its imports stubbed: what was run, and its input's events.
async function field(platform = "macos") {
  const source = (await read("defaults/mods/astrolabe-asks/webfield.js")).replace(/^import [^;]*;[^\n]*\n/gm, "").replace("export class", "class");
  const runs: [string, any][] = [];
  const clicks: Record<string, (e: any, cx: any) => void> = {};
  const texts: string[] = [];
  const el = (): any => {
    let id = "";
    const p: any = new Proxy({}, {
      get(_t, prop) {
        if (prop === "id") return (v: string) => { id = v; return p; };
        if (prop === "when") return (c: unknown, f: (e: any) => any) => (c ? f(p) : p);
        if (prop === "child") return (c: unknown) => { if (typeof c === "string") texts.push(c); return p; };
        if (prop === "on_click") return (f: any) => { clicks[id] = f; return p; };
        return () => p;
      },
    });
    return p;
  };
  const input: any = { v: "", on_: {}, value() { return this.v; }, set_value(v: string) { this.v = v; }, on(n: string, f: any) { this.on_[n] = f; } };
  const cx = { notify() {}, stop_propagation() {} };
  const make = new Function("div", "h_flex", "v_flex", "Input", "InputState", "run", "window", "TEXT", "RADIUS", "lift", "sink", "decide", `${source}; return new WebField();`);
  const web = make(el, el, el, { new: el }, { new: () => input }, (name: string, args: any) => runs.push([name, args]), () => ({ platform }), {}, {}, () => 0, 0, A.decide);
  const type = (text: string) => { input.v = text; input.on_.change({}, cx); };
  return { web, runs, texts, type, enter: () => input.on_.submit({}, cx), draw: () => { texts.length = 0; return web.draw({}); }, click: (id: string) => clicks[id]({}, cx), input };
}

test("web links: Enter opens an address or a search as a tab, and Home lets go", async () => {
  for (const [text, url] of [["example.com/docs", "https://example.com/docs"], ["rust borrow checker", "https://duckduckgo.com/?q=rust%20borrow%20checker"]]) {
    const f = await field();
    f.type(text);
    f.enter();
    expect(f.runs).toEqual([["browser.open", { url, place: "tab" }], ["astrolabe-projects.main", {}]]);
    expect(f.input.v).toBe("");
  }
  const empty = await field();
  empty.type("  ");
  empty.enter();
  expect(empty.runs).toEqual([]);
});

test("web links: what could be a password is sent nowhere until Search is clicked", async () => {
  const f = await field();
  const secret = "madeupKey0000000000000000Q";
  f.type(secret);
  f.draw();
  expect(f.texts).toEqual([]);
  f.enter();
  f.enter(); // a second Enter is no yes
  expect(f.runs).toEqual([]);
  expect(f.input.v).toBe(secret);
  f.draw();
  expect(f.texts.join(" ")).toContain("Not searched");
  f.click("home-web-search");
  expect(f.runs[0]).toEqual(["browser.open", { url: `https://duckduckgo.com/?q=${secret}`, place: "tab" }]);
  // Typing on ends the hold.
  const g = await field();
  g.type(secret);
  g.enter();
  g.type("example.com");
  g.draw();
  expect(g.texts).toEqual([]);
});

test("web links: no field where the app has no browser pane", async () => {
  expect((await field("linux")).draw()).toBeNull();
  expect((await field("macos")).draw()).not.toBeNull();
});

test("web links: a published build declares http and https, and checks that it does", async () => {
  const text = await read(".github/workflows/fork-mac-build.yml");
  const adds = [...text.matchAll(/-c "(Add :CFBundleURLTypes[^"]*)"/g)].map((m) => m[1]);
  expect(adds.filter((l) => l.includes("URLSchemes:"))).toEqual(["Add :CFBundleURLTypes:0:CFBundleURLSchemes:0 string http", "Add :CFBundleURLTypes:0:CFBundleURLSchemes:1 string https"]);
  expect(text).toContain(`[[ $got == '["http","https"]' ]]`);
});

test("web links: the welcome leaves Home in front, and makes a space on a layout without one", async () => {
  const source = await read("defaults/frame/welcome/main.js");
  const find = source.match(/^function find\(node, id\) \{[\s\S]*?\n\}/m)![0];
  const start = source.match(/\n  start\(\) \{([\s\S]*?)\n  \}/)![1];
  const ran = async (name: string, spaces: unknown[] = []) => {
    const layout = JSON.parse(await read(`defaults/layouts/${name}.json`));
    const runs: string[] = [];
    const done: string[] = [];
    new Function("spaces", "layout", "run", `${find}; return function () {${start}\n};`)(() => spaces, () => layout, (n: string) => runs.push(n)).call({ done: (o: string) => done.push(o) });
    expect(done).toEqual(["finished"]);
    return runs;
  };
  expect(await ran("astrolabe")).toEqual([]);
  expect(await ran("main")).toEqual(["space.new"]);
  expect(await ran("main", [{}])).toEqual([]);
});
