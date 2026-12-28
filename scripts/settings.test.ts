import { test, expect, mock } from "bun:test";

// What a click in the Settings window writes to settings.json, without a window or a core.
// settings.json as the mod sees it through readTextFile / writeTextFile.
const disk: {
  raw: string | null;
  writes: number;
  fail?: string;
  readFail?: string;
  race?: string;
  beforeWrite?: () => Promise<void>;
  toasts: any[];
} = { raw: null, writes: 0, toasts: [] };

function resetDisk(raw: string | null, { fail, readFail, race }: Pick<typeof disk, "fail" | "readFail" | "race"> = {}) {
  Object.assign(disk, { raw, writes: 0, fail, readFail, race, beforeWrite: undefined, toasts: [] });
  shown.name = "example";
}

function delayNextWrite() {
  let signalStarted!: () => void;
  let release!: () => void;
  const started = new Promise<void>((resolve) => { signalStarted = resolve; });
  const released = new Promise<void>((resolve) => { release = resolve; });
  disk.beforeWrite = () => {
    disk.beforeWrite = undefined;
    signalStarted();
    return released;
  };
  return { started, release };
}
const shown = {
  name: "example",
  options: {
    zebra: { kind: "switch", label: "Zebra", default: false },
    apple: { kind: "switch", label: "Apple", default: true },
    mode: { kind: "choice", label: "Sidebar button", default: "rail", choices: [
      { value: "rail", label: "Rail" }, { value: "hide", label: "Hide" },
    ] },
  },
};
const element: any = new Proxy({}, {
  get: () => () => element,
});
type Rendered = {
  items: (Rendered | string)[];
  id?: string;
  click?: (event: unknown, cx: unknown) => void;
};

function recordElement() {
  const node: Rendered = { items: [] };
  const proxy: any = new Proxy(node, {
    get(target, method) {
      if (method in target || method === "id" || method === "click") {
        if (method === "id" && !target.id) return (id: string) => { target.id = id; return proxy; };
        return Reflect.get(target, method);
      }
      if (method === "child") return (item: Rendered | string) => { node.items.push(item); return proxy; };
      if (method === "children") return (items: Rendered[]) => { node.items.push(...items); return proxy; };
      if (method === "when") return (yes: boolean, build: (el: Rendered) => void) => { if (yes) build(proxy); return proxy; };
      if (method === "on_click") return (action: Rendered["click"]) => { node.click = action; return proxy; };
      return () => proxy;
    },
  });
  return proxy;
}

function* renderedItems(node: Rendered | string): Iterable<Rendered | string> {
  yield node;
  if (typeof node !== "string") for (const child of node.items) yield* renderedItems(child);
}

function control(tree: Rendered | string, id: string) {
  return Array.from(renderedItems(tree)).find((item): item is Rendered => typeof item !== "string" && item.id === id);
}

function activeLayout(tree: Rendered, name: string) {
  const tile = `st-l-${name}`;
  const section = tree.items.find((item) => control(item, tile));
  expect(section).toBeDefined();
  return section!;
}

let record = false;
// FORK(custom-look): what fork-colors.js reads and writes.
let themeList: unknown[] = [];
let themesInUse: Record<string, string> = {};
const themeFiles = new Map<string, string>();
let platform = "linux";
let picked: string[] | null = null; // what the system's file picker gives
let herdEnabled = true;
const overlayChanges: unknown[][] = [];
let wslList: { code: number; stdout: string; stderr: string } | Error;
const commands: string[] = [];
let otherLayouts: Record<string, { title?: string }> = {};
const makeElement = () => record ? recordElement() : element;
let unavailable: Record<string, unknown> = {};
let herdHc: ((args: string[]) => Promise<{ code: number; stdout: string; stderr: string }>) | undefined;
mock.module("gpui-kit", () => ({ View: class {}, div: makeElement, svg: makeElement, image: makeElement, PathBuilder: {}, Background: {},
  uniform_list: makeElement, // FORK(font-picker): the font list in pages/look.js
}));
mock.module("gpui-base", () => ({
  h_flex: makeElement, v_flex: makeElement, TextView: {}, Popup: { new: (_id: string, trigger: any) => makeElement().child(trigger) }, // FORK(custom-look): the trigger
  Scrollbar: { new: makeElement, vertical: makeElement },
  ScrollHandle: { new: () => ({ release() {} }) }, InputState: { new: makeElement }, Input: { new: makeElement },
  v_virtual_list: makeElement, VirtualListScrollHandle: { new: () => ({ scroll_to_item() {}, release() {} }) }, // FORK(font-picker)
}));
mock.module("herdr", () => ({
  theme: () => ({ background: "#17191d", foreground: "#eeeeef", border: "#ffffff18", blocked: "#f0705f" }), themes: () => themeList, fonts: () => [], settings: () => ({ zoom: 1, ...themesInUse }),
  monoFonts: async () => [], // FORK(font-picker)
  addFont: () => [], pickFiles: async () => picked, pickFolder: async () => picked?.[0] ?? null, // FORK(custom-look)
  telemetry: () => ({}), playSound: () => {}, props: () => ({ overlay: "settings" }),
  closeOverlay: (id: string) => overlayChanges.push(["close", id]),
  openOverlay: (spec: unknown) => overlayChanges.push(["open", spec]),
  nextCommand: () => new Promise(() => {}),
  window: () => ({ platform }),
  updates: () => ({ app: {}, core: { version: "0.1.22" } }),
  hc: async (args: string[]) => herdHc ? herdHc(args) : ({ code: 0, stdout: '{"machines":[]}', stderr: "" }),
  exec: async () => {
    if (wslList instanceof Error) throw wslList;
    return wslList;
  },
  layout: () => otherLayouts[shown.name] ?? shown,
  layouts: () => ["example", ...Object.keys(otherLayouts)],
  run: (cmd: string, args: { name: string }) => {
    commands.push(cmd);
    if (cmd === "layout.switch") shown.name = args.name;
    if (cmd === "app.theme") themesInUse = { theme: args.name, theme_dark: args.name }; // FORK(custom-look)
  },
  layoutOptions: () => ({}),
  unavailableLayoutOptions: () => unavailable,
  shared: (key: string) => key === "herd.enabled" ? herdEnabled : shown.name,
  home: () => "/home", appHome: () => "/home", setShared: () => {},
  notify: (n: any) => { disk.toasts.push(n); },
  readTextFile: async (path: string) => {
    if (path.includes("/themes/")) return themeFiles.get(path) ?? null; // FORK(custom-look)
    if (disk.readFail) throw new Error(disk.readFail);
    return disk.raw;
  },
  writeTextFile: async (path: string, text: string, expected: string | null) => {
    if (path.includes("/themes/")) { // FORK(custom-look)
      if (expected !== (themeFiles.get(path) ?? null)) throw new Error("changed since read");
      themeFiles.set(path, text);
      return;
    }
    disk.writes++;
    if (disk.beforeWrite) await disk.beforeWrite();
    if (disk.fail) throw new Error(disk.fail);
    if (disk.race !== undefined) {
      disk.raw = disk.race;
      disk.race = undefined;
    }
    if (expected !== disk.raw) throw new Error("changed since read");
    disk.raw = text;
  },
}));
const { default: Settings } = await import("../defaults/frame/settings/main.js");
const { palette } = await import("../defaults/frame/settings/ui.js");
const { surfaces } = await import("../defaults/mods/machine-add/main.js");

