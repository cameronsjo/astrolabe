// FORK(astrolabe-range): Guard Range. Takes an old Claude Code session and asks today's Cadence guards
// about every command in it: which would stop, which would get a tip, which run untouched. Each stop can
// be called good or bad, and the bad ones make a list to fix the guards from.
//
// The guards are the real ones: replay.js hands each command to `cadence-hooks`, the program Claude Code
// itself asks. Nothing from a session is ever run. Guards that answer from how things are right now (the
// branch, the open pull request) sit out, and the pane says which.
//
// Calls are kept in `<app home>/astrolabe/range/calls.json`, the list in `fix-list.md` beside it.
// Open it from the palette ("Guard Range"), or with `tab.new` or `pane.split {mod: "astrolabe-range",
// props: {folder?, session?}}`: `folder` puts that project's sessions first, `session` is a file to open.
import { View, div } from "gpui-kit";
import { v_flex, h_flex, ScrollHandle } from "gpui-base";
import { appHome, checking, focused, props, readTextFile, run, settings, spaces, theme, writeTextFile } from "herdr";
import {
  VERDICTS, backThen, badCalls, barTarget, base, callKey, day, fixList, headline, heard, meaning, nextAt, oneLine, parseCalls,
  parseReplay, parseSessions, plural, spokenAt, subline, tally, tape, verdictOf, withCall, words,
} from "./range.js";
import { REPLAY_PY } from "./replay.js";
import { action, commands, failure, load, plain, reach } from "./actions.js";
import { copy, open, rows } from "./rowkeys.js";
import { headRow, paneName, segments, toolButton, toolRow } from "./toolbar.js";
import { ago } from "./times.js";
import { TEXT, RADIUS, lift, sink, quiet, widthFits } from "./tokens.js";

const CUTS = Object.freeze({ beside: 760, chips: 480 });
const ABSOLUTE = /^\//;
const CHIPS = 3; // the newest sessions, one press away
const BAR = { stop: 44, ask: 32, tip: 26, none: 8 };
const NO_PYTHON = "Guard Range needs Python 3 on this computer.";

export default class GuardRange extends View {
  init(_props, cx) {
    this.scroll = ScrollHandle.new();
    this.list = rows(cx, (id) => this.items(id));
    commands(cx, (text, cx) => this.list.hear(text, cx));
    const p = props() ?? {}, space = spaces().find((s) => s.id === focused()?.space);
    this.folder = [p.folder, space?.folder].find((f) => typeof f === "string" && ABSOLUTE.test(f)) ?? "";
    this.wanted = typeof p.session === "string" && ABSOLUTE.test(p.session) ? p.session : null;
    this.sessions = null; this.session = null; // the old sessions, and the one shown
    this.replays = new Map(); // by the session's file, so going back to one is at once
    this.at = 0; // the command shown
    this.off = new Set(); // guards switched off for this look
    this.calls = {}; this.trouble = null;
    this.picking = false; this.said = false; this.full = false;
    this.width = null; this.fits = null;
    this.reads = load({ id: "range-sessions", doing: "Looking for old sessions", limit: 60000, failed: "The old sessions couldn't be read.", run: (go) => this.find(go) });
    this.replaying = load({ id: "range-replay", doing: "Asking the guards about each command", limit: 600000, failed: "The replay didn't finish.", run: (go, session) => this.replay(go, session) });
    this.writes = action({ id: "range-fix-list", label: "Make a fix list", doing: "Writing the list", limit: 30000, stopped: "Nothing was written.", failed: "The list couldn't be written.", run: (go) => this.writeList(go) });
    if (checking()) return;
    this.reads.start(cx);
  }

  file(name) { return `${appHome()}/astrolabe/range/${name}`; }

  async python(go, args, says) {
    try { return (await go.must("python3", ["-I", "-c", REPLAY_PY, ...args], {}, says)).stdout; } catch (e) {
      if (String(e?.message ?? "").includes("cannot run ")) throw failure(NO_PYTHON, String(e.message));
      throw e;
    }
  }

  async find(go) {
    this.calls = parseCalls(await readTextFile(this.file("calls.json")).catch(() => null));
    const found = parseSessions(await this.python(go, ["sessions", this.folder], "The old sessions couldn't be read."));
    if (!found) throw failure("The old sessions couldn't be read.");
    this.sessions = found;
    const first = found.find((s) => s.path === this.wanted) ?? (this.wanted ? { path: this.wanted, name: base(this.wanted).slice(0, 8), folder: "", at: 0, commands: 0 } : found[0]);
    if (first && !this.session) this.show(first, go.cx);
  }

