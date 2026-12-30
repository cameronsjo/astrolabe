// FORK(browser-links): the link rules, the click handler and the Settings page's saves.
import { expect, mock, test } from "bun:test";
import { readFile } from "node:fs/promises";

const repo = (path: string) => new URL(`../../${path}`, import.meta.url);
const text = (path: string) => readFile(repo(path), "utf8");
const { DEFAULTS, entry, linkSettings, parts, route } = await import(repo("defaults/shared/rules.js").href);
const defaults = linkSettings({});

test("the Settings page and browser-links share defaults/shared/rules.js", async () => {
  expect(await text("defaults/frame/settings/fork-links.js")).toContain('from "astrolabe/rules.js"');
  expect(await text("defaults/mods/browser-links/link.js")).toContain('from "astrolabe/rules.js"');
  expect(await text("defaults/frame/settings/fork-link-rules.js").catch(() => null)).toBeNull();
  expect(await text("defaults/mods/browser-links/rules.js").catch(() => null)).toBeNull();
});

test("only the astrolabe layout names browser-links, and it takes web links only", async () => {
  for (const name of ["astrolabe", "main", "terminals", "win98"]) {
    const layout = JSON.parse(await text(`defaults/layouts/${name}.json`).catch(() => "{}"));
    expect([name, (layout.link_handlers ?? []).includes("browser-links")]).toEqual([name, name === "astrolabe"]);
  }
  expect(JSON.parse(await text("defaults/mods/browser-links/mod.json")).link_handlers).toEqual([{ kind: "url", pattern: "(?i)^https?://" }]);
});

test("default rules: dev servers and GitHub inside, sign-ins and the rest outside", () => {
  const cases: [string, string | null][] = [
    ["http://localhost:5173/", "astrolabe"],
    ["http://127.0.0.1:8080", "astrolabe"],
    ["http://app.localhost:3000/x", "astrolabe"],
    ["https://github.com/a/b/pull/1#discussion", "astrolabe"],
    ["HTTPS://GitHub.com./a", "astrolabe"],
    ["https://github.com/login/device", "web"],
    ["https://github.com/login?return_to=x", "web"],
    ["https://github.com/loginova/repo", "astrolabe"],
    ["https://accounts.google.com/o/oauth2", "web"],
    ["https://example.com/github.com", "web"],
    ["https://github.com.example.com/", "web"],
    ["https://notgithub.com/", "web"],
    ["mailto:a@b.test", null],
    ["file:///tmp/a.html", null],
    ["https://", null],
  ];
  for (const [url, goes] of cases) expect([url, route(defaults, url)]).toEqual([url, goes]);
});

test("a url can't pass for another host", () => {
  expect(parts("https://github.com@evil.test/")?.host).toBe("evil.test");
  // Clear to no parser, or spelled another way once loaded: always the web browser.
  for (const url of ["https://evil.test\\@github.com/", "https://github.com\\@evil.test/", "https://%67ithub.com/", "https://git\u00adhub.com/", "http://evil.test:x.localhost/", "http://evil.test:80.localhost/", "http://[::1]x.localhost/", "https://github.com/a b"]) {
    expect([url, route({ ...defaults, other: "astrolabe" }, url)]).toEqual([url, "web"]);
  }
  for (const path of ["/./login/x", "/x/../login", "/%2e/login", "/../login", "/a/%2E%2e/login", "//login", "/%6cogin", "/LOGIN/x", "/login//..", "/login//../oauth", "/login/x//../../oauth"]) {
    expect([path, route(defaults, `https://github.com${path}`)]).toEqual([path, "web"]);
  }
  expect(parts("https://evil.test#@github.com/")?.host).toBe("evil.test");
  expect(parts("https://evil.test?@github.com/")?.host).toBe("evil.test");
  expect(parts("https://a b/")).toBeNull();
  expect(parts("http://[::1]:3000/x")).toEqual({ host: "[::1]", path: "/x" });
});

