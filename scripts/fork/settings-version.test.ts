// FORK(app-update): the version beside "Settings" (defaults/frame/settings/fork-version.js).
import { expect, test } from "bun:test";
import { readFile } from "node:fs/promises";
import { versionLabel } from "../../defaults/frame/whatsnew/fork.js";

const text = (path: string) => readFile(new URL(`../../${path}`, import.meta.url), "utf8");
const source = (await text("defaults/frame/settings/fork-version.js")).replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/^export /gm, "");

type Call = [string, unknown[]];
const div = () => {
  const calls: Call[] = [];
  const el: any = new Proxy({ calls }, { get: (target, key: string) => (key === "calls" ? calls : (...args: unknown[]) => { calls.push([key, args]); return el; }) });
  return el;
};
const { buildLabel, headerVersion } = new Function("div", "MONO", `${source}; return { buildLabel, headerVersion };`)(div, "mono");
const FORK = "0.1.21-fork-000623";
const draw = (version: unknown, compact = false): Call[][] => headerVersion({ dim: "#dim" }, version, compact).map((el: { calls: Call[] }) => el.calls);

test("a fork build is named by its number, as What's new names it", () => {
  for (const v of [FORK, "0.1.22-fork-000007", "0.1.21-fork-999999", "0.1.21", "0.1.21-fork-12", "1.0.0-beta", "0.1.21-fork-0001240"]) {
    const { name, base } = versionLabel(v);
    expect(buildLabel(v)).toBe(base ? name.replace(/^Astrolabe build /, "Build ") : null);
  }
});

test("the header shows the short name, and the tooltip the full version", () => {
  const [calls] = draw(FORK);
  expect(calls).toContainEqual(["child", ["Build 623"]]);
  expect(calls).toContainEqual(["tooltip", [FORK]]);
});

test("a version of any length shrinks to the room left and is cut short", () => {
  for (const v of ["0.1.21", FORK, "1.0.0-" + "x".repeat(200)]) {
    const [calls] = draw(v);
    expect(calls).toContainEqual(["min_w", [0]]);
    expect(calls).toContainEqual(["truncate", []]);
    expect(calls).toContainEqual(["tooltip", [v]]);
  }
  expect(draw("0.1.21")[0]).toContainEqual(["child", ["0.1.21"]]);
});

test("a small window leaves a fork build out, and no version draws nothing", () => {
  expect(draw(FORK, true)).toEqual([]);
  expect(draw("0.1.21", true)).toHaveLength(1);
  for (const v of [undefined, null, ""]) expect(draw(v)).toEqual([]);
});

test("Settings' header draws it by one marked seam", async () => {
  expect(await text("defaults/frame/settings/main.js")).toContain(".children(headerVersion(t, u.app.version, compact))) // FORK(app-update)");
});
