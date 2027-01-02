// FORK(astrolabe-xray): Skill X-ray. A skill, line by line, each with how many other places rely on it.
// Pick a line and they are listed: files with the same words, files that say it their own way, tests that
// look for its words, and links to its heading. Change the line and the ones it leaves behind are marked;
// each can be updated, edited by hand or left. Nothing is written until Save, which writes them together.
//
// scan.js finds the places (it only reads). Update puts your words where a file had the same ones; where
// a file says it its own way, Claude rewords it (`claude -p` with no tools), and you see it before Save.
//
// Open it from the palette ("Skill X-ray"), or with `tab.new` or `pane.split {mod: "astrolabe-xray",
// props: {folder?, skill?, also?, indexer?}}`: `folder` is the project, `skill` a skill's name or its file
// in the project, `also` extra absolute folder(s) for skill_index.py, `indexer` an explicit skill_index.py path.
import { View, div } from "gpui-kit";
import { v_flex, h_flex, Input, InputState, ScrollHandle, Textarea, TextareaState } from "gpui-base";
import { checking, focused, home, props, readTextFile, run, settings, spaces, terminals, theme, writeTextFile } from "herdr";
import {
  HOW, REWORD_ARGV, agreed, applied, buildIndexerArgv, changedWords, editOf, filesOf, findSkills, flat, indexerCandidates, lead, leftAlone,
  parseAlso, parseScan, parseSkills, placesOf, plural, readReword, rewordInput, shown, standing, stateOf, tooLong, unseen, unsettle, visible,
  waiting, withEdit,
} from "./xray.js";
import { SCAN_PY } from "./scan.js";
import { action, actions, commands, failure, load, plain, reach } from "astrolabe/actions.js";
import { copy, open, rows } from "astrolabe/rowkeys.js";
import { headRow, paneName, segments, toolButton, toolRow } from "astrolabe/toolbar.js";
import { TEXT, RADIUS, lift, sink, quiet, widthFits } from "astrolabe/tokens.js";

const CUTS = Object.freeze({ beside: 720 });
const ABSOLUTE = /^\//;
const NO_PYTHON = "Skill X-ray needs Python 3 on this computer.";
const FIND_INDEXER_PY = "import os,stat,sys\nfl=os.O_RDONLY|getattr(os,'O_NOFOLLOW',0)|getattr(os,'O_NONBLOCK',0)\nfor p in sys.argv[1:]:\n try:\n  if not stat.S_ISREG(os.lstat(p).st_mode):\n   continue\n  fd=os.open(p,fl)\n  try:\n   if stat.S_ISREG(os.fstat(fd).st_mode):\n    sys.stdout.write(p)\n    break\n  finally:\n   os.close(fd)\n except OSError:\n  pass";
const DOC = /\.md$/; // the Doc pane reads these; a test or script shows its place alone
const CODE_LINES = 8; // of a code block, before it is clicked
const SHOWN = 300; // skills in the list

export default class SkillXray extends View {
  init(_props, cx) {
    this.scroll = ScrollHandle.new(); this.side = ScrollHandle.new();
    this.list = rows(cx, (id) => this.items(id));
    commands(cx, (text, cx) => this.list.hear(text, cx));
    const p = props() ?? {}, here = focused(), space = spaces().find((s) => s.id === here?.space), beside = terminals().find((x) => x.address === here?.terminal);
    this.rawProps = p;
    this.userHome = home() ?? "";
    this.also = parseAlso(p.also);
    this.indexer = null; this.indexerRoot = null;
    this.folder = [p.folder, beside?.cwd, space?.folder].find((f) => typeof f === "string" && ABSOLUTE.test(f))?.replace(/\/+$/, "") ?? "";
    this.wanted = typeof p.skill === "string" && p.skill ? p.skill : null;
    this.skills = null; this.root = this.folder; this.skill = null; this.scan = null;
    this.picking = true; this.query = "";
    this.at = null; // the block in hand
    this.only = false; // only the lines something relies on
    this.fresh();
    this.width = null; this.fits = null;
    this.find = InputState.new({ placeholder: "Find a skill" });
    this.find.on("change", (_e, cx) => { this.query = this.find.value(); cx.notify(); });
    this.find.on("submit", (_e, cx) => { const first = findSkills(this.skills ?? [], this.query)[0]; if (first) this.open(first, cx); });
    this.reads = load({ id: "xray-skills", doing: "Looking for skills", limit: 60000, failed: "The skills couldn't be listed.", run: (go) => this.look(go) });
    this.scans = load({ id: "xray-scan", doing: "Finding what relies on each line", limit: 120000, failed: "The skill couldn't be read.", run: (go, skill) => this.study(go, skill) });
    this.saves = action({ id: "xray-save", label: "Save", doing: "Saving", done: "Saved", limit: 60000, stopped: "Nothing was saved.", failed: "Nothing was saved.", run: (go) => this.save(go) });
    // One for each place, so a slow answer holds up no other.
    this.rewords = actions({ id: "xray-reword", label: "Reword with Claude", doing: "Claude is rewording", limit: 180000, stopped: "That file stays as it was.", failed: "Claude didn't answer.", run: (go, place) => this.reword(go, place) });
    if (checking()) return;
    this.reads.start(cx);
  }