test("list entries: hosts, wildcards, paths and pasted urls; anything else is refused", () => {
  const cases: [string, string | null][] = [
    [" Example.com ", "example.com"],
    ["https://example.com:8443/", "example.com"],
    ["*.Vercel.app", "*.vercel.app"],
    ["https://*.okta.com", "*.okta.com"],
    ["github.com/login/", "github.com/login"],
    ["[::1]:3000", "[::1]"],
    ["", null], ["two words", null], ["*", null], ["a.*.com", null], ["https://", null],
  ];
  for (const [typed, saved] of cases) expect([typed, entry(typed)]).toEqual([typed, saved]);
  const wild = { ...defaults, inside: ["*.vercel.app"] };
  expect(route(wild, "https://vercel.app/")).toBe("astrolabe");
  expect(route(wild, "https://a.b.vercel.app/")).toBe("astrolabe");
  expect(route(wild, "https://notvercel.app/")).toBe("web");
});

test("settings: outside wins, an empty list stays empty, bad values fall back", () => {
  const both = linkSettings({ browser: { links: { inside: ["a.test"], outside: ["a.test/x"], other: "astrolabe" } } });
  expect(route(both, "https://a.test/x/y")).toBe("web");
  expect(route(both, "https://b.test/")).toBe("astrolabe");
  expect(linkSettings({ browser: { links: { inside: [] } } }).inside).toEqual([]);
  expect(linkSettings({ browser: { links: { inside: "x", where: "moon", other: 3, enabled: "no" } } })).toEqual(defaults);
  expect(linkSettings({ browser: { links: null } })).toEqual(defaults);
  for (const rule of [...DEFAULTS.inside, ...DEFAULTS.outside]) expect(entry(rule)).toBe(rule);
});

type Scene = { settings?: unknown; raw?: string; browsers?: any[]; panes?: any[] };
async function click(link: any, source: any = {}, scene: Scene = {}) {
  const calls: [string, any][] = [];
  const source_js = (await text("defaults/mods/browser-links/link.js")).replace(/^import [^;]*;\n/gm, "").replace("export async function", "async function");
  const { handleLink } = new Function("appHome", "browsers", "panes", "readTextFile", "run", "linkSettings", "route", `${source_js}; return { handleLink };`)(
    () => "/home", () => scene.browsers ?? [], () => scene.panes ?? [{ pane: "p1", tab: "t1", focused: true }],
    async () => scene.raw ?? (scene.settings ? JSON.stringify({ browser: { links: scene.settings } }) : null),
    (name: string, args: any) => calls.push([name, args]), linkSettings, route);
  const url = typeof link === "string" ? { kind: "url", raw: link, url: link } : link;
  return { answer: await handleLink({ link: url, source: { terminal: "x1", machine: null, pane: "p1", tab: "t1", space: "s1", ...source } }), calls };
}
const dev = "http://localhost:3000/";
const page = (browser: string, pane: string, more = {}) => ({ browser, pane, space: "s1", profile: "person", ...more });

test("a listed link opens right of its terminal; the rest go to the web browser", async () => {
  expect(await click(dev)).toEqual({ answer: "handled", calls: [["browser.open", { url: dev, place: "right", pane: "p1", focus: true }]] });
  for (const [link, source, scene] of [
    ["https://example.com/", {}, {}],
    [dev, { machine: "box" }, {}],
    [dev, { space: undefined }, {}],
    [dev, {}, { settings: { enabled: false } }],
    [{ kind: "url", url: dev, program: true }, {}, { settings: { programs: false } }],
    [{ kind: "file", raw: "a.md", path: "/a.md" }, {}, {}],
  ] as [any, any, Scene][]) expect(await click(link, source, scene)).toEqual({ answer: "pass", calls: [] });
  // A settings.json that can't be read means the defaults.
  expect((await click(dev, {}, { raw: "{" })).answer).toBe("handled");
});

test("the space's browser is reused: the one in the same tab first, never a test-profile or named-profile page", async () => {
  const panes = [{ pane: "p1", tab: "t1", focused: true }, { pane: "p2", tab: "t2" }, { pane: "p3", tab: "t1" }];
  const browsers = [page("b1", "p2"), page("b2", "p3")];
  expect((await click(dev, {}, { browsers, panes })).calls).toEqual([["browser.page_new", { browser: "b2", url: dev }], ["pane.focus", { pane: "p3" }]]);
  for (const other of [page("b1", "p2", { shown: false }), page("b1", "p2", { profile: "agent" }), page("b1", "p2", { profile_id: "0F6B1C52-1111-4A6E-9A53-6D6A3C1E0A01" }), page("b1", "p2", { space: "s2" }), page("b1", "p2", { pane: null })]) {
    expect((await click(dev, {}, { browsers: [other], panes })).calls.map(([name]) => name)).toEqual(["browser.open"]);
  }
  // An empty page is used.
  expect((await click(dev, {}, { browsers: [page("b1", "p3", { url: "about:blank" })], panes })).calls[0]).toEqual(["browser.navigate", { browser: "b1", url: dev }]);
  expect((await click(dev, {}, { browsers, panes, settings: { where: "right" } })).calls[0][1].place).toBe("right");
});