function contrastRatio(a: string, b: string) {
  const luminance = (hex: string) => [0.2126, 0.7152, 0.0722].reduce((sum, weight, i) => {
    const offset = 1 + i * 2;
    const channel = parseInt(hex.slice(offset, offset + 2), 16) / 255;
    return sum + weight * (channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4);
  }, 0);
  const [dark, light] = [luminance(a), luminance(b)].sort((x, y) => x - y);
  return (light + 0.05) / (dark + 0.05);
}

const win98 = (await Bun.file(new URL("../defaults/themes/win98.json", import.meta.url)).json()).colors;
test.each([
  ["Graphite", { background: "#17191d", popover: "#25272b", foreground: "#eeeeef", muted: "#98999b", border: "#ffffff18", blocked: "#f0705f" }],
  ["Paper", { background: "#ffffff", popover: "#ffffff", foreground: "#1b1b1e", muted: "#69696b", border: "#00000017", blocked: "#c93c2c" }],
  ["Win98", win98],
])("%s keeps Settings and Add a machine readable", (name, theme) => {
  const settingsColors = palette(theme);
  const addColors = surfaces(theme);
  for (const colors of [settingsColors, addColors]) {
    for (const surface of [colors.canvas, colors.card]) {
      for (const text of [colors.foreground, colors.muted, colors.dim, colors.danger]) {
        expect(contrastRatio(text, surface)).toBeGreaterThanOrEqual(4.5);
      }
    }
  }
  expect(settingsColors).toMatchObject(addColors);
  if (name === "Win98") {
    expect(settingsColors.card).toBe(theme.popover);
    expect(settingsColors.canvas).not.toBe(settingsColors.card);
  }
});

function settled(invoke: (cx: unknown) => void) {
  return new Promise<void>((done) => {
    invoke({ spawn: (task: (cx: unknown) => Promise<void>) => task({ notify: done }) });
  });
}

async function change(raw: string | null, edit: (q: Record<string, any>) => void, fail?: string, readFail?: string) {
  resetDisk(raw, { fail, readFail });
  const view = new Settings();
  await settled((cx) => view.change(edit, cx));
  return { view, toasts: disk.toasts };
}

test("unavailable positions keep their row, explain why, and cannot be clicked", () => {
  record = true;
  unavailable = {
    zebra: { blocked: { off: ["usage"] }, active: "on" },
    mode: { blocked: { hide: ["panel"] }, active: "rail" },
  };
  try {
    const view = new Settings();
    const tree = view.layoutOptionRows({});
    const strings = [...renderedItems(tree)].filter((item) => typeof item === "string");
    expect(strings).toContain("Zebra");
    expect(strings).toContain("Requires mod: usage.");
    expect(strings).toContain("Requires mod: panel.");
    expect(control(tree, "st-opt-zebra-0")).toBeDefined();
    expect(control(tree, "st-opt-zebra-0")?.click).toBeUndefined();
    expect(control(tree, "st-opt-zebra-1")?.click).toBeFunction();
    expect(control(tree, "st-opt-mode-0")?.click).toBeFunction();
    expect(control(tree, "st-opt-mode-1")?.click).toBeUndefined();
  } finally {
    record = false;
    unavailable = {};
  }
});

test("a change writes settings.json, keeping what else it holds", async () => {
  const { view, toasts } = await change('{"font_size": 15}', (q) => { q.wsl = "Ubuntu"; });
  expect(JSON.parse(disk.raw!)).toEqual({ font_size: 15, wsl: "Ubuntu" });
  expect(view.person).toEqual({ font_size: 15, wsl: "Ubuntu" });
  expect(toasts).toEqual([]);
});

type Choice = (value: string, cx: unknown) => void;

function captureChoice(view: InstanceType<typeof Settings>, render: () => void) {
  let choose!: Choice;
  view.layoutOptionPicker = (_t: unknown, _id: string, _options: unknown, _selected: unknown, action: Choice) => {
    choose = action;
    return element;
  };
  render();
  return (value: string) => settled((cx) => choose(value, cx));
}

async function clickFirstOption(raw: string, race?: string, clicks = 1) {
  resetDisk(raw, { race });
  const view = new Settings();
  const labels: string[] = [];
  const actions: ((event: unknown, cx: unknown) => void)[] = [];
  view.row = (_t: unknown, label: string) => { labels.push(label); return element; };
  view.toggle = (_t: unknown, _id: string, _on: boolean, action: (event: unknown, cx: unknown) => void) => {
    actions.push(action);
    return element;
  };
  captureChoice(view, () => view.layoutOptionRows({}));
  expect(labels).toEqual(["Zebra", "Apple", "Sidebar button"]);
  await Promise.all(Array.from({ length: clicks }, () => settled((cx) => actions[0](null, cx))));
  return view;
}