  // Nothing changed yet: the waiting edits, the places left as they are, and the open text box.
  fresh() {
    for (const p of this.scan?.places ?? []) this.rewords.of(p.id).drop(); // the next scan numbers its places afresh
    this.edits = new Map(); this.left = new Set(); this.hand = null; // hand: the place edited by hand
    this.held = null; // the skill someone tried to open over unsaved edits
    this.box?.release?.(); this.box = null; this.boxFor = null;
  }

  async resolveIndexer(go) {
    if (this.indexerRoot === this.root) return this.indexer;
    const candidates = indexerCandidates(this.root, this.rawProps, this.userHome);
    let found = null;
    if (candidates.length) {
      const out = await go.exec("python3", ["-I", "-c", FIND_INDEXER_PY, ...candidates], { timeout: 5000 }).catch(() => null);
      go.check();
      const hit = out?.code === 0 ? out.stdout.trim() : "";
      if (hit && candidates.includes(hit)) found = hit;
    }
    this.indexerRoot = this.root;
    this.indexer = found;
    return found;
  }

  async python(go, args, says) {
    const indexer = await this.resolveIndexer(go);
    const argv = buildIndexerArgv(indexer, SCAN_PY, args, this.also);
    try { return (await go.must("python3", argv, {}, says)).stdout; } catch (e) {
      go.check();
      if (String(e?.message ?? "").includes("cannot run ")) throw failure(NO_PYTHON, String(e.message));
      if (!indexer) throw e;
      this.indexer = null;
      this.indexerRoot = this.root;
      try { return (await go.must("python3", buildIndexerArgv(null, SCAN_PY, args, []), {}, says)).stdout; } catch (e2) {
        if (String(e2?.message ?? "").includes("cannot run ")) throw failure(NO_PYTHON, String(e2.message));
        throw e2;
      }
    }
  }

  async look(go) {
    if (!this.folder) { this.skills = []; return; }
    const top = await go.exec("git", ["-C", this.folder, "rev-parse", "--show-toplevel"], { timeout: 10000 }).catch(() => null);
    go.check();
    if (top?.code === 0 && ABSOLUTE.test(top.stdout)) this.root = top.stdout.trim();
    const found = parseSkills(await this.python(go, ["skills", this.root], "The skills couldn't be listed."));
    if (!found) throw failure("The skills couldn't be listed.");
    this.skills = found;
    const first = this.wanted && found.find((s) => s.name === this.wanted || s.path === this.wanted || `${this.root}/${s.path}` === this.wanted);
    if (first && !this.skill) this.open(first, go.cx);
  }

  open(skill, cx) {
    if (this.edits.size) { this.picking = false; this.held = skill === this.skill ? null : skill.name; cx.notify(); return; } // back to the edits; the bar says why
    this.fresh();
    this.skill = skill; this.picking = false; this.scan = null; this.at = null;
    this.scans.drop(); this.scans.at = null;
    this.scans.start(cx, skill);
    cx.notify();
  }

  async study(go, skill) {
    const got = parseScan(await this.python(go, ["scan", this.root, skill.path], "The skill couldn't be read."));
    if (got.error) throw failure(got.says);
    if (this.skill !== skill) return;
    this.scan = got;
    // Opens on the line with the most copies elsewhere: that is where an edit goes wrong.
    if (this.at === null || !got.blocks[this.at]) {
      const weigh = (b) => got.places.filter((p) => p.block === b.id && p.how !== "link").length;
      this.at = got.blocks.reduce((best, b) => (best === null || weigh(b) > weigh(got.blocks[best]) ? b.id : best), null);
    }
  }