  show(session, cx) {
    this.session = session; this.picking = false; this.said = this.full = false;
    this.replaying.drop();
    this.replaying.at = null; // a first read again: it fills the pane
    const kept = this.replays.get(session.path);
    if (kept) this.aim(kept);
    else this.replaying.start(cx, session);
    cx.notify();
  }

  async replay(go, session) {
    const got = parseReplay(await this.python(go, ["replay", session.path], "The replay didn't finish."));
    if (got.error) throw failure(got.says);
    this.replays.set(session.path, got);
    if (this.session === session) this.aim(got);
  }

  // Starts on the stop that looks most like a mistake: it ran and worked back then.
  aim(got) {
    const all = spokenAt(got.commands), of = (i) => verdictOf(got.commands[i], this.off);
    this.at = all.find((i) => backThen(got.commands[i], of(i)).odd) ?? all.find((i) => of(i) === "stop") ?? all[0] ?? 0;
  }

  got() { return this.session ? this.replays.get(this.session.path) ?? null : null; }
  go(i, cx) { this.at = i; this.said = this.full = false; if (this.list.at !== `cmd-${i}`) this.list.pressed(`cmd-${i}`); cx.notify(); }
  next(cx) { const got = this.got(), i = got && nextAt(got.commands, this.at); if (i !== null && i !== undefined) this.go(i, cx); }

  items(id) {
    const [, kind, n] = /^(cmd|session)-(\d+)$/.exec(id) ?? [];
    if (kind === "session") {
      const s = this.sessions?.[Number(n)];
      return s ? [open((cx) => this.show(s, cx)), copy("Copy path", s.path, { exact: true })] : [];
    }
    const c = this.got()?.commands[Number(n)];
    return c ? [open((cx) => this.go(Number(n), cx)), copy("Copy command", c.cmd, { lines: true })] : [];
  }

  // The answer shows at once and goes to the file behind it. Another pane may have written since, so the
  // file is read again and this one call added to it.
  call(which, cx) {
    const got = this.got(), c = got.commands[this.at], hit = heard(c, this.off)[0] ?? c.hits[0], { name } = this.session, now = Date.now();
    this.calls = withCall(this.calls, got.session, name, c, hit, which, now);
    this.trouble = null;
    const kept = this.calls[callKey(got.session, c)] ?? null;
    if (kept) this.next(cx);
    cx.notify();
    cx.spawn(async (cx) => {
      for (let tries = 0; ; tries++) {
        const text = await readTextFile(this.file("calls.json")).catch(() => null), calls = parseCalls(text);
        if (kept) calls[callKey(got.session, c)] = kept; else delete calls[callKey(got.session, c)];
        try { await writeTextFile(this.file("calls.json"), `${JSON.stringify({ v: 1, calls }, null, 1)}\n`, text); return; } catch (e) {
          if (tries < 2) continue;
          this.trouble = `That call couldn't be saved: ${e?.message ?? e}`;
          cx.notify();
          return;
        }
      }
    });
  }

  async writeList(go) {
    const file = this.file("fix-list.md"), text = await readTextFile(file).catch(() => null);
    go.commit();
    await writeTextFile(file, fixList(this.calls, Date.now()), text);
    run("pane.split", { direction: "right", mod: "astrolabe-doc", props: { bare: true, file, untrusted: true } });
  }

  // ---- drawing ----

  hue(t, verdict) { return { stop: t.blocked, ask: t.needs ?? t.accent, tip: t.needs ?? t.accent, none: t.dim }[verdict]; }

  badge(t, verdict) {
    const mark = { stop: "✕", ask: "?", tip: "!", none: "✓" }[verdict], hue = verdict === "none" ? t.done : this.hue(t, verdict);
    return h_flex().h(24).px(8).gap(4).flex_none().items_center().rounded(RADIUS.pill).bg(`${hue}26`).text_color(hue).text_size(TEXT.meta).font_semibold().child(mark).child(VERDICTS[verdict]);
  }

