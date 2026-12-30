// FORK(browser-profiles): the profile menu and the letter that stands for a profile.
import { expect, test } from "bun:test";
import { readFile } from "node:fs/promises";

const text = (path: string) => readFile(new URL(`../../${path}`, import.meta.url), "utf8");
const strip = (src: string) => src.replace(/^import [^;]*;[^\n]*\n/gm, "").replace(/export default class (\w+)/, "class $1").replace(/^export /gm, "");
const badgeOf = async () => new Function("div", "TEXT", "RADIUS", strip(await text("defaults/shared/badge.js")) + "; return { profilesOf, letter };")(() => null, {}, {});

test("the browser bar, page tabs and menu share defaults/shared/badge.js", async () => {
  expect((await text("defaults/shared/badge.js")).length).toBeGreaterThan(0);
  for (const p of ["defaults/mods/browser-prototype/badge.js", "defaults/mods/browser-profiles/badge.js", "defaults/mods/sheet-pane/badge.js"]) {
    expect(await text(p).catch(() => null)).toBeNull();
  }
});

test("the header's page tabs and browser-prototype share defaults/shared/strip.js", async () => {
  expect((await text("defaults/shared/strip.js")).length).toBeGreaterThan(0);
  expect(await text("defaults/mods/sheet-pane/browser.js")).toContain('from "astrolabe/strip.js"');
  expect(await text("defaults/mods/browser-prototype/main.js")).toContain('from "astrolabe/strip.js"');
});

test("a page tab names its profile, and Personal's says nothing", async () => {
  const src = await text("defaults/shared/strip.js");
  const { tip, profileName } = new Function("shared", "profilesOf", strip(src) + "; return { tip, profileName };")(
    () => ({ on: true, list: [{ id: "A", name: "Work" }] }), (await badgeOf()).profilesOf);
  const page = (profile_id: string | null) => ({ browser: "b1", title: "Shop", url: "https://a.test", profile_id });
  expect(["A", "B", null].map((id) => profileName(page(id)))).toEqual(["Work", "Removed profile", null]);
  expect(tip(page("A"))).toBe("Shop\nhttps://a.test\nProfile: Work");
  expect(tip(page(null))).toBe("Shop\nhttps://a.test");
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

test("Settings names a profile's data, and refuses a name that is taken or too long", async () => {
  for (const f of ["badge.js", "tokens.js"]) {
    expect(await text(`defaults/frame/settings/${f}`).catch(() => null), f).toBeNull();
  }
  expect(await text("defaults/frame/settings/fork-profiles.js")).toContain('from "astrolabe/badge.js"');
  const src = await text("defaults/frame/settings/fork-profiles.js");
  const { about, nameProblem, NAME_MAX } = new Function(strip(src) + "; return { about, nameProblem, NAME_MAX };")();
  expect(await text("src/browser/profiles.rs")).toContain(`pub const NAME_MAX: usize = ${NAME_MAX};`);
  expect([{ sites: 0 }, { sites: 1 }, { sites: 9 }, { sites: 9, busy: true }, undefined].map((d) => about(d, false)))
    .toEqual(["Nothing saved yet", "Saved data for 1 site", "Saved data for 9 sites", "Signing out…", " "]);
  const list = [{ id: "A", name: "Work" }, { id: "B", name: "House" }];
  expect(["Job", "WORK ", ""].map((n) => nameProblem(n, "A", list))).toEqual([undefined, undefined, undefined]);
  for (const bad of ["house", "Personal", "agent", "x".repeat(NAME_MAX + 1)]) expect(nameProblem(bad, "A", list), bad).toBeTruthy();
});

test("Settings signs out or deletes only from the row's second button", async () => {
  const src = await text("defaults/frame/settings/fork-profiles.js");
  const ran: any[] = [];
  const buttons: Record<string, any> = {};
  const el: any = new Proxy(() => el, { get: (_t, k) => (k === "when" ? (c: any, f: any) => (c ? f(el) : el) : () => el) });
  const page = new Function("div", "v_flex", "h_flex", "InputState", "Input", "run", "shared", "badge", "profilesOf", strip(src) + "; return profilesPage;")(
    el, el, el, { new: () => ({ on() {} }) }, { new: () => el }, (...a: any[]) => ran.push(a), () => undefined, () => el, () => ({ on: true, list: [] }));
  const cx = { notify() {} };
  const self = { ...page, handle: { focus() {} }, button: (_t: any, id: string, _l: string, click: any) => { buttons[id] = click; return el; } };
  self.initProfiles();
  const draw = (p: any, data = {}) => { for (const k of Object.keys(buttons)) delete buttons[k]; self.profileRow({}, p, data, [p]); return Object.keys(buttons).map((k) => k.split("-")[2]); };
  const work = { id: "A", name: "Work" };

  expect(draw({ id: "person", name: "Personal" })).toEqual(["out"]);
  expect(draw(work, { busy: true })).toEqual(["rename", "out", "delete"]);
  expect(buttons["st-prof-out-A"]).toBeNull(); // locked while it signs out
  draw(work);
  buttons["st-prof-delete-A"]({}, cx);
  expect([ran.length, draw(work)]).toEqual([0, ["sure", "keep"]]);
  buttons["st-prof-keep-A"]({}, cx);
  expect([ran.length, draw(work)]).toEqual([0, ["rename", "out", "delete"]]);
  buttons["st-prof-delete-A"]({}, cx);
  draw(work);
  buttons["st-prof-sure-A"]({}, cx); // the second half of a double click
  expect(ran).toEqual([]);
  self.profileAsk.at = 0;
  buttons["st-prof-sure-A"]({}, cx);
  expect(ran.pop()).toEqual(["browser.delete_profile", { profile: "A" }]);
  draw(work);
  buttons["st-prof-out-A"]({}, cx);
  self.profileAsk.at = 0;
  draw(work);
  buttons["st-prof-sure-A"]({}, cx);
  expect(ran.splice(0)).toEqual([["browser.sign_out_profile", { profile: "A" }]]);

  // Rename saves a new name once, and coming back to the section asks nothing any more.
  self.profileAsk = { id: "A", what: "rename" };
  for (const [typed, want] of [["Personal", 0], ["  ", 0], [" Job ", 1]] as const) {
    self.profileName.value = () => typed;
    self.saveProfileName(cx);
    expect(ran.length, typed).toBe(want);
  }
  expect(ran.pop()).toEqual(["browser.rename_profile", { profile: "A", name: "Job" }]);
  self.profileAsk = { id: "A", what: "delete", at: 0 };
  self.enterProfiles();
  expect([self.profileAsk, ran.pop()]).toEqual([null, ["browser.count_profile_data"]]);
});