  // ---- editing ----

  block() { return this.scan?.blocks[this.at] ?? null; }
  now(block) { return editOf(this.edits, this.scan.path, block.from)?.now ?? block.text; }

  // One text box, for the line in hand or for a place edited by hand. `press` only: init or an event makes it.
  write(target, cx) {
    this.box?.release?.();
    const value = editOf(this.edits, target.path, target.from)?.now ?? target.text;
    this.box = TextareaState.new({ value, rows: Math.min(12, value.split("\n").length + 1) });
    this.box.set_auto_grow?.(1, 12);
    this.boxFor = target;
    this.box.on("change", (_e, cx) => { this.type(target, this.box.value(), cx); });
    cx.timer.after(20, () => { if (this.boxFor === target) this.box.focus(); });
    cx.notify();
  }

  type(target, text, cx) {
    this.held = null;
    // A new wording of the skill's own line: what was updated or left for the old one is asked again.
    if (target.path === this.scan.path && target.kind !== undefined && target.how === undefined && text !== this.now(target)) {
      for (const p of placesOf(this.scan, target.id)) { this.left.delete(p.id); this.edits = unsettle(this.edits, p); this.rewords.of(p.id).drop(); }
      this.hand = null;
    }
    this.edits = withEdit(this.edits, target.path, target, text, target.how === undefined ? null : target.id);
    cx.notify();
  }

  pick(id, cx) {
    const block = this.scan.blocks[id];
    if (this.at !== id) { this.at = id; this.hand = null; }
    if (this.list.at !== `line-${id}`) this.list.pressed(`line-${id}`);
    if (this.boxFor?.path !== this.scan.path || this.boxFor.from !== block.from) this.write({ ...block, path: this.scan.path }, cx);
    cx.notify();
  }

  // Closes the place's own text box: it would still hold the older words.
  shut(place) { if (this.hand === place.id) { this.hand = null; this.box?.release?.(); this.box = this.boxFor = null; } }

  put(place, text, cx) { this.held = null; this.shut(place); this.edits = withEdit(this.edits, place.path, place, text, place.id); this.left.delete(place.id); cx.notify(); }

  // The text that settles a place without rewording it, or null.
  settle(place) { const block = this.scan.blocks[place.block]; return agreed(standing(this.edits, place), block, this.now(block)); }

  update(place, cx) {
    const text = this.settle(place);
    if (text) this.put(place, text, cx);
    else if (place.how === "copy" || place.how === "same") this.rewords.of(place.id).start(cx, place);
  }

  updateAll(cx) { for (const p of this.behind()) if (!this.rewords.of(p.id).busy()) this.update(p, cx); }
  // The line's places an edit left behind that Update can settle.
  behind() { return placesOf(this.scan, this.at).filter((p) => stateOf(this.scan, p, this.edits, this.left) === "waits" && p.how !== "check" && (p.how !== "link" || this.settle(p))); }

  async reword(go, place) {
    const block = this.scan.blocks[place.block], now = this.now(block), there = standing(this.edits, place);
    if (tooLong(there, block, now)) throw failure("That text is too long to reword here. Edit it by hand.");
    const out = await go.must(REWORD_ARGV[0], REWORD_ARGV.slice(1), { stdin: rewordInput(there, block, now) }, "Claude didn't answer.");
    const text = readReword(out.stdout, there);
    if (!text) throw failure("Claude's answer couldn't take that text's place.", out.stdout.trim());
    if (this.now(block) !== now || standing(this.edits, place).text !== there.text) return; // either side changed while it worked
    if (text === there.text) { this.left.add(place.id); return; } // it reads as still true
    this.put(place, text, go.cx);
  }

