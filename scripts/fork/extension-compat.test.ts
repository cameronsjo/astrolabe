// FORK(browser): the Chrome APIs Astrolabe fills in for extensions on WebKit
// (src/browser/webkit_ext_compat.js), run against a stand-in for WebKit's `chrome`.
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createContext, runInContext } from "node:vm";

const script = readFileSync(join(import.meta.dir, "../../src/browser/webkit_ext_compat.js"), "utf8");

function run(url: string, chrome: Record<string, any> | undefined) {
  const { protocol, pathname } = new URL(url);
  const page = createContext({ location: { protocol, pathname }, chrome, console, queueMicrotask }) as Record<string, any>;
  runInContext(script, page);
  return page;
}

test("fills in what is missing and keeps what WebKit has", async () => {
  const get = () => "WebKit's";
  const page = run("webkit-extension://id/astrolabe-background.html", { runtime: { id: "x" }, storage: { managed: { get } }, webNavigation: {} });
  // What stopped 1Password: a listener added while the background starts.
  page.chrome.notifications.onClicked.addListener(() => {});
  page.chrome.webNavigation.onHistoryStateUpdated.addListener(() => {});
  expect(page.chrome.storage.managed.get()).toBe("WebKit's");
  expect(page.chrome.webRequest).toBeUndefined();
  expect(await page.chrome.idle.queryState(60)).toBe("active");
  expect(await new Promise((done) => page.chrome.idle.queryState(60, done))).toBe("active");
  expect(await page.clients.matchAll({ type: "window" })).toEqual([]);
  expect(page.chrome.downloads.download({}).then(() => "ran", () => "refused")).resolves.toBe("refused");
});

test("the popup gets no service worker globals", () => {
  const page = run("webkit-extension://id/popup/index.html", { runtime: {} });
  expect(page.chrome.notifications).toBeDefined();
  expect(page.clients).toBeUndefined();
});

test("leaves other pages alone", () => {
  expect(run("https://example.com/astrolabe-background.html", { runtime: {} }).chrome.notifications).toBeUndefined();
  run("webkit-extension://id/a.html", undefined);
});