function layoutChoice(view: InstanceType<typeof Settings>) {
  view.row = () => element;
  view.toggle = () => element;
  return captureChoice(view, () => view.layoutOptionRows({}));
}

test("the Layout card follows a pick and brings its options with it", () => {
  resetDisk(null);
  otherLayouts = Object.fromEntries(Array.from({ length: 11 }, (_, i) => [
    `other-${i}`, { title: `Other ${i}` },
  ]));
  record = true;
  try {
    const view = new Settings();
    view.previews = {};
    view.layoutTitles = Object.fromEntries(Object.entries(otherLayouts).map(([name, { title }]) => [name, title]));
    const cx = { spawn() {}, notify() {} };
    const first = view.layoutPicker({}, cx);
    const firstActive = activeLayout(first, "example");
    expect(Array.from(renderedItems(firstActive))).toContain("Zebra");
    expect(control(firstActive, "st-opt-zebra")).toBeDefined();
    expect(control(firstActive, "st-l-other-0")).toBeUndefined();
    expect(Array.from(renderedItems(first))).toContain("11");
    const next = control(first, "st-l-other-0");
    expect(next).toBeDefined();
    next!.click!(null, cx);

    const second = view.layoutPicker({}, cx);
    const active = activeLayout(second, "other-0");
    expect(Array.from(renderedItems(active))).toContain("Other 0");
    expect(Array.from(renderedItems(active))).toContain("This layout has no options.");
    expect(control(second, "st-opt-zebra")).toBeUndefined();
    expect(control(active, "st-l-example")).toBeUndefined();
    expect(Array.from(renderedItems(second))).toContain("11");

    otherLayouts = { "other-0": otherLayouts["other-0"], "other-1": otherLayouts["other-1"] };
    const third = Array.from(renderedItems(view.layoutPicker({}, cx)));
    expect(third).toContain("2");
  } finally {
    record = false;
    otherLayouts = {};
  }
});

test("an option click can save when settings.json is empty", async () => {
  resetDisk("");
  await layoutChoice(new Settings())("hide");
  expect(JSON.parse(disk.raw!)).toEqual({ layouts: { example: { mode: "hide" } } });
  expect(disk.toasts).toEqual([]);
});

test("overlapping clicks keep the layout each control was rendered for", async () => {
  resetDisk('{"layouts":{"example":{"mode":"rail"},"other":{"mode":"hide"}},"keep":1}');
  const view = new Settings();
  const example = layoutChoice(view);
  const write = delayNextWrite();
  const pending = example("hide");
  await write.started;
  shown.name = "other";
  const other = layoutChoice(view);
  const second = other("rail");
  write.release();
  await Promise.all([pending, second]);
  expect(JSON.parse(disk.raw!)).toEqual({ layouts: { example: { mode: "hide" }, other: { mode: "rail" } }, keep: 1 });
  expect(disk.toasts).toEqual([]);
});

test("an option click retries a conflict and preserves unrelated choices", async () => {
  const raw = '{"layouts":{"example":{"retired":"keep"},"other":{"mode":"full"}},"outside":1}';
  const raced = '{"layouts":{"example":{"retired":"keep"},"other":{"mode":"full"}},"outside":2}';
  await clickFirstOption(raw, raced);
  expect(disk.writes).toBe(2);
  expect(JSON.parse(disk.raw!)).toEqual({
    layouts: { example: { retired: "keep", zebra: true }, other: { mode: "full" } },
    outside: 2,
  });
  expect(disk.toasts).toEqual([]);
});

test("two switch clicks before reload flip the latest saved value twice", async () => {
  await clickFirstOption('{"layouts":{"example":{"zebra":"retired","keep":1}}}', undefined, 2);
  expect(JSON.parse(disk.raw!)).toEqual({ layouts: { example: { zebra: false, keep: 1 } } });
  expect(disk.writes).toBeGreaterThanOrEqual(2);
  expect(disk.toasts).toEqual([]);
});

test("an option click leaves malformed settings maps alone", async () => {
  for (const raw of ['{"layouts":[]}', '{"layouts":{"example":[]}}']) {
    const view = await clickFirstOption(raw);
    expect(disk.raw).toBe(raw);
    expect(disk.writes).toBe(0);
    expect(view.settingsErrors["layout:example:zebra"]).toContain("must be an object");
  }
});

test("a broken settings.json is never written over, and says so", async () => {
  for (const raw of ['{"font_size": 15, "theme": "x",}', "null", "[]", "42", "{broken"]) {
    const { toasts } = await change(raw, (q) => { q.wsl = "Ubuntu"; });
    expect(disk.writes).toBe(0);
    expect(toasts).toEqual([{ title: "settings.json has errors: fix it first", level: "error" }]);
  }
});

test("a write that keeps failing is reported, not dropped", async () => {
  const { view, toasts } = await change("{}", (q) => { q.wsl = "Ubuntu"; }, "disk full");
  expect(disk.writes).toBe(3);
  expect(toasts).toEqual([{ title: "Not saved to settings.json", body: "disk full", level: "error" }]);
  expect(view.person?.wsl).toBeUndefined();
});

test("a settings.json that can't be read, or an edit that throws, says why", async () => {
  const unread = await change("{}", (q) => { q.wsl = "Ubuntu"; }, undefined, "permission denied");
  expect(disk.writes).toBe(0);
  expect(unread.toasts).toEqual([{ title: "Cannot read settings.json", body: "permission denied", level: "error" }]);

  const thrown = await change("{}", () => { throw new Error("no such section"); });
  expect(disk.writes).toBe(0);
  expect(thrown.toasts).toEqual([{ title: "Cannot read settings.json", body: "no such section", level: "error" }]);
});

