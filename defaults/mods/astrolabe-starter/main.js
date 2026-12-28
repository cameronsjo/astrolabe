// FORK(mod-kit): a small pane made of the Astrolabe kit, to clone and change:
//
//   astrolabe do mod.clone '{"name":"astrolabe-starter","as":"my-pane"}'
//
// It lists the git branches of the space you are in. Everything around that list is the kit's: the two rows
// at the top, loading, errors with Try again, Stop, the right-click menu, the keys (↑ ↓, Return, ⌘C, Tab, ⌘.)
// and typing to filter. To make it yours, change `read`, `items` and `row`. The kit is described in AGENTS.md
// ("The Astrolabe kit"), with its types in astrolabe.d.ts.

import { View, div } from "gpui-kit";
import { v_flex, h_flex, ScrollHandle } from "gpui-base";
import { checking, focused, spaces, theme } from "herdr";
import { Filter, LINE, RADIUS, TEXT, action, ago, commands, copy, headRow, lift, load, open, paneName, quiet, rows, segments, sink, toolRow } from "astrolabe";

const FIELDS = "%(refname:short)%09%(committerdate:unix)%09%(HEAD)%09%(contents:subject)";

export default class Starter extends View {
  // What the pane does. Everything here is made once.
  init(_props, cx) {
    this.newest = true; // else by name
    this.chosen = null;
    this.scroll = ScrollHandle.new();
    this.list = rows(cx, (name) => this.items(name), { moved: (_name, place) => this.scroll.scroll_to_item(place) });
    this.filter = new Filter({ mod: "astrolabe-starter", list: this.list, can: () => this.reads.at !== null, top: () => this.scroll.scroll_to_item(0), back: () => this.list.handle.focus() });
    commands(cx, (text, cx) => this.filter.hear(text, cx) || this.list.hear(text, cx));

    const space = spaces().find((s) => s.id === focused()?.space);
    this.folder = space?.folder ?? "";
    this.at = { cwd: this.folder || undefined, on: space?.machine ?? null };
    this.reads = load({
      id: "starter-read", doing: "Reading the branches", limit: 30_000, failed: "The branches couldn't be read.",
      run: (go) => this.read(go),
    });
    this.fetches = action({
      id: "starter-fetch", label: "Fetch", doing: "Fetching", done: "Fetched", limit: 120_000,
      stopped: "Some branches may be up to date already.", failed: "The fetch didn't work.",
      run: async (go) => {
        await go.must("git", ["fetch"], this.at, "Git couldn't fetch.");
        this.reads.tick(go.cx);
      },
    });
    if (!checking()) this.reads.start(cx);
  }

  async read(go) {
    const out = await go.must("git", ["for-each-ref", "--count=200", "--sort=-committerdate", `--format=${FIELDS}`, "refs/heads"], this.at, "This folder has no git branches to list.");
    return out.stdout.split("\n").filter(Boolean).map((line) => {
      const [name, at, here, ...subject] = line.split("\t");
      return { name, at: Number(at) * 1000, here: here === "*", subject: subject.join(" ") };
    });
  }

  // A row's right-click menu. Its keys are the same list: Return is `open`, ⌘C is `copy`.
  items(name) {
    const branch = this.reads.value?.find((b) => b.name === name);
    if (!branch) return [];
    return [open(() => { this.chosen = this.chosen === name ? null : name; }, this.chosen === name ? "Hide last commit" : "Show last commit"), LINE, copy("Copy name", name, { exact: true })];
  }

  // The rows as they are drawn now: filtered, in the order picked.
  shown() {
    const all = (this.reads.value ?? []).filter((b) => this.filter.has(b.name));
    return this.newest ? all : all.sort((a, b) => a.name.localeCompare(b.name));
  }

  row(t, b) {
    const el = v_flex().id(`starter-${b.name}`).flex_none().px(8).py(8).gap(4).rounded(RADIUS.control).cursor_pointer().hover(lift(t)).active(sink)
      .on_click((_e, cx) => { this.chosen = this.chosen === b.name ? null : b.name; cx.notify(); })
      .child(h_flex().gap(8).items_center()
        .child(div().flex_1().min_w(0).child(this.filter.text(t, b.name)))
        .when(b.here, (row) => row.child(div().flex_none().text_size(TEXT.meta).text_color(t.muted).child("checked out")))
        .child(div().flex_none().text_size(TEXT.meta).text_color(t.dim).child(ago(b.at, Date.now()))))
      .when(this.chosen === b.name, (el) => el.child(div().text_size(TEXT.meta).text_color(t.dim).child(b.subject || "No message")));
    return this.list.row(t, b.name, el);
  }

  head(t) {
    const order = (id, label, newest) => ({ id, label, on: this.newest === newest, press: () => { this.newest = newest; } });
    return [
      headRow(t, "starter-head").children(paneName(t, "Branches", this.folder.split("/").at(-1) ?? "")),
      toolRow(t, "starter-bar")
        .child(segments(t, "starter-order", [order("starter-newest", "Newest", true), order("starter-name", "By name", false)]))
        .child(div().flex_1())
        .child(this.fetches.button(t, { primary: true, small: true })),
    ];
  }

  // How it looks. `start` and `keep` come first, whatever is drawn after them.
  render() {
    const t = theme();
    this.list.start(this.folder);
    this.filter.keep(this.folder);
    // How the last fetch went shows over whatever comes below it.
    const news = [this.fetches.line(t), this.reads.stale(t)].filter(Boolean);
    const pane = this.filter.area(v_flex().id("starter")).size_full().min_h(0).bg(t.background).text_color(t.foreground).text_size(TEXT.body).children(this.head(t))
      .when(news.length > 0, (el) => el.child(v_flex().flex_none().px(16).py(8).gap(8).children(news)));
    const waits = this.reads.pane(t);
    if (waits) return pane.child(waits);
    const all = this.reads.value, shown = this.shown();
    if (!all.length) return pane.child(quiet(div, t, { id: "starter-empty", title: "No branches yet", hint: "The first commit makes one." }));
    this.filter.settle(shown.map((b) => b.name));
    return pane
      .when(this.filter.shown, (el) => el.child(this.filter.bar(t, shown.length, all.length)))
      .child(this.list.area(v_flex().id("starter-rows")).track_scroll(this.scroll).flex_1().min_h(0).overflow_y_scrollbar().p(8)
        .children(shown.length ? shown.map((b) => this.row(t, b)) : [this.filter.none(t, "name")]));
  }
}