  // The two rows at the top: which session, then the newest ones, the full list and the fix list.
  rows(t) {
    const s = this.session, all = this.sessions ?? [], bad = badCalls(this.calls).length;
    const head = headRow(t, "range-head").children(paneName(t, "Guard Range", s ? s.name : "", s?.folder ? base(s.folder) : null, s?.folder));
    if (!all.length && !s) return [head];
    const chips = all.slice(0, this.fits?.chips === false ? CHIPS - 1 : CHIPS);
    if (s && !chips.includes(s)) chips[Math.max(0, chips.length - 1)] = s;
    const show = (x, i) => ({ id: `range-session-${i}`, label: oneLine(x.name, 24), tip: x.at ? `${x.name}: ${plural(x.commands, "command")}, ${ago(x.at, Date.now())}` : x.name, on: x === s && !this.picking, press: (cx) => this.show(x, cx) });
    const more = all.length > chips.length && reach(toolButton(t, "range-more", this.picking).tooltip(this.picking ? "Close the list" : `All ${all.length} sessions`).on_click((_e, cx) => { this.picking = !this.picking; cx.notify(); }), t, "range-more", "More…", true);
    return [head, toolRow(t, "range-bar").child(segments(t, "range-sessions-row", chips.map(show))).children(more ? [more] : []).child(div().flex_1())
      .children(bad ? [div().flex_none().text_color(t.dim).child(plural(bad, "bad call")), this.writes.button(t, { primary: true, small: true })] : [])];
  }

  sessionList(t) {
    return this.list.area(v_flex().id("range-all")).track_scroll(this.scroll).flex_1().min_h(0).overflow_y_scrollbar().p(16).gap(2)
      .children(this.sessions.map((s, i) => this.list.row(t, `session-${i}`, h_flex().id(`range-all-${i}`).flex_none().h(48).px(8).gap(12).items_center().rounded(RADIUS.control).cursor_pointer().hover(lift(t)).active(sink)
        .when(s === this.session, (el) => el.bg(t.selected)).on_click((_e, cx) => this.show(s, cx))
        .child(v_flex().flex_1().min_w(0)
          .child(div().truncate().font_medium().child(s.name))
          .child(div().truncate().text_size(TEXT.meta).text_color(t.dim).child(`${base(s.folder) || "no folder"} · ${ago(s.at, Date.now())}`)))
        .child(div().flex_none().text_size(TEXT.meta).text_color(t.dim).child(plural(s.commands, "command"))))));
  }

  tapeRow(t, got, room) {
    const { commands } = got, bars = tape(commands, this.off, room);
    return v_flex().id("range-tape").flex_none().gap(4).p(12).rounded(RADIUS.card).bg(t.surface)
      .child(h_flex().h(48).items_end().gap(1).children(bars.map((b, i) => {
        const on = this.at >= b.from && this.at <= b.to, hue = b.freed ? t.done : b.verdict === "none" ? t.border : this.hue(t, b.verdict);
        const at = barTarget(commands, b);
        return div().id(`range-tick-${i}`).flex_1().min_w(2).h_full().flex().items_end().cursor_pointer().rounded(RADIUS.mark).when(on, (el) => el.bg(t.selected)).hover(lift(t)).active(sink)
          .tooltip(`${b.from === b.to ? `Command ${b.from + 1}` : `Commands ${b.from + 1} to ${b.to + 1}`}: ${oneLine(commands[at].cmd, 60)}`)
          .on_click((_e, cx) => this.go(at, cx))
          .child(div().w_full().h(BAR[b.freed ? "tip" : b.verdict]).rounded_t(RADIUS.mark).bg(hue));
      })))
      .child(h_flex().justify_between().gap(12).text_size(TEXT.meta).text_color(t.dim).child(div().flex_none().child("Start"))
        .child(div().min_w(0).truncate().child("Tall bars: a guard spoke up")).child(div().flex_none().child("End")));
  }

  // A command in the terminal's font, the words the guard named lit.
  code(t, c, hit, hue) {
    const { lines, more } = words(c.cmd, hit?.found ?? [], hit ? meaning(hit).mark : null, this.full);
    const word = (w) => div().flex_none().max_w("100%").when(w.on, (el) => el.px(4).rounded(RADIUS.mark).bg(`${hue}33`).text_color(t.foreground).font_semibold()).child(w.text);
    return v_flex().id("range-command").flex_none().gap(2).p(12).rounded(RADIUS.control).bg(t.background).border_l(3).border_color(hue).font_family(settings().font_family ?? "monospace").text_size(TEXT.mono)
      .children(lines.map((l) => h_flex().flex_wrap().gap_x(8).gap_y(2).min_h(18).children(l.map(word))))
      .children(more ? [plain(t, "range-more-words", "Show all of it", (_e, cx) => { this.full = true; cx.notify(); }, true, true)] : [])
      .children(c.cut && !more ? [div().text_color(t.dim).child("The rest of this command is in the session.")] : []);
  }