  // Every file is read and checked first, so one that changed on disk stops the save before any is written.
  async save(go) {
    const files = filesOf(this.edits), ready = [];
    for (const path of files) {
      const text = await readTextFile(`${this.root}/${path}`), out = text === null ? { stale: true } : applied(text, [...this.edits.values()].filter((e) => e.path === path));
      if (out.stale) throw failure(`${path} changed since this was opened. Nothing was saved. Undo, then open the skill again.`);
      ready.push({ path, was: text, now: out.text });
    }
    go.commit();
    const done = [];
    for (const f of ready) {
      try { await writeTextFile(`${this.root}/${f.path}`, f.now, f.was); done.push(f.path); } catch (e) {
        throw failure(done.length ? `Saved ${done.join(", ")}, but not ${f.path}. Look at both before you go on.` : `${f.path} couldn't be written. Nothing was saved.`, String(e?.message ?? e));
      }
    }
    this.fresh();
    this.scans.at = null; this.scan = null;
    this.scans.start(go.cx, this.skill);
  }

  undo(cx) { this.fresh(); this.saves.drop(); cx.notify(); }

  openFile(place) { run("pane.split", { direction: "right", mod: "astrolabe-doc", props: { bare: true, file: `${this.root}/${place.path}` } }); }

  items(id) {
    const [, kind, n] = /^(skill|line|place)-(\d+)$/.exec(id) ?? [];
    if (kind === "skill") {
      const s = this.skills?.[Number(n)];
      return s ? [open((cx) => this.open(s, cx)), copy("Copy path", `${this.root}/${s.path}`, { exact: true })] : [];
    }
    if (!this.scan) return [];
    if (kind === "line") {
      const b = this.scan.blocks[Number(n)];
      return b ? [open((cx) => this.pick(b.id, cx), "Edit this line"), copy("Copy text", this.now(b), { lines: true }), copy("Copy place", `${this.scan.path}:${b.from + 1}`, { long: true, exact: true })] : [];
    }
    const p = this.scan.places[Number(n)];
    return p ? [DOC.test(p.path) && open(() => this.openFile(p), "Open the file"), copy("Copy text", p.text, { lines: true }), copy("Copy place", `${p.path}:${p.from + 1}`, { long: true, exact: true })] : [];
  }

  // ---- drawing ----

  hue(t, how) { return { same: t.needs ?? t.accent, check: t.needs ?? t.accent, copy: t.hue2 ?? t.accent, link: t.working ?? t.dim }[how]; }

  rows(t) {
    const s = this.skill, changed = this.edits.size > 0;
    const head = headRow(t, "xray-head").children(paneName(t, "Skill X-ray", s?.name ?? "", s ? s.plugin ?? s.path : null, s?.path));
    if (!this.skills?.length) return [head];
    const skills = reach(toolButton(t, "xray-pick", false).tooltip("Another skill").on_click((_e, cx) => { this.picking = true; cx.notify(); }), t, "xray-pick", "Skills…", true);
    if (!this.picking && !this.scan) return [head, toolRow(t, "xray-bar").child(skills)];
    if (this.picking) {
      const back = this.scan && plain(t, "xray-back", `Back to ${s.name}`, (_e, cx) => { this.picking = false; cx.notify(); }, true, true);
      return [head, toolRow(t, "xray-bar").child(h_flex().h(28).flex_1().min_w(0).px(8).items_center().rounded(RADIUS.control).bg(t.chrome ?? t.surface).child(Input.new(this.find).flex_1().text_size(TEXT.meta))).children(back ? [back] : [])];
    }
    const open_ = waiting(this.scan, this.edits, this.left).length;
    return [head, toolRow(t, "xray-bar")
      .child(skills)
      .child(segments(t, "xray-which", [{ id: "xray-every", label: "Every line", on: !this.only, press: () => { this.only = false; } }, { id: "xray-tied", label: "Lines with ties", on: this.only, press: () => { this.only = true; } }]))
      .child(div().flex_1())
      .children(changed ? [plain(t, "xray-undo", "Undo", (_e, cx) => this.undo(cx), true, true), this.saves.button(t, { primary: true, small: true, label: open_ ? "Save anyway" : "Save" })] : this.saves.state === "done" ? [this.saves.button(t, { small: true })] : [])];
  }