test("Settings surfaces distro list failures and recovers without losing the selected distro", async () => {
  const view = new Settings();
  view.person = { wsl: "Ubuntu" };
  view.wslDistros = [];
  platform = "windows";
  try {
    wslList = new Error("wsl.exe unavailable");
    await view.loadWsl();
    expect(view.wslListError).toContain("Couldn't list WSL distros: Error: wsl.exe unavailable");
    expect(view.person.wsl).toBe("Ubuntu");
    wslList = { code: 1, stdout: "", stderr: "WSL is starting" };
    await view.loadWsl();
    expect(view.wslListError).toContain("WSL is starting");
    wslList = { code: 0, stdout: "Ubuntu\r\n日本語\r\nubuntu\r\ndocker-desktop\r\n", stderr: "" };
    await view.loadWsl();
    expect(view.wslListError).toBeNull();
    expect(view.wslDistros).toEqual(["Ubuntu", "日本語"]);
  } finally {
    platform = "linux";
  }
});

test("Settings WSL Restart runs app.restart without requesting an update", () => {
  const view = new Settings();
  view.person = { wsl: "Ubuntu" };
  view.wslDistros = ["Ubuntu"];
  view.machineList = [];
  commands.length = 0;
  record = true;
  platform = "windows";
  try {
    const restart = control(view.machines({}), "st-wsl-restart");
    expect(restart?.click).toBeFunction();
    restart!.click!(null, {});
    expect(commands).toEqual(["app.restart"]);
  } finally {
    record = false;
    platform = "linux";
  }
});

test("Settings saves the chosen distro at once and keeps what else settings.json holds", async () => {
  resetDisk('{"font":"Geist","core":"/home/Name With Space/hc"}');
  const view = new Settings();
  view.handle = { focus() {} };
  await view.load();
  await settled((cx) => view.selectWsl("Ubuntu", cx));
  const expected = { font: "Geist", core: "/home/Name With Space/hc", wsl: "Ubuntu" };
  expect(view.person).toEqual(expected);
  expect(JSON.parse(disk.raw!)).toEqual(expected);
});

test("Settings saves Windows as no distro", async () => {
  resetDisk('{"font":"Geist","wsl":"Ubuntu"}');
  const view = new Settings();
  view.handle = { focus() {} };
  await view.load();
  await settled((cx) => view.selectWsl(null, cx));
  expect(view.person).toEqual({ font: "Geist" });
  expect(JSON.parse(disk.raw!)).toEqual({ font: "Geist" });
});

test("Your herd keeps the paused cloud link and gates setup and invites by core state", () => {
  const view = new Settings();
  const t = { dim: "#aaa", working: "#aa0", border: "#333", background: "#111" };
  record = true;
  try {
    view.herd = { joined: true, admin: true, relay_state: "cut", sync_state: "connected" };
    let tree = view.herdStatus(t);
    expect(Array.from(renderedItems(tree))).toContain("Relay access paused");
    expect(control(tree, "st-herd-cloud")?.click).toBeDefined();
    expect(control(view.machineHeaderAction(t), "st-herd-invite")?.click).toBeDefined();

    view.herd = { joined: true, admin: false, mode: "hosted", sync_state: "connected" };
    tree = view.herdStatus(t);
    expect(control(view.machineHeaderAction(t), "st-herd-invite")?.click).toBeDefined();
    expect(Array.from(renderedItems(tree))).toContain("Limited access · only herd admins can invite devices and manage access.");

    view.herd.admin = true;
    expect(control(view.machineHeaderAction(t), "st-herd-invite")?.click).toBeDefined();
    view.herd = { joined: false };
    expect(control(view.machineHeaderAction(t), "st-herd-setup")?.click).toBeDefined();
  } finally { record = false; }
});

test("limited and last-admin devices cannot change the admin toggle", () => {
  const view = new Settings();
  const desktop = { key: "desktop", name: "Desktop", inbound: "everyone", outbound: "everyone", admin: true };
  const phone = { key: "phone", name: "Phone", inbound: "nobody", outbound: "desktop", expires_at: 4_000_000_000, admin: false };
  const t = { muted: "#ccc", blocked: "#f00", border: "#333", background: "#111" };
  view.herd = { admin: true, members: [desktop, phone] };
  record = true;
  try {
    const limited = view.deviceDetail(t, phone);
    expect(control(limited, "st-device-admin")?.click).toBeUndefined();
    expect(control(limited, "st-device-scope-desktop")?.click).toBeDefined();
    expect(control(limited, "st-device-extend")?.click).toBeDefined();
    expect(control(view.deviceDetail(t, desktop), "st-device-admin")?.click).toBeUndefined();

    phone.outbound = "everyone";
    phone.expires_at = 0;
    const calls: string[][] = [];
    view.herdAction = (args: string[]) => calls.push(args);
    control(view.deviceDetail(t, phone), "st-device-admin")?.click?.(null, null);
    expect(calls).toEqual([["machine", "access", "phone", "--admin", "on"]]);

    view.herd.admin = false;
    const readOnly = view.deviceDetail(t, phone);
    expect(control(readOnly, "st-device-admin")?.click).toBeUndefined();
    expect(control(readOnly, "st-herd-danger")).toBeUndefined();
  } finally { record = false; }
});

test("Your herd keeps SSH add available when it cannot offer setup or invites", () => {
  const view = new Settings();
  view.person = {};
  view.machineList = [];
  const tabs: string[] = [];
  view.openMachineAdd = (tab: string) => tabs.push(tab);
  const t = { working: "#aa0", border: "#333", background: "#111" };
  record = true;
  try {
    for (const status of [
      undefined,
      { error: { kind: "usage" } },
      { joined: true, admin: false, sync_state: "connected" },
      { joined: true, admin: true, sync_state: "offline" },
      { joined: true, admin: true, sync_state: "connected", relay_state: "cut" },
      { joined: true, admin: true, sync_state: "removed" },
      { joined: true, admin: true, sync_state: "connected", equivocated: true },
    ]) {
      view.herd = status;
      const tree = view.machines(t);
      expect(control(tree, "st-herd-setup")).toBeUndefined();
      expect(control(tree, "st-m-add-ssh")).toBeUndefined();
      const headerBtn = view.machineHeaderAction(t);
      expect(headerBtn).toBeDefined();
      headerBtn!.click!(null, {});
    }
    expect(tabs).toEqual(Array(7).fill("ssh"));

    for (const status of [{ joined: false }, { joined: true, admin: true, sync_state: "connected" }]) {
      view.herd = status;
      expect(control(view.machines(t), "st-m-add-ssh")).toBeUndefined();
    }
  } finally { record = false; }
});