  card(t, got) {
    const { commands } = got, c = commands[this.at], verdict = verdictOf(c, this.off), hits = heard(c, this.off), hit = hits[0] ?? c.hits[0] ?? null;
    const hue = verdict === "none" ? t.done : this.hue(t, verdict), kept = this.calls[callKey(got.session, c)]?.call, back = backThen(c, verdict);
    const near = (i) => div().h(18).truncate().px(12).font_family(settings().font_family ?? "monospace").text_size(TEXT.mono).text_color(t.dim).child(commands[i] ? oneLine(commands[i].cmd) : "");
    const chip = (id, label, which) => reach(h_flex().id(id).h(28).px(12).flex_none().items_center().rounded(RADIUS.pill).border_1().border_color(kept === which ? t.foreground : t.border).when(kept === which, (el) => el.bg(t.selected)).cursor_pointer().hover(lift(t)).active(sink).on_click((_e, cx) => this.call(which, cx)), t, id, label);
    const hush = hit && !this.off.has(hit.guard);
    return v_flex().id("range-card").flex_1().min_w(0).gap(12).p(16).rounded(RADIUS.card).bg(t.surface)
      .child(h_flex().gap(8).items_center().child(this.badge(t, verdict)).child(div().flex_1()).child(div().flex_none().text_size(TEXT.meta).text_color(t.dim).child(`Command ${this.at + 1} of ${commands.length}`)))
      .child(v_flex().gap(4).child(near(this.at - 1)).child(this.code(t, c, hit, hue)).child(near(this.at + 1)))
      .children(hit ? this.reasons(t, c, hits.length ? hits : [hit], hits.length === 0) : [div().text_color(t.dim).child("No guard had anything to say about this one.")])
      .child(div().id("range-then").text_size(TEXT.meta).when(back.odd, (el) => el.px(12).py(8).rounded(RADIUS.control).bg(`${t.needs ?? t.accent}1f`).text_color(t.foreground)).when(!back.odd, (el) => el.text_color(t.dim)).child(back.odd ? `${back.says} Is this stop a mistake?` : back.says))
      .children(hit ? [h_flex().gap(8).flex_wrap().items_center().child(chip("range-good", "Good call", "good")).child(chip("range-bad", "Bad call", "bad")).child(div().flex_1())
        .children(spokenAt(commands).length > 1 ? [plain(t, "range-next", "Next", (_e, cx) => this.next(cx))] : [])] : [])
      .children(hit ? [h_flex().gap(4).flex_wrap()
        .child(plain(t, "range-said", this.said ? "Hide the guard's words" : "What the guard said", (_e, cx) => { this.said = !this.said; cx.notify(); }, true, true))
        .children(hush ? [plain(t, "range-hush", `Look without ${hit.guard}`, (_e, cx) => { this.off.add(hit.guard); cx.notify(); }, true, true)] : [])] : [])
      .children(this.said && hit ? [div().id("range-words").max_h(220).overflow_y_scrollbar().p(12).rounded(RADIUS.control).bg(t.background).font_family(settings().font_family ?? "monospace").text_size(TEXT.mono).text_color(t.dim)
        .children((hits.length ? hits : [hit]).map((h) => div().pb(8).child(h.text || "It left no words.")))] : []);
  }

  // What it means, once a guard: the first in full, the others in a line.
  reasons(t, c, hits, silenced) {
    const [first, ...more] = hits, m = meaning(first);
    return [v_flex().id("range-why").gap(4)
      .child(div().text_size(TEXT.title).font_semibold().child(m.why))
      .children(silenced ? [div().text_color(t.done).child(`Without ${first.guard}, this runs.`)] : m.fix ? [div().text_color(t.muted).child(m.fix)] : [])
      .child(div().text_size(TEXT.meta).text_color(t.dim).child(first.guard))
      .children(more.map((h) => div().pt(4).text_size(TEXT.meta).text_color(t.muted).child(`Also ${h.guard}: ${meaning(h).why}`)))];
  }

  spoke(t, got) {
    const { commands } = got, places = spokenAt(commands);
    const row = (i) => {
      const c = commands[i], v = verdictOf(c, this.off), kept = this.calls[callKey(got.session, c)]?.call, id = `cmd-${i}`;
      return this.list.row(t, id, h_flex().id(`range-row-${i}`).h(32).px(8).gap(8).flex_none().items_center().rounded(RADIUS.control).cursor_pointer().when(i === this.at, (el) => el.bg(t.selected)).hover(lift(t)).active(sink).on_click((_e, cx) => this.go(i, cx))
        .child(div().size(8).flex_none().rounded(RADIUS.pill).bg(v === "none" ? t.done : this.hue(t, v)))
        .child(div().flex_1().min_w(0).truncate().font_family(settings().font_family ?? "monospace").text_size(TEXT.mono).child(oneLine(c.cmd)))
        .child(div().flex_none().text_size(TEXT.meta).text_color(t.dim).child(kept ? { good: "Good call", bad: "Bad call" }[kept] : { stop: "Stopped", ask: "Asks", tip: "Tip", none: "Runs" }[v])));
    };
    return v_flex().id("range-spoke").min_w(0).gap(2).child(div().px(8).pb(4).font_semibold().child("Where guards spoke up")).children(places.map(row));
  }

