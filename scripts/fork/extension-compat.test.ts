// FORK(browser): the Chrome APIs Astrolabe fills in for extensions on WebKit
// (src/browser/webkit_ext_compat.js), run against a stand-in for WebKit's `chrome`.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createContext, runInContext } from "node:vm";

const script = readFileSync(join(import.meta.dir, "../../src/browser/webkit_ext_compat.js"), "utf8");

let idleFor: number | undefined | Error = 0;
const webkit = { messageHandlers: { astrolabeIdle: { postMessage: async () => { if (idleFor instanceof Error) throw idleFor; return idleFor; } } } };
const runtime = (...permissions: string[]) => ({ id: "x", getManifest: () => ({ permissions }) });

function run(url: string, chrome: Record<string, any> | undefined) {
  const { protocol, pathname } = new URL(url);
  const quiet = { warn() {}, error() {} };
  const page = createContext({ location: { protocol, pathname }, chrome, webkit, console: quiet, queueMicrotask, setInterval, clearInterval }) as Record<string, any>;
  runInContext(script, page);
  return page;
}

test("fills in what is missing and keeps what WebKit has", async () => {
  const get = () => "WebKit's";
  const page = run("webkit-extension://id/astrolabe-background.html", { runtime: runtime("notifications", "downloads"), storage: { managed: { get } }, webNavigation: {} });
  // What stopped 1Password: a listener added while the background starts.
  page.chrome.notifications.onClicked.addListener(() => {});
  page.chrome.webNavigation.onHistoryStateUpdated.addListener(() => {});
  expect(page.chrome.storage.managed.get()).toBe("WebKit's");
  expect(page.chrome.webRequest).toBeUndefined();
  expect(page.chrome.idle).toBeUndefined(); // not asked for
  expect(await page.clients.matchAll({ type: "window" })).toEqual([]);
  expect(await page.chrome.downloads.download({}).then(() => "ran", () => "refused")).toBe("refused");
  expect(await new Promise((done) => page.chrome.downloads.download({}, done))).toBeUndefined();
});

test("idle tells the truth, so a password manager can lock itself", async () => {
  const { idle } = run("webkit-extension://id/astrolabe-background.html", { runtime: runtime("idle") }).chrome;
  idleFor = 59;
  expect(await idle.queryState(60)).toBe("active");
  idleFor = 60;
  expect(await idle.queryState(60)).toBe("idle");
  expect(await new Promise((done) => idle.queryState(60, done))).toBe("idle");
  idleFor = -1;
  expect(await idle.queryState(60)).toBe("locked");
  let first: (now: string) => void = () => {};
  const told = new Promise<string>((done) => idle.onStateChanged.addListener((first = done)));
  expect(await told).toBe("locked");
  // Unlocked, and locked again at once: a new listener hears it too.
  const again = (now: string) => heard.push(now);
  const heard: string[] = [];
  idle.onStateChanged.removeListener(first);
  idle.onStateChanged.addListener(() => { throw new Error("a broken listener"); });
  idle.onStateChanged.addListener(again);
  await Bun.sleep(5_100);
  expect(heard).toEqual(["locked"]);
  idle.onStateChanged.removeListener(again);
  for (const failure of [new Error("no answer"), undefined, NaN]) {
    idleFor = failure;
    expect(await idle.queryState(60)).toBe("idle");
  }
}, 15_000);

test("the popup gets no service worker globals", () => {
  const page = run("webkit-extension://id/popup/index.html", { runtime: runtime("notifications") });
  expect(page.chrome.notifications).toBeDefined();
  expect(page.clients).toBeUndefined();
});

test("leaves other pages alone", () => {
  expect(run("https://example.com/astrolabe-background.html", { runtime: runtime("notifications") }).chrome.notifications).toBeUndefined();
  run("webkit-extension://id/a.html", undefined);
});