test("a program's link never takes the keyboard or the page from where the person is", async () => {
  const link = { kind: "url", raw: dev, url: dev, program: true };
  const away = [{ pane: "p1", tab: "t1", focused: false }, { pane: "p9", tab: "t9", focused: true }];
  expect((await click(link, {}, { browsers: [page("b1", "p1")], panes: away })).calls).toEqual([["browser.page_new", { browser: "b1", url: dev }]]);
  expect((await click(link, {}, { panes: away, settings: { where: "tab" } })).calls).toEqual([["browser.open", { url: dev, place: "tab", pane: "p1", focus: false }]]);
  expect((await click(link, {}, { settings: { where: "tab" } })).calls[0][1].focus).toBe(true);
  // Typing in another pane of the same tab, and reading a page in another tab.
  const beside = [{ pane: "p1", tab: "t1" }, { pane: "p2", tab: "t1", focused: true }];
  expect((await click(link, {}, { panes: beside })).calls).toEqual([["browser.open", { url: dev, place: "right", pane: "p1", focus: false }]]);
  // The person is on the page beside the terminal.
  const onPage = [{ pane: "p1", tab: "t1" }, { pane: "p2", tab: "t1", focused: true }];
  expect((await click(link, {}, { panes: onPage, browsers: [page("b1", "p2")] })).calls).toEqual([["browser.open", { url: dev, place: "right", pane: "p1", focus: false }]]);
  const reading = [{ pane: "p1", tab: "t1" }, { pane: "p9", tab: "t9", focused: true }];
  const browsers = [page("b1", "p9")];
  expect((await click(link, {}, { panes: reading, browsers })).calls.map(([name]) => name)).toEqual(["browser.open"]);
  expect((await click(dev, {}, { panes: reading, browsers })).calls[0]).toEqual(["browser.page_new", { browser: "b1", url: dev }]);
});

const any: any = new Proxy(() => any, { get: (_t, key) => (key === Symbol.toPrimitive ? () => "" : any), apply: () => any });
mock.module("gpui-kit", () => ({ div: any, svg: any }));
mock.module("gpui-base", () => ({ v_flex: any, h_flex: any, Input: any, InputState: { new: () => { let v = ""; return { on() {}, value: () => v, set_value(next: string) { v = next; } }; } } }));
mock.module("herdr", () => ({ window: () => ({ platform: "macos" }), layout: () => ({}), run: async () => null, shared: () => undefined }));

test("Settings saves only what differs from the defaults and keeps other browser settings", async () => {
  const { linksPage, setLink } = await import(repo("defaults/frame/settings/fork-links.js").href);
  const person: any = { zoom: 1, browser: { block_trackers: false } };
  setLink(person, "where", "tab");
  expect(person.browser).toEqual({ block_trackers: false, links: { where: "tab" } });
  setLink(person, "where", "space");
  expect(person).toEqual({ zoom: 1, browser: { block_trackers: false } });
  const bare: any = {};
  setLink(bare, "inside", [...DEFAULTS.inside]);
  expect(bare).toEqual({});

  const saved: any = {};
  const page = { ...linksPage, change: (edit: (p: any) => void) => edit(saved) } as any;
  const cx = { notify() {} };
  page.initLinks();
  const add = (key: string, typed: string) => { page.linkInputs[key].set_value(typed); page.addLinkHost(key, cx); };
  add("inside", "*.vercel.app");
  add("inside", "*.VERCEL.app");
  expect(saved.browser.links.inside).toEqual([...DEFAULTS.inside, "*.vercel.app"]);
  add("outside", "two words");
  expect(page.linkErrors.outside).toContain("Not a host");
  expect(saved.browser.links.outside).toBeUndefined();
  page.removeLinkHost("inside", "*.vercel.app", cx);
  expect(saved).toEqual({});
  page.removeLinkHost("inside", "github.com", cx);
  expect(route(linkSettings(saved), "https://github.com/a")).toBe("web");
});
