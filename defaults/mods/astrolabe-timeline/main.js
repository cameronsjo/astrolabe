// FORK(session-timeline): the Timeline pane. What the person asked one Claude Code session, live:
// one row per message, the PRs and issues each made, and compactions. Herdr draws the list
// (`sessionTimeline` from `herdr-native`) and reads the transcript in Rust, so no transcript text
// passes through this mod. This mod draws the header and finds the transcript: the agent
// terminal's `transcript_path` label (timeline.js).
//
// Recap (on demand, uses the model): runs the recap command (timeline.js `parseConfig`) on a
// throwaway copy of the session, saves its answer under `<app home>/astrolabe/recaps/`, and pins
// the lead line and bullets above the list; Herdr marks how many asks came after it.
//
// Open it with `pane.split {direction, pane, mod: "astrolabe-timeline", props: {agent, on?, folder?}}`;
// the tab row's Timeline toggle does.
import { View, div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { sessionTimeline } from "herdr-native";
import { agents, appHome, exec, props, readTextFile, run, terminals, theme, writeTextFile } from "herdr";
import {
  agentName, blocker, configPath, fillArgv, withoutImages, parseConfig, parseRecap, readRecord, recapFiles, sessionOf, terminalOf,
  transcriptOf, utcOffsetMinutes,
} from "./timeline.js";
import { TEXT, RADIUS, dim, dimMore } from "./tokens.js";

// The recap command may take minutes: the model reads the whole session.
const RECAP_TIMEOUT = 600000;

export default class Timeline extends View {
  init() {
    this.session = null; // whose record is loaded
    this.record = null; // { at, lead, items }
    this.running = null; // the session a recap runs for
    this.error = null;
    this.loads = 0; // bumps with each load and each saved recap, so an older read can't land late
  }

  // Loads the session's saved recap once per session shown.
  load(session, cx) {
    if (this.session === session) return;
    this.session = session;
    this.record = null;
    this.error = null;
    const load = ++this.loads;
    if (!session) return;
    cx.spawn(async (cx) => {
      const text = await readTextFile(recapFiles(appHome(), session).record).catch(() => null);
      if (this.loads !== load) return;
      this.record = text == null ? null : readRecord(text);
      cx.notify();
    });
  }

  recap(cx, { transcript, session, folder }) {
    if (this.running) return;
    this.running = session;
    this.error = null;
    cx.notify();
    cx.spawn(async (cx) => {
      try {
        // Only the session still shown hears how its recap went.
        const fail = (text) => { if (this.session === session) this.error = text; };
        const config = parseConfig(await readTextFile(configPath(appHome())));
        if (config.error) { fail(config.error); return; }
        const argv = fillArgv(config.argv, { transcript, session });
        const at = Date.now();
        const res = await exec(argv[0], argv.slice(1), { cwd: folder ?? undefined, timeout: RECAP_TIMEOUT });
        if (res.code !== 0) { fail(`The recap command failed: ${short(res.stderr || res.stdout) || `exit ${res.code}`}`); return; }
        const card = parseRecap(res.stdout);
        if (!card) { fail("The recap command printed nothing to show."); return; }
        const files = recapFiles(appHome(), session);
        await save(files.full, withoutImages(res.stdout));
        const record = { at, ...card };
        await save(files.record, `${JSON.stringify(record, null, 2)}\n`);
        if (this.session === session) { this.record = record; this.loads++; }
      } catch (e) {
        if (this.session === session) this.error = `The recap didn't run: ${short(e?.message ?? e)}`;
      } finally {
        this.running = null;
        cx.notify();
      }
    });
  }

  openFull(session, agent) {
    run("pane.split", { direction: "down", mod: "astrolabe-doc", props: { bare: true, file: recapFiles(appHome(), session).full, agent } });
  }

  render(cx) {
    const p = props() ?? {};
    const t = theme();
    const address = typeof p.agent === "string" && p.agent ? p.agent : null;
    const agent = address ? agents().find((a) => a.address === address) ?? null : null;
    const path = transcriptOf(terminalOf(terminals(), address));
    const stop = blocker({ agent, on: typeof p.on === "string" && p.on ? p.on : null, path });
    const session = stop ? null : sessionOf(path);
    this.load(session, cx);
    // A recap runs for one session at a time; another session's button waits with it.
    const busy = Boolean(this.running);
    const mine = this.running === session;
    const head = h_flex().id("timeline-head").h(44).flex_none().px(16).gap(8).items_center().border_b(1).border_color(t.border)
      .child(div().flex_1().min_w(0).truncate().text_size(TEXT.body).font_medium().child(agentName(agent, address)))
      .when(!stop, (el) => el.child(h_flex().flex_none().gap(8).items_center().text_size(TEXT.meta).text_color(t.done)
        .child(div().size(6).rounded(RADIUS.pill).bg(t.done)).child("Live")))
      .when(Boolean(session), (el) => el.child(h_flex().id("timeline-recap").flex_none().h(24).px(8).items_center().rounded(RADIUS.control)
        .border_1().border_color(t.border).text_size(TEXT.meta).font_medium().text_color(t.foreground)
        .when(busy, (b) => b.opacity(0.6))
        .when(!busy, (b) => b.cursor_pointer().hover(dim).active(dimMore)
          .on_click((_e, cx) => this.recap(cx, { transcript: path, session, folder: typeof p.folder === "string" && p.folder ? p.folder : null })))
        .child(mine ? "Recapping…" : this.record ? "Recap again" : "Recap")));
    const root = v_flex().id("astrolabe-timeline").size_full().min_h(0).overflow_hidden().bg(t.background).text_color(t.foreground).child(head);
    if (stop) {
      return root.child(v_flex().id("timeline-empty").p(16).gap(8).text_size(TEXT.meta)
        .child(div().text_size(TEXT.body).font_medium().child(stop.title))
        .child(div().text_color(t.dim).child(stop.body)));
    }
    let list = sessionTimeline(path, utcOffsetMinutes());
    if (this.record) list = list.since(this.record.at).child(this.card(t, session, address));
    return root
      .when(Boolean(this.error), (el) => el.child(div().id("timeline-error").flex_none().px(16).py(8).text_size(TEXT.meta).text_color(t.blocked).child(this.error)))
      .child(div().flex_1().min_h(0).child(list));
  }

  // The recap card's body; Herdr draws its frame and the "Recap · HH:MM" line.
  card(t, session, agent) {
    const r = this.record;
    return v_flex().gap(8)
      .child(div().text_size(TEXT.body).font_semibold().child(r.lead))
      .when(r.items.length > 0, (el) => el.child(v_flex().gap(2).text_size(TEXT.meta).children(r.items.map((i, n) =>
        h_flex().id(`timeline-recap-item-${n}`).gap(8).items_start()
          .child(div().flex_none().text_color(t.dim).child("•"))
          .child(div().flex_1().min_w(0).child(i.label ? `${i.label}: ${i.text}` : i.text))))))
      .child(div().id("timeline-recap-open").text_size(TEXT.meta).text_color(t.muted).cursor_pointer().hover(dim).active(dimMore)
        .on_click(() => this.openFull(session, agent)).child("Open full recap"));
  }
}

// Writes `text` over whatever is there now (compare-and-set against the current text).
async function save(file, text) {
  const now = await readTextFile(file).catch(() => null);
  await writeTextFile(file, text, now);
}

const short = (s) => String(s ?? "").replace(/\s+/g, " ").trim().slice(0, 160);