  note(t, id, text, more = []) { return h_flex().id(id).flex_none().gap(8).flex_wrap().items_center().px(12).py(8).rounded(RADIUS.control).bg(t.raised).text_size(TEXT.meta).child(div().min_w(0).child(text)).children(more); }

  empty(t) {
    if (this.sessions && !this.session) {
      return quiet(div, t, { id: "range-none", title: "No old sessions here yet.", hint: "Guard Range replays Claude Code sessions that ran commands. They show up here on their own.", action: { label: "Look again", onClick: (cx) => this.reads.start(cx) } });
    }
    return (this.sessions ? this.replaying : this.reads).pane(t) ?? div();
  }

  render(_cx) {
    this.list.start(this.picking ? "sessions" : this.session?.path ?? "");
    const t = theme(), got = this.got(), zoom = settings().zoom || 1;
    const width = (this.width ?? 1000) / zoom, fits = widthFits(width, CUTS, this.fits); // before the rows: they draw by it
    if (this.width) this.fits = fits;
    const root = v_flex().id("astrolabe-range").size_full().min_h(0).overflow_hidden().bg(t.background).text_color(t.foreground).text_size(TEXT.body)
      .on_size_change(({ width }, cx) => { if (width !== this.width) { this.width = width; cx.notify(); } }).children(this.rows(t));
    if (this.picking && this.sessions) return root.child(this.sessionList(t));
    if (!got) return root.child(this.empty(t));
    if (!got.commands.length) return root.child(quiet(div, t, { id: "range-quiet", title: "This session ran no commands." }));
    const n = tally(got.commands, this.off), freed = tally(got.commands);
    const off = [...this.off], without = off.length && freed.stop - n.stop;
    const card = this.card(t, got), spoke = spokenAt(got.commands).length ? this.spoke(t, got) : null;
    const list = this.writes.line(t);
    return root.child(this.list.area(v_flex().id("range-page")).track_scroll(this.scroll).flex_1().min_h(0).overflow_y_scrollbar().p(16).gap(16)
      .child(v_flex().flex_none().gap(4).child(div().id("range-title").text_size(TEXT.title).font_semibold().child(headline(n))).child(div().id("range-sub").text_color(t.dim).child(subline(this.session.name, got.commands, n))))
      .children(this.trouble ? [this.note(t, "range-trouble", this.trouble)] : [])
      .children(list ? [list] : [])
      .children(off.length ? [this.note(t, "range-off", `Without ${off.join(" and ")}: ${without ? `${plural(without, "stop")} fewer here.` : "the stops stay the same here."} Only this view changes, not the guard.`,
        [plain(t, "range-on", "Put it back", (_e, cx) => { this.off.clear(); cx.notify(); }, false, true)])] : [])
      .child(this.tapeRow(t, got, Math.floor((width - 56) / 4)))
      .child(fits.beside ? h_flex().flex_none().items_start().gap(16).child(card).children(spoke ? [spoke.w(300).flex_none()] : []) : v_flex().flex_none().gap(16).child(card.flex_none()).children(spoke ? [spoke] : []))
      .child(this.foot(t, got)));
  }

  // What the answer leaves out, so a quiet session isn't read as a safe one.
  foot(t, got) {
    const says = [
      `${plural(got.guards.length, "guard")} answered as set up today.`,
      got.satOut.length && `${got.satOut.length} sat out: they judge your branch and files as they are now, not as they were.`,
      got.gone && `${plural(got.gone, "folder")} from this session ${got.gone === 1 ? "is" : "are"} gone, so some answers may differ.`,
      got.trouble && `${plural(got.trouble, "command")} got no answer.`,
      got.leftOut && `Only the last ${got.commands.length} commands are shown; ${got.leftOut} came before.`,
    ].filter(Boolean).join(" ");
    return div().id("range-foot").flex_none().text_size(TEXT.meta).text_color(t.dim).when(got.satOut.length > 0, (el) => el.tooltip(`Sat out: ${got.satOut.join(", ")}`)).child(says);
  }
}