test("legacy SSH remove stays compatible and switching requires a confirmed herd member", async () => {
  const view = new Settings();
  const t = { muted: "#ccc", accent: "#abc", border: "#333", background: "#111" };
  const machine = { name: "lab", target: "user@lab", state: "connected", shadows_network: "lab-peer" };
  const member = { name: "lab-peer", key: "peer" };
  view.machineBusy = {};
  view.machineResults = {};
  view.handle = { focus() {} };
  view.loadMachines = async () => {};
  let task: Promise<void> | undefined;
  const cx = { notify() {}, spawn(run: (cx: any) => Promise<void>) { task = run(cx); } };
  const calls: string[][] = [];
  herdHc = async (args) => { calls.push(args); return { code: 0, stdout: "{}", stderr: "" }; };
  record = true;
  try {
    view.herd = { joined: false };
    expect(control(view.machineRow(t, machine), "st-switch-lab")).toBeUndefined();
    view.machineAction("lab", "rm", cx);
    await task;
    expect(calls).toEqual([["machine", "rm", "lab"]]);

    view.herd = { admin: true, joined: true, members: [member] };
    const shadowed = view.machineRow(t, machine);
    expect(control(shadowed, "st-m-rm-lab")).toBeUndefined();
    control(shadowed, "st-switch-lab")?.click?.(null, cx);
    await task;
    expect(calls.at(-1)).toEqual(["--json", "machine", "rm", "--ssh", "lab"]);
  } finally { record = false; herdHc = undefined; }
});

test("Escape dismisses the picker, confirm strip, and device page before closing Settings", () => {
  const view = new Settings();
  const cx = { notify() {} };
  view.handle = { focus() {} };
  view.stack = [{ key: "desktop", name: "Desktop" }];
  view.picking = "wsl";
  view.herdConfirm = "danger:machine:rm:desktop";
  overlayChanges.length = 0;

  view.dismiss(cx);
  expect(view.picking).toBeNull();
  expect(view.herdConfirm).toBeTruthy();
  expect(view.stack).toHaveLength(1);
  view.dismiss(cx);
  expect(view.herdConfirm).toBeNull();
  expect(view.stack).toHaveLength(1);
  view.dismiss(cx);
  expect(view.stack).toHaveLength(0);
  expect(overlayChanges).toEqual([]);
  view.dismiss(cx);
  expect(overlayChanges).toEqual([["close", "settings"]]);
});

test("leaving the herd requires a separate confirmation control", () => {
  const view = new Settings();
  const cx = { notify() {} };
  const actions: string[][] = [];
  const args = ["network", "leave"];
  view.herdAction = (args: string[]) => actions.push(args);
  const render = () => view.herdDanger({ blocked: "#f00" }, "Leave this herd", "Requires a new invite.", args);
  record = true;
  try {
    const first = render();
    expect(control(first, "st-herd-confirm-confirm")).toBeUndefined();
    const trigger = control(first, "st-herd-danger")!.click!;
    trigger(null, cx);
    trigger(null, cx);
    const armed = render();
    expect(control(armed, "st-herd-danger")).toBeUndefined();
    expect(actions).toEqual([]);
    const confirm = control(armed, "st-herd-confirm-confirm")!.click!;
    control(armed, "st-herd-confirm-cancel")!.click!(null, cx);
    confirm(null, cx);
    expect(actions).toEqual([]);
    trigger(null, cx);
    control(render(), "st-herd-confirm-confirm")!.click!(null, cx);
    expect(actions).toEqual([args]);
  } finally { record = false; }
});

test("broken settings.json shows a warning with the current section", async () => {
  const view = new Settings();
  const previous = globalThis.window;
  Object.assign(globalThis, { window: { viewport_size: () => ({ width: 1280, height: 820 }) } });
  view.stack = [];
  view.section = "alerts";
  view.handle = { focus() {} };
  const cx = { notify() {} };
  record = true;
  try {
    resetDisk("{broken");
    await view.load();
    expect([...renderedItems(view.render(cx))]).toContain("settings.json has errors. Check settings.error before making changes.");
    resetDisk('{"sounds":{"enabled":false}}');
    await view.load();
    expect([...renderedItems(view.render(cx))]).not.toContain("settings.json has errors. Check settings.error before making changes.");
  } finally {
    record = false;
    Object.assign(globalThis, { window: previous });
  }
});

test("Add a machine closes Settings before opening the settings hand-off", () => {
  const view = new Settings();
  const previous = globalThis.window;
  Object.assign(globalThis, { window: { viewport_size: () => ({ width: 1280, height: 820 }) } });
  overlayChanges.length = 0;
  try {
    view.openMachineAdd("invite", { name: "lab" });
    expect(overlayChanges).toEqual([
      ["close", "settings"],
      ["open", expect.objectContaining({
        mod: "machine-add", kind: "dialog",
        props: { from: "settings", tab: "invite", herdSsh: { name: "lab" } },
      })],
    ]);
  } finally { Object.assign(globalThis, { window: previous }); }
});

