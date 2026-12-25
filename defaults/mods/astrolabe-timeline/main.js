// FORK(session-timeline): the Timeline pane. What the person asked an agent session (Claude Code,
// Pi, Antigravity, Codex, or Astrolabe Relay), live: expandable rows with reply summaries, touched
// files, commits, errors, duration, filter pills, Copy, PRs/issues, and compactions. Herdr draws
// the list (`sessionTimeline` from `herdr-native`) and reads the source in Rust, so no raw
// transcript text passes through this mod.
//
// Recap (on demand, uses the model): pipes Rust's bounded, sanitized digest of the session
// (`<app home>/astrolabe/recaps/<session>.digest.txt`, <= 48 KB) to tool-less `claude -p`, or runs
// the command in `timeline.json`. Saves the answer under `<app home>/astrolabe/recaps/` and pins
// the lead line and bullets above the list; Herdr marks how many asks came after it. Stop, or
// closing the pane, ends the command and its process group.
//
// Open it with `pane.split {direction, pane, mod: "astrolabe-timeline", props: {agent?, session?, on?, folder?}}`;
// the tab row's Timeline toggle does.
import { View, div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { sessionTimeline } from "herdr-native";
import { agents, appHome, execStoppable, props, readTextFile, run, terminals, theme, writeTextFile } from "herdr";
import {
  agentName, blocker, configPath, digestFile, parseConfig, parseRecap,
  readAnswer, readRecord, recapFiles, recapFolder, recapPlan, sessionOf, sourceOf, terminalOf, utcOffsetMinutes, wantsDigest, withoutImages,
} from "./timeline.js";
import { TEXT, RADIUS, dim, dimMore } from "./tokens.js";

// A command of your own may take minutes: the model may read the whole session.
const RECAP_TIMEOUT = 600000;

export default class Timeline extends View {
  init() {
    this.session = null; // whose record is loaded
    this.record = null; // { at, lead, items }
    this.runs = new Map(); // session → { command, stopped, saving }: the recap running for it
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
    if (this.runs.has(session)) return;
    const run = { command: null, stopped: false, saving: false };
    this.runs.set(session, run);
    this.error = null;
    cx.notify();
    cx.spawn(async (cx) => {
      try {
        // Only the session still shown hears how its recap went.
        const fail = (text) => { if (!run.stopped && this.session === session) this.error = text; };
        const config = parseConfig(await readTextFile(configPath(appHome())));
        if (config.error) { fail(config.error); return; }
        let digest = null;
        if (wantsDigest(transcript, config.argv)) {
          digest = await loadOwnedFile(digestFile(appHome(), session));
          if (!digest) {
            fail("Still reading this session. Try Recap again in a moment.");
            return;
          }
        }
        const plan = recapPlan({ source: transcript, session, argv: config.argv, digest });
        if (run.stopped) return;
        const at = Date.now();
        run.command = execStoppable(plan.argv[0], plan.argv.slice(1), {
          cwd: recapFolder(plan, folder),
          timeout: RECAP_TIMEOUT,
          ...(plan.stdin != null ? { stdin: plan.stdin } : {}),
        });
        const res = await run.command;
        if (run.stopped) return;
        // Nothing left to stop. The session stays taken, or a second recap could mix its files with these.
        run.saving = true;
        cx.notify();
        if (res.code !== 0) { fail(`The recap command failed: ${short(res.stderr || res.stdout) || `exit ${res.code}`}`); return; }
        const answer = readAnswer(res.stdout);
        const card = parseRecap(answer);
        if (!card) { fail("The recap command printed nothing to show."); return; }
        const files = recapFiles(appHome(), session);
        await save(files.full, withoutImages(answer));
        const record = { at, ...card };
        await save(files.record, `${JSON.stringify(record, null, 2)}\n`);
        if (this.session === session) { this.record = record; this.loads++; }
      } catch (e) {
        if (!run.stopped && this.session === session) this.error = `The recap didn't run: ${short(e?.message ?? e)}`;
      } finally {
        if (this.runs.get(session) === run) this.runs.delete(session);
        cx.notify();
      }
    });
  }

  // Ends the session's recap. The button is free at once; a late answer is dropped.
  stop(session) {
    const run = this.runs.get(session);
    if (!run || run.saving) return;
    run.stopped = true;
    this.runs.delete(session);
    run.command?.cancel();
  }

  // A closed pane can't show or save an answer, so its recaps stop too.
  async close() {
    for (const session of [...this.runs.keys()]) this.stop(session);
  }

  openFull(session, agent) {
    run("pane.split", { direction: "down", mod: "astrolabe-doc", props: { bare: true, file: recapFiles(appHome(), session).full, agent } });
  }

  render(cx) {
    const p = props() ?? {};
    const t = theme();
    const address = typeof p.agent === "string" && p.agent ? p.agent : null;
    const propSession = typeof p.session === "string" && p.session ? p.session : null;
    const agent = address ? agents().find((a) => a.address === address) ?? null : null;
    const terminal = terminalOf(terminals(), address);
    const folder = typeof p.folder === "string" && p.folder ? p.folder : null;
    const cwd = folder ?? (typeof terminal?.cwd === "string" && terminal.cwd ? terminal.cwd : null);
    const path = sourceOf({ props: p, agent, terminal, cwd });
    const subject = agent ?? (propSession ? { address: propSession } : null);
    const stop = blocker({ agent: subject, on: typeof p.on === "string" && p.on ? p.on : null, path });
    const session = stop ? null : sessionOf(path);
    this.load(session, cx);
    const running = this.runs.get(session);
    const button = (id, label, act) => h_flex().id(id).flex_none().h(24).px(8).items_center().rounded(RADIUS.control)
      .border_1().border_color(t.border).text_size(TEXT.meta).font_medium().text_color(t.foreground)
      .cursor_pointer().hover(dim).active(dimMore).on_click(act).child(label);
    const head = h_flex().id("timeline-head").h(44).flex_none().px(16).gap(8).items_center().border_b(1).border_color(t.border)
      .child(div().flex_1().min_w(0).truncate().text_size(TEXT.body).font_medium().child(agentName(agent, address ?? propSession)))
      .when(!stop, (el) => el.child(h_flex().flex_none().gap(8).items_center().text_size(TEXT.meta).text_color(t.done)
        .child(div().size(6).rounded(RADIUS.pill).bg(t.done)).child("Live")))
      .when(Boolean(running), (el) => el.child(div().flex_none().text_size(TEXT.meta).text_color(t.muted).child("Recapping…")))
      .when(Boolean(running) && !running.saving, (el) => el.child(button("timeline-recap-stop", "Stop", (_e, cx) => { this.stop(session); cx.notify(); })))
      .when(Boolean(session) && !running, (el) => el.child(button("timeline-recap", this.record ? "Recap again" : "Recap",
        (_e, cx) => this.recap(cx, { transcript: path, session, folder }))));
    const root = v_flex().id("astrolabe-timeline").size_full().min_h(0).overflow_hidden().bg(t.background).text_color(t.foreground).child(head);
    if (stop) {
      return root.child(v_flex().id("timeline-empty").p(16).gap(8).text_size(TEXT.meta)
        .child(div().text_size(TEXT.body).font_medium().child(stop.title))
        .child(div().text_color(t.dim).child(stop.body)));
    }
    let list = sessionTimeline(path, utcOffsetMinutes());
    if (this.record) list = list.since(this.record.at).child(this.card(t, session, address ?? propSession));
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

// Reads one of this mod's own files under `<app home>/astrolabe/recaps/`.
async function loadOwnedFile(file) {
  return readTextFile(file).catch(() => null);
}

// Writes `text` over whatever is there now (compare-and-set against the current text).
async function save(file, text) {
  const now = await loadOwnedFile(file);
  await writeTextFile(file, text, now);
}

const short = (s) => String(s ?? "").replace(/\s+/g, " ").trim().slice(0, 160);