  // One line on where the edits stand; it is the thing to look at before Save.
  bar(t) {
    if (!this.edits.size) return null;
    const open_ = waiting(this.scan, this.edits, this.left).length, files = plural(filesOf(this.edits).length, "file"), alone = leftAlone(this.scan, this.edits, this.left), more = unseen(this.scan, this.edits);
    const says = this.held ? `Save or undo this edit before you open ${this.held}.`
      : open_ ? `${plural(open_, "place")} still ${open_ === 1 ? "disagrees" : "disagree"} with your edit.`
        : `${more ? `${plural(more, "more place")} ${more === 1 ? "isn't" : "aren't"} listed here and may disagree.` : alone ? `${plural(alone, "place")} left as ${alone === 1 ? "it is" : "they are"}.` : "Everything agrees."} ${files} to save.`;
    return h_flex().id("xray-state").flex_none().px(16).py(8).gap(8).border_b(1).border_color(t.border).items_center()
      .child(div().size(8).flex_none().rounded(RADIUS.pill).bg(open_ ? t.blocked : more || alone ? t.needs ?? t.accent : t.done))
      .child(div().min_w(0).child(says));
  }

  skillList(t) {
    const all = this.skills, hits = findSkills(all, this.query);
    const row = (s) => {
      const i = all.indexOf(s);
      return this.list.row(t, `skill-${i}`, h_flex().id(`xray-skill-${i}`).flex_none().h(48).px(8).gap(12).items_center().rounded(RADIUS.control).cursor_pointer().hover(lift(t)).active(sink).when(s === this.skill, (el) => el.bg(t.selected)).on_click((_e, cx) => this.open(s, cx))
        .child(v_flex().flex_1().min_w(0).child(div().truncate().font_medium().child(visible(s.name))).child(div().truncate().text_size(TEXT.meta).text_color(t.dim).child(visible(s.about || s.path))))
        .children(s.plugin ? [div().flex_none().text_size(TEXT.meta).text_color(t.dim).child(s.plugin)] : []));
    };
    return this.list.area(v_flex().id("xray-skills")).track_scroll(this.scroll).flex_1().min_h(0).overflow_y_scrollbar().p(8).gap(2)
      .children(hits.length ? hits.slice(0, SHOWN).map(row) : [quiet(div, t, { id: "xray-nohit", title: `No skill matches "${this.query}".`, action: { label: "Show all", onClick: (cx) => { this.find.set_value(""); this.query = ""; cx.notify(); } } })]);
  }

  // How many places rely on a line, by their strongest kind; red once an edit leaves some behind.
  count(t, block) {
    const all = placesOf(this.scan, block.id);
    if (!all.length) return null;
    const behind = all.filter((p) => stateOf(this.scan, p, this.edits, this.left) === "waits").length, more = this.scan.more?.[block.id] ?? 0;
    const hue = behind ? t.blocked : this.hue(t, all[0].how);
    return h_flex().flex_none().h(20).px(8).gap(4).items_center().rounded(RADIUS.pill).bg(`${hue}22`).text_color(hue).text_size(TEXT.meta).font_semibold().child(behind ? `${behind} behind` : `${all.length + more}`);
  }