// FORK(font-picker): the terminal picker's arrow keys apply each font as they reach it.
test("font picker arrow keys apply each font live, Enter keeps it and Escape puts it back", async () => {
  const { fontKeys, fontPickerOpened } = await import("../defaults/frame/settings/fork-font-list.js");
  resetDisk('{"font":"B Mono"}');
  const view = new Settings();
  const cx = { notify() {}, stop_propagation() {}, spawn(f: (cx: unknown) => unknown) { return f(cx); } };
  await view.load();
  view.handle = { focus() {} };
  view.fontInput = { on() {} };
  view.filter = "";
  view.picking = "font";
  const rows = [null, "A Mono", "B Mono", "C Mono"];
  const key = (k: string) => fontKeys(view, "font", rows, { key: k }, cx);
  const settle = async () => { while (view.pendingSave) await view.pendingSave; };

  fontPickerOpened(view, "font", cx);
  expect(view.fontAt).toBe("B Mono");
  key("down");
  await settle();
  expect(JSON.parse(disk.raw!).font).toBe("C Mono");
  key("down"); // the last row stays
  key("up");
  key("up");
  await settle();
  expect(JSON.parse(disk.raw!).font).toBe("A Mono");
  key("down");
  key("escape"); // before the Down's save has landed
  await settle();
  expect(JSON.parse(disk.raw!).font).toBe("B Mono");
  expect(view.picking).toBeNull();

  view.picking = "font";
  fontPickerOpened(view, "font", cx);
  key("up");
  key("up");
  await settle();
  expect(JSON.parse(disk.raw!).font).toBeUndefined(); // the Default row
  key("enter");
  await settle();
  expect(view.picking).toBeNull();
  expect(JSON.parse(disk.raw!).font).toBeUndefined();
});

// FORK(custom-look): the pages written as data (fork-pages.js).
test("a fork row saves its value, leaves a default out of the file, and resets", async () => {
  const { at, put } = await import("../defaults/frame/settings/fork-rows.js");
  const person: any = { look: { title_size: 48 }, keep: 1 };
  put(person, ["look", "text_size"], 110);
  expect(person).toEqual({ look: { title_size: 48, text_size: 110 }, keep: 1 });
  expect(at(person, ["look", "text_size"])).toBe(110);
  put(person, ["look", "text_size"], undefined);
  put(person, ["look", "title_size"], undefined);
  put(person, ["layouts", "example", "zebra"], undefined);
  expect(person).toEqual({ keep: 1 });
  expect(() => put({ look: "big" }, ["look", "title_size"], 30)).toThrow("look must be an object");

  resetDisk('{"look":{"title_size":59},"font_size":15}');
  const view = new Settings();
  const { PAGES } = await import("../defaults/frame/settings/fork-pages.js");
  const row = (title: string) => PAGES.fonts().flatMap((g: any) => g.rows).find((r: any) => r.title === title);
  await settled((cx) => view.stepRow(row("Title size"), 2, cx));
  expect(JSON.parse(disk.raw!)).toEqual({ look: { title_size: 60 }, font_size: 15 });
  await settled((cx) => view.setRow(row("Title size"), null, cx));
  await settled((cx) => view.stepRow(row("Size"), -1, cx));
  expect(JSON.parse(disk.raw!)).toEqual({});
});

test("Reset this page shows once something is changed, and puts the page back in one save", async () => {
  resetDisk('{"font_size":20,"look":{"title_font":"Didot"},"copy_on_select":false}');
  record = true;
  try {
    const view = new Settings();
    await view.load();
    view.section = "tabs";
    expect(view.pageAction({})).toBeNull();
    view.section = "fonts";
    const button = view.pageAction({});
    await settled((cx) => button.click(null, cx));
    expect(JSON.parse(disk.raw!)).toEqual({ copy_on_select: false });
    expect(disk.writes).toBe(1);
    expect(view.pageAction({})).toBeNull();

    // A row over several settings resets with the page, and a rounded number still finds its choice.
    const { PAGES } = await import("../defaults/frame/settings/fork-pages.js");
    const contrast = PAGES.terminal()[0].rows[0];
    let picked: unknown;
    view.segmented = (_t: unknown, _id: string, _o: unknown, current: unknown) => { picked = current; return recordElement(); };
    view.rowControl({}, contrast, 1.600000023841858);
    expect(picked).toBe(1.6);
    const chip = { path: ["layouts", "example", "chip_web"], def: true };
    view.person = { layouts: { example: { chip_web: false } } };
    expect(view.resetPage({}, [{ rows: [{ key: "chips", parts: [chip] }] }])).not.toBeNull();
    disk.raw = JSON.stringify(view.person);
    await settled((cx) => view.resetRows([{ parts: [chip] }], cx));
    expect(JSON.parse(disk.raw!)).toEqual({});
  } finally {
    record = false;
  }
});

test("every row on the fork's pages draws, and each layout option shows on one page only", async () => {
  const { PAGES, PLACED } = await import("../defaults/frame/settings/fork-pages.js");
  const { options } = await Bun.file(new URL("../defaults/layouts/astrolabe.json", import.meta.url)).json();
  for (const key of PLACED) expect(Object.keys(options)).toContain(key);
  const real = shown.options;
  record = true;
  platform = "macos";
  try {
    shown.options = options;
    const view = new Settings();
    view.handle = { focus() {} };
    const seen: string[] = [];
    for (const [page, groups] of Object.entries(PAGES) as [string, () => any[]][]) {
      for (const row of groups().flatMap((g) => g.rows)) {
        const items = [...renderedItems(view.forkRow({}, row))];
        expect(items).toContain(row.title);
        seen.push((row.path ?? [page, row.key]).join("."));
      }
      expect(control(view[page === "browser" ? "browserGroups" : page]({}), "st-reset-page")).toBeUndefined();
    }
    expect(new Set(seen).size).toBe(seen.length);
    expect(seen).toContain("option_as_alt");
    expect(view.layoutOptionRows({})).toBeNull(); // each has a page of its own
  } finally {
    Object.assign(shown, { options: real });
    record = false;
    platform = "linux";
  }
});

