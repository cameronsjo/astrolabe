// FORK(browser-profiles): the profile menu and the letter that stands for a profile.
import { expect, test } from "bun:test";
import { readFile } from "node:fs/promises";

const text = (path: string) => readFile(new URL(`../../${path}`, import.meta.url), "utf8");
const strip = (src: string) => src.replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/export default class (\w+)/, "class $1").replace(/^export /gm, "");
const badgeOf = async () => new Function("div", "TEXT", "RADIUS", strip(await text("defaults/mods/browser-profiles/badge.js")) + "; return { profilesOf, letter };")(() => null, {}, {});

test("the browser bar's letter is the menu's", async () => {
  expect(await text("defaults/mods/sheet-pane/badge.js")).toBe(await text("defaults/mods/browser-profiles/badge.js"));
});

test("a profile's letter is its first whole character", async () => {
  const { letter } = await badgeOf();
  expect(["work", " élan", "🐕 dogs", "", 7].map(letter)).toEqual(["W", "É", "🐕", "?", "7"]);
});

test("the menu lists Personal first and marks the page's profile", async () => {
  const { profilesOf } = await badgeOf();
  const src = strip(await text("defaults/mods/browser-profiles/main.js"));
  const { rows, NAME_MAX } = new Function("View", "profilesOf", src + "; return { rows, NAME_MAX };")(class {}, profilesOf);
  const state = { on: true, list: [{ id: "A", name: "Work" }, { id: "B", name: "House" }, { id: 3 }, null] };
  expect(rows(state, null).map((r: any) => [r.id, r.name, r.personal, r.on])).toEqual([["person", "Personal", true, true], ["A", "Work", false, false], ["B", "House", false, false]]);
  expect(rows(state, "B").filter((r: any) => r.on).map((r: any) => r.name)).toEqual(["House"]);
  expect(rows(undefined, undefined).map((r: any) => r.name)).toEqual(["Personal"]);
  expect(await text("src/browser/profiles.rs")).toContain(`pub const NAME_MAX: usize = ${NAME_MAX};`);
});

test("the menu runs only the profile commands, on its own page", async () => {
  const src = await text("defaults/mods/browser-profiles/main.js");
  const commands = [...src.matchAll(/"((?:browser|app)\.[a-z_]+)"/g)].map((m) => m[1]);
  expect([...new Set(commands)].sort()).toEqual(["app.settings", "browser.new_profile", "browser.profiles", "browser.switch_profile"]);
  expect(src).toContain("{ browser: p.browser, ...args }");
});

test("each pick, Shift+Enter and Add runs its own command on the menu's page", async () => {
  const { profilesOf } = await badgeOf();
  const src = strip(await text("defaults/mods/browser-profiles/main.js"));
  const ran: any[] = [];
  let closed = 0;
  let page: any = { browser: "b1", profile_id: "A" };
  const state = { on: true, list: [{ id: "A", name: "Work" }, { id: "B", name: "House" }] };
  const field = { v: "", on() {}, value() { return this.v; }, set_value(v: string) { this.v = v; }, focus() {} };
  const Menu = new Function("View", "profilesOf", "InputState", "browsers", "closeOverlay", "props", "run", "shared", src + "; return ProfileMenu;")(
    class {}, profilesOf, { new: () => field }, () => [page].filter(Boolean), () => closed++, () => ({ browser: "b1", overlay: "o1" }), (...a: any[]) => ran.push(a), () => state);
  const cx: any = { focus_handle: () => ({ focus() {} }), stop_propagation() {}, notify() {}, timer: { after: (_: number, f: () => void) => f() } };
  const menu = new Menu();
  menu.init({}, cx);
  const press = (...keys: string[]) => { for (const k of keys) menu.key({ key: k.replace("shift-", ""), modifiers: { shift: k.startsWith("shift-") } }, cx); };
  const last = () => ran.pop();

  press("enter");
  expect(last()).toEqual(["browser.switch_profile", { browser: "b1", profile: "person" }]);
  press("down", "enter"); // the page's own profile: only closes
  expect([ran.length, closed]).toEqual([0, 2]);
  press("shift-enter");
  expect(last()).toEqual(["browser.switch_profile", { browser: "b1", profile: "A", beside: true }]);
  press("down", "enter");
  expect(last()).toEqual(["browser.switch_profile", { browser: "b1", profile: "B" }]);
  press("down", "down", "enter");
  expect(last()).toEqual(["app.settings", { section: "browser" }]);
  press("up", "enter");
  expect([menu.adding, ran.length]).toEqual([true, 0]);
  menu.add(); // no name yet
  field.v = " house ";
  expect(menu.known()?.name).toBe("House");
  field.v = "person";
  expect(menu.known()?.name).toBe("Personal");
  field.v = "Client Alpha Production West"; // cut, it would be another profile's name
  menu.add();
  expect(ran).toEqual([]);
  field.v = " Travel ";
  expect(menu.known()).toBeUndefined();
  menu.add();
  expect(ran).toEqual([["browser.new_profile", { browser: "b1", name: "Travel" }]]);
  press("escape");
  expect(menu.adding).toBe(false);
});

test("an Undo toast runs its action from the button, and a click beside it only closes it", async () => {
  const src = await text("defaults/mods/astrolabe-toast/main.js");
  expect(src).toContain(".on_click(verb ? () => closeOverlay(p.overlay) : go)");
  const button = src.slice(src.indexOf('.id("toast-verb").flex_none().px(12)'));
  expect(button.slice(0, 500)).toContain(".on_click((_e, cx) => { cx.stop_propagation(); go(); })");
  expect(src.indexOf("if (p.kind) return this.quiet")).toBeLessThan(src.indexOf("const verb = "));
});