  line(t, block) {
    const on = block.id === this.at, target = this.boxFor, writing = on && this.box && target?.path === this.scan.path && target.from === block.from, edit = editOf(this.edits, this.scan.path, block.from);
    const mono = settings().font_family ?? "monospace", id = `xray-line-${block.id}`, mark = lead(block.text).trim(), text = visible(shown({ ...block, text: this.now(block) })), raw = visible(this.now(block)).split("\n");
    const label = block.kind === "field" ? block.text.split(":")[0] : null;
    const words = block.kind === "code" || block.kind === "comment" ? div().w_full().p(8).rounded(RADIUS.control).bg(t.surface).font_family(mono).text_size(TEXT.mono).text_color(t.dim).children(raw.slice(0, CODE_LINES).map((l) => div().truncate().child(l || " "))).children(raw.length > CODE_LINES ? [div().child(`${plural(raw.length - CODE_LINES, "more line")}. Click to see all of it.`)] : [])
      : div().w_full().when(block.kind === "heading", (el) => el.text_size(/^#\s/.test(block.text) ? TEXT.title : TEXT.body).font_semibold()).child(text.replace(/\*\*|__/g, "") || " ");
    const count = this.count(t, block);
    const row = h_flex().id(id).w_full().flex_none().px(8).py(4).gap(8).items_start().rounded(RADIUS.control).border_l(3).border_color(edit ? t.needs ?? t.accent : on ? t.foreground : t.background)
      .when(on, (el) => el.bg(t.surface)).when(!writing, (el) => el.cursor_pointer().hover(lift(t)).active(sink).on_click((_e, cx) => this.pick(block.id, cx)))
      .children(mark && block.kind === "item" ? [div().w(16).flex_none().text_color(t.dim).child(/^\d/.test(mark) ? mark : "•")] : [])
      .child(v_flex().flex_1().min_w(0).gap(4).children(label ? [div().text_size(TEXT.meta).text_color(t.dim).child(label === "description" ? "When to use it" : label)] : [])
        .child(writing ? Textarea.new(this.box).w_full().p(8).rounded(RADIUS.control).border_1().border_color(t.border).bg(t.background).text_size(TEXT.body) : words))
      .children(count ? [count] : []);
    return this.list.row(t, `line-${block.id}`, row);
  }

  // As the file has it, links and marks too: what Save writes is what shows here.
  diff(t, was, now) {
    return h_flex().flex_wrap().gap_x(4).gap_y(2).children(changedWords(visible(was), visible(now)).flatMap((p) => p.text.split(" ").map((w) => div().flex_none().max_w("100%").when(Boolean(p.was), (el) => el.text_color(t.blocked).line_through()).when(Boolean(p.now), (el) => el.text_color(t.done).font_semibold()).child(w))));
  }

  place(t, p) {
    const state = stateOf(this.scan, p, this.edits, this.left), id = `xray-place-${p.id}`, edit = editOf(this.edits, p.path, p.from);
    const hue = { waits: t.blocked, updated: t.done, left: t.dim, agrees: this.hue(t, p.how) }[state];
    const says = { waits: HOW[p.how].after, updated: "Updated", left: "Left as it is", agrees: HOW[p.how].label }[state];
    const reword = this.rewords.of(p.id), sure = state === "waits" && this.settle(p), writing = this.hand === p.id && this.box && this.boxFor?.id === p.id && this.boxFor.how;
    const byHand = plain(t, `${id}-hand`, writing ? "Close" : "Edit it", (_e, cx) => { if (writing) { this.shut(p); cx.notify(); } else { reword.drop(); this.hand = p.id; this.write(p, cx); } }, true, true);
    const name = div().id(`${id}-open`).min_w(0).flex_1().truncate().font_semibold().tooltip(`${p.path}:${p.from + 1}`);
    const ways = state === "waits" ? [
      ...(sure ? [plain(t, `${id}-update`, "Update to match", (_e, cx) => this.update(p, cx), false, true)] : p.how === "copy" || p.how === "same" ? [reword.button(t, { small: true, args: [p] })] : []),
      byHand, plain(t, `${id}-left`, "Leave it", (_e, cx) => { this.left.add(p.id); cx.notify(); }, true, true),
    ] : state === "updated" ? [byHand, plain(t, `${id}-back`, "Put it back", (_e, cx) => { this.put(p, p.text, cx); this.hand = null; }, true, true)]
      : state === "left" ? [plain(t, `${id}-again`, "Look again", (_e, cx) => { this.left.delete(p.id); cx.notify(); }, true, true)] : [];
    return this.list.row(t, `place-${p.id}`, v_flex().id(id).flex_none().gap(8).p(12).rounded(RADIUS.card).bg(t.surface)
      .child(h_flex().gap(8).items_center()
        .child(div().flex_none().h(20).px(8).flex().items_center().rounded(RADIUS.pill).bg(t.raised).text_size(TEXT.meta).text_color(t.muted).child(p.kind))
        .child(DOC.test(p.path) ? reach(name.cursor_pointer().hover(lift(t)).active(sink).on_click(() => this.openFile(p)), t, `${id}-open`, visible(p.who), true) : name.child(visible(p.who)))
        .child(div().flex_none().text_size(TEXT.meta).font_semibold().text_color(hue).child(says)))
      .child(writing ? Textarea.new(this.box).w_full().p(8).rounded(RADIUS.control).border_1().border_color(t.border).bg(t.background).text_size(TEXT.body)
        : edit && state !== "agrees" ? this.diff(t, p.text, edit.now) : div().text_color(t.muted).child(visible(p.how === "check" ? `"${p.quote}"` : flat(p.quote).slice(0, 400))))
      .children(state === "waits" && reword.line(t) ? [reword.line(t)] : [])
      .children(ways.length ? [h_flex().gap(4).flex_wrap().children(ways)] : []));
  }

  ties(t) {
    const block = this.block();
    if (!block) return div();
    const all = placesOf(this.scan, block.id), more = this.scan.more?.[block.id] ?? 0, behind = all.filter((p) => stateOf(this.scan, p, this.edits, this.left) === "waits"), can = this.behind(), changed = this.now(block) !== block.text;
    const asks = can.filter((p) => !this.settle(p)).length;
    const title = !all.length ? "Nothing else relies on this line." : behind.length ? `${plural(behind.length, "place")} fell behind your edit` : changed ? "All matched up" : all.every((p) => p.how === "link") ? `${plural(all.length + more, "place")} ${all.length + more === 1 ? "points" : "point"} here` : `The same rule lives in ${plural(all.length + more, "other place")}`;
    return v_flex().id("xray-ties").min_w(0).gap(12)
      .child(v_flex().gap(4).child(div().id("xray-ties-title").font_semibold().text_size(TEXT.title).child(title))
        .children(!all.length ? [div().text_color(t.dim).child("You can change it freely.")] : !changed ? [div().text_color(t.dim).child("Change the line to see which ones fall behind.")] : []))
      .children(can.length > 1 ? [h_flex().gap(8).items_center().flex_wrap().child(plain(t, "xray-all", `Update all ${can.length}`, (_e, cx) => this.updateAll(cx), false, true)).children(asks ? [div().text_size(TEXT.meta).text_color(t.dim).child(`Claude rewords ${asks} of them. You see each before Save.`)] : [])] : [])
      .children(all.map((p) => this.place(t, p)))
      .children(more ? [div().text_size(TEXT.meta).text_color(t.dim).child(`And ${more} more, past the ${all.length} listed.`)] : []);
  }

  empty(t) {
    if (this.skills && !this.skills.length) return quiet(div, t, { id: "xray-none", title: this.folder ? "No skills in this project." : "Open this from a project.", hint: this.folder ? `Skill X-ray looks for SKILL.md files under ${this.root}.` : "Skill X-ray reads the project of the space you open it from." });
    return (this.skills ? this.scans : this.reads).pane(t) ?? div();
  }

  render(_cx) {
    this.list.start(this.picking ? `skills:${this.query}` : `${this.scan?.path ?? ""}`);
    const t = theme(), zoom = settings().zoom || 1;
    const root = v_flex().id("astrolabe-xray").size_full().min_h(0).overflow_hidden().bg(t.background).text_color(t.foreground).text_size(TEXT.body)
      .on_size_change(({ width }, cx) => { if (width !== this.width) { this.width = width; cx.notify(); } }).children(this.rows(t));
    if (this.picking && this.skills?.length) return root.child(this.skillList(t));
    if (!this.scan) return root.child(this.empty(t));
    const fits = widthFits((this.width ?? 1000) / zoom, CUTS, this.fits), bar = this.bar(t), line = this.saves.line(t);
    if (this.width) this.fits = fits;
    const blocks = this.scan.blocks.filter((b) => !this.only || b.id === this.at || editOf(this.edits, this.scan.path, b.from) || placesOf(this.scan, b.id).length);
    const engine = this.indexer ? "skill_index.py" : "embedded scan";
    const extra = this.indexer && this.also.length ? ` · +${plural(this.also.length, "extra folder")}` : "";
    const doc = this.list.area(v_flex().id("xray-doc")).track_scroll(this.scroll).flex_1().min_w(0).min_h(0).overflow_y_scrollbar().p(8).gap(4)
      .children(blocks.flatMap((b) => (fits.beside || b.id !== this.at ? [this.line(t, b)] : [this.line(t, b), div().id("xray-under").flex_none().p(8).child(this.ties(t))])))
      .child(div().id("xray-footer").flex_none().p(8).text_size(TEXT.meta).text_color(t.dim).tooltip(this.indexer ?? "Embedded scan.js fallback").child(`Compared with ${plural(this.scan.files - 1, "other file")} that steer an agent, and the project's tests and scripts (${engine}${extra}).`));
    return root.children(bar ? [bar] : []).children(line ? [div().flex_none().px(16).py(8).child(line)] : [])
      .child(fits.beside ? h_flex().flex_1().min_h(0).items_start().child(doc.h_full())
        .child(div().id("xray-side").w(380).h_full().flex_none().border_l(1).border_color(t.border).overflow_y_scrollbar().track_scroll(this.side).p(16).child(this.ties(t))) : doc);
  }
}