// FORK(custom-look): a color picked in Settings, in the theme's file (fork-theme-file.js).
test("a picked color goes into a copy of the theme, with the colors that follow it", async () => {
  const { SWATCHES, fromHsv, isLight, recolor, shippedName, themeText, toHsv } = await import("../defaults/frame/settings/fork-theme-file.js");
  const read = (name: string) => Bun.file(new URL(`../defaults/themes/${name}.json`, import.meta.url)).json();
  const resolved = (f: any) => ({ cursor: f.cursor, background: f.background, terminal_foreground: f.foreground, ...f.colors });
  const swatch = (title: string) => SWATCHES.find((s: any) => s.title === title);
  const dark = await read("astrolabe-dark"), light = await read("astrolabe-light");
  expect(SWATCHES.filter((s: any) => s.shows(resolved(dark))).map((s: any) => s.title))
    .toEqual(["Panes", "Sidebar", "Cards", "Text", "Quiet text", "Needs you", "Project 1", "Project 2", "Project 3"]);

  const panes = recolor(dark, dark, resolved(dark), swatch("Panes"), "#101820");
  expect([panes.background, panes.colors.surface, panes.colors.chrome]).toEqual(["#101820", "#101820", dark.colors.chrome]);
  expect(recolor(panes, dark, resolved(dark), swatch("Panes"), null)).toEqual(dark);
  const text = recolor(dark, dark, resolved(dark), swatch("Text"), "#ffffff");
  expect([text.foreground, text.cursor, text.colors.foreground]).toEqual(["#ffffff", "#ffffff", "#ffffff"]);

  const needs = recolor(dark, dark, resolved(dark), swatch("Needs you"), "#203080").colors;
  expect([needs.needs, needs.needs_fill, needs.accent, needs.needs_ink]).toEqual(["#203080", "#203080", "#203080", "#ffffff"]);
  // On paper the mark is darker than the button.
  const paper = recolor(light, light, resolved(light), swatch("Needs you"), "#f0a0c0");
  expect(paper.colors.needs_fill).toBe("#f0a0c0");
  expect(paper.colors.needs).not.toBe("#f0a0c0");
  expect(paper.colors.accent).toBe(light.colors.accent);
  expect(recolor(paper, light, resolved(light), swatch("Needs you"), null)).toEqual(light);

  // A theme with no `colors` of its own comes back without any.
  const atom = await read("atom-one-dark");
  expect(atom.colors).toBeUndefined();
  expect(recolor(recolor(atom, atom, resolved(atom), swatch("Cards"), "#112233"), atom, resolved(atom), swatch("Cards"), null)).toEqual(atom);

  expect(["astrolabe-dark", "astrolabe-dark-custom", "astrolabe-dark-custom-2"].map(shippedName)).toEqual(Array(3).fill("astrolabe-dark"));
  expect([isLight(dark.background), isLight(light.background)]).toEqual([false, true]);
  for (const hex of ["#000000", "#ffffff", "#e6c778", "#8c3a49", "#2f6142", "#5a35a8"]) expect(fromHsv(toHsv(hex))).toBe(hex);
  expect(themeText({ background: "#1", terminal_foreground: "#2", ansi0: "#3" }).ansi).toHaveLength(16);
});

test("the first color makes a copy and uses it, the next one edits it, and Reset goes back", async () => {
  const path = (name: string) => `/home/themes/${name}.json`;
  const raw = await Bun.file(new URL("../defaults/themes/astrolabe-dark.json", import.meta.url)).text();
  const { colors, ...top } = JSON.parse(raw);
  themeFiles.set(path("astrolabe-dark"), raw);
  const list = (name: string) => ({ name, light: false, colors: { ...top, terminal_foreground: top.foreground, ...colors } });
  themeList = ["astrolabe-dark", "astrolabe-dark-custom", "astrolabe-dark-custom-2"].map(list);
  themesInUse = { theme: "astrolabe-dark", theme_dark: "astrolabe-dark", theme_light: "astrolabe-dark" };
  try {
    const { SWATCHES } = await import("../defaults/frame/settings/fork-theme-file.js");
    const swatch = (title: string) => SWATCHES.find((s: any) => s.title === title);
    const view = new Settings();
    view.handle = { focus() {} };
    const cx = { notify() {}, spawn: (work: any) => work(cx) };
    const copy = (name: string) => JSON.parse(themeFiles.get(path(name))!);
    const ran = commands.length;
    view.saveColor(swatch("Cards"), "#112233", cx);
    view.saveColor(swatch("Project 1"), "#445566", cx);
    await view.colorQueue;
    expect(commands.slice(ran)).toEqual(["app.theme"]);
    expect(themesInUse.theme).toBe("astrolabe-dark-custom");
    expect([copy("astrolabe-dark-custom").colors.raised, copy("astrolabe-dark-custom").colors.hue1]).toEqual(["#112233", "#445566"]);
    expect(themeFiles.get(path("astrolabe-dark"))).toBe(raw);

    // No swatch where a color wouldn't show: a layout's own colors win, and so does the other mode's theme.
    themesInUse = { ...themesInUse, dark: true } as any;
    record = true;
    expect(control(view.colorGroup({}), "st-color-raised")).toBeDefined();
    themesInUse = { ...themesInUse, colors: { raised: "#000000" } } as any;
    expect(control(view.colorGroup({}), "st-color-raised")).toBeUndefined();
    themesInUse = { ...themesInUse, dark: false } as any;
    expect(view.colorGroup({})).toBeNull();
    record = false;

    view.saveColor(swatch("Panes"), "#ffffff", cx);
    await view.colorQueue;
    await Bun.sleep(0);
    expect(view.settingsErrors.colors).toStartWith("That is a light color");

    // Going back to the theme by hand keeps the first copy's colors out of the next change's way.
    themesInUse = { ...themesInUse, theme: "astrolabe-dark" };
    view.copyInUse = null;
    view.saveColor(swatch("Cards"), "#778899", cx);
    await view.colorQueue;
    expect(themesInUse.theme).toBe("astrolabe-dark-custom-2");
    view.resetColors("astrolabe-dark-custom-2", cx);
    await view.colorQueue;
    expect(themesInUse.theme).toBe("astrolabe-dark");
    expect(copy("astrolabe-dark-custom-2")).toEqual(JSON.parse(raw));
    expect(copy("astrolabe-dark-custom").colors.raised).toBe("#112233");

    // A copy with a mistake in it is left as it is.
    themeFiles.set(path("astrolabe-dark-custom"), "{ oops");
    themesInUse = { ...themesInUse, theme: "astrolabe-dark-custom" };
    view.saveColor(swatch("Cards"), "#778899", cx);
    await view.colorQueue;
    await Bun.sleep(0);
    expect(view.settingsErrors.colors).toContain("has a mistake in it");
    expect(themeFiles.get(path("astrolabe-dark-custom"))).toBe("{ oops");
    // The app no longer lists it: the page says why, and still offers the way back.
    themeList = themeList.filter((x) => x.name !== "astrolabe-dark-custom");
    await Bun.sleep(0);
    record = true;
    const broken = view.colorGroup({});
    record = false;
    expect([...renderedItems(broken)]).toContain("themes/astrolabe-dark-custom.json is missing or has a mistake in it. Reset goes back to the theme.");
    for (const left of ["{ oops", null]) {
      if (left === null) themeFiles.delete(path("astrolabe-dark-custom"));
      themesInUse = { ...themesInUse, theme: "astrolabe-dark-custom" };
      control(broken, "st-reset-colors")!.click!(null, cx);
      await view.colorQueue;
      await Bun.sleep(0);
      expect([themesInUse.theme, view.settingsErrors.colors]).toEqual(["astrolabe-dark", undefined]);
      expect(themeFiles.get(path("astrolabe-dark-custom")) ?? null).toBe(left);
    }
  } finally {
    themeList = [];
    themesInUse = {};
    themeFiles.clear();
  }
});

test("a picked sound or folder is saved, and a cancel or a wrong file changes nothing", async () => {
  resetDisk('{"sounds":{"enabled":false}}');
  const view = new Settings();
  view.handle = { focus() {} };
  let work = Promise.resolve();
  const cx = { notify() {}, spawn: (f: any) => (work = f(cx)) };
  await view.load();
  const choose = async (group: string, id: string, answer: string[] | null) => {
    picked = answer;
    control(view[group]({}), id)!.click!(null, cx);
    await Bun.sleep(1);
    await work;
  };
  record = true;
  platform = "macos";
  try {
    await choose("alerts", "st-c-sounds-blocked-choose", ["/music/ping.mp3"]);
    expect(JSON.parse(disk.raw!)).toEqual({ sounds: { enabled: false, blocked: "/music/ping.mp3" } });
    await choose("alerts", "st-c-sounds-blocked-choose", null);
    await choose("alerts", "st-c-sounds-blocked-choose", ["/x/notes.txt"]);
    expect(view.settingsErrors["sounds.blocked"]).toStartWith("That is not a sound file.");
    expect(disk.writes).toBe(1);
    await choose("browserGroups", "st-c-browser-clips_folder-choose", ["/notes/Clips"]);
    expect(JSON.parse(disk.raw!).browser).toEqual({ clips_folder: "/notes/Clips" });
    // A value of the wrong kind still draws, so it can be put right here.
    view.person = { browser: { clips_folder: 5 }, sounds: { done: 5 } };
    expect([...renderedItems(view.browserGroups({}))]).toContain("~/Documents/Clips");
    expect([...renderedItems(view.alerts({}))]).toContain("Default sound");
  } finally {
    record = false;
    platform = "linux";
    picked = null;
  }
});

test("search finds rows by title, note, group and page, and opens the page of the ones it can't change", async () => {
  const { find } = await import("../defaults/frame/settings/fork-search.js");
  const view = new Settings();
  view.handle = { focus() {} };
  const pages = ["look", "fonts", "terminal", "alerts", "browser", "updates"].map((id) => ({ id, title: id }));
  const found = (query: string) => find(view, pages, query).map((p: any) => [p.id, p.rows.map((r: any) => r.title)]);
  expect(found("  ")).toEqual([]);
  expect(found("title SIZE")).toEqual([["fonts", ["Title size"]]]);
  expect(found("sounds").at(0)).toEqual(["alerts", ["Play sounds", "An agent needs you", "An agent finished"]]);
  expect(found("giraffe")).toEqual([]);
  // By a choice's name, by a switch inside a row, and a layout's own option that Look lists.
  const real = shown.options;
  const { options } = await Bun.file(new URL("../defaults/layouts/astrolabe.json", import.meta.url)).json();
  shown.options = { ...options, mine: { kind: "switch", label: "My own switch", default: true } };
  expect(found("high contrast")).toEqual([["terminal", ["Minimum contrast"]]]);
  expect(find(view, [{ id: "tabs", title: "Tabs" }], "diff")[0].rows.map((r: any) => r.title)).toEqual(["Pane chips"]);
  expect(found("own switch")).toEqual([["look", ["My own switch"]]]);
  unavailable = { mine: { active: false, choices: [] } };
  expect(find(view, pages, "own switch")[0].rows[0].path).toBeUndefined(); // a button to Look, which says why
  unavailable = {};
  Object.assign(shown, { options: real });

  let typed = "color mode";
  view.person = {};
  view.searchInput = { value: () => typed, set_value(text: string) { typed = text; } };
  record = true;
  try {
    expect([...renderedItems(view.results({}, pages))]).toContain("Color mode");
    typed = "check for updates";
    let opened = "";
    view.selectSection = (page: string) => { opened = page; };
    control(view.results({}, pages), "st-open-updates-1")!.click!(null, {});
    expect(opened).toBe("updates");
    typed = "giraffe";
    expect([...renderedItems(view.results({}, pages))]).toContain("Nothing by that name.");
    // Escape empties the field before it closes the window.
    const closes = overlayChanges.length;
    view.stack = [];
    view.cancelHerdEdit = () => false;
    view.dismiss({ notify() {} });
    expect([typed, overlayChanges.length]).toEqual(["", closes]);
  } finally { record = false; }
});
