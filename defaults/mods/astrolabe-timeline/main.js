// FORK(session-timeline): the Timeline pane. What the person asked an agent session (Claude Code,
// Pi, Antigravity, Codex, or Astrolabe Relay), live: expandable rows with reply summaries, touched
// files, commits, errors, duration, filter pills, Copy, PRs/issues, and compactions. Herdr draws
// the list (`sessionTimeline` from `herdr-native`) and reads the source in Rust, so no raw
// transcript text passes through this mod.
//
// Recap (on demand, uses the model): pipes Rust's bounded, sanitized digest of the session
// (`<app home>/astrolabe/recaps/<session>.digest.txt`, <= 48 KB) to tool-less `claude -p`, or runs
// the command in `timeline.json`. Saves the answer under `<app home>/astrolabe/recaps/` and pins
// the lead line and bullets above the list; Herdr marks how many asks came after it. Busy, Stop,
// errors and Try again are the shared button's (actions.js); closing the pane stops a recap too.
//
// Open it with `pane.split {direction, pane, mod: "astrolabe-timeline", props: {agent?, session?, on?, folder?}}`;
// the tab row's Timeline toggle does.
import { View, div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { sessionTimeline } from "herdr-native";
import { agents, appHome, props, readTextFile, run, terminals, theme, writeTextFile } from "herdr";
import {
  agentName, blocker, configPath, digestFile, parseConfig, parseRecap,
  readAnswer, readRecord, recapFiles, recapFolder, recapPlan, sessionOf, sourceOf, terminalOf, utcOffsetMinutes, wantsDigest, withoutImages,
} from "./timeline.js";
import { actions, commands, failure } from "./actions.js";
import { TEXT, RADIUS, dim, dimMore } from "./tokens.js";

// A command of your own may take minutes: the model may read the whole session.
const RECAP_TIMEOUT = 600000;

export default class Timeline extends View {
  init(_props, cx) {
    commands(cx); // Tab and ⌘. reach it from the start
    this.session = null; // whose record is loaded
    this.record = null; // { at, lead, items }
    // One recap for each session, so one that runs holds up no other.
    this.recaps = actions({
      id: "timeline-recap", label: "Recap", doing: "Recapping", done: "Recapped", limit: RECAP_TIMEOUT,
      stopped: "Nothing was saved.", failed: "The recap didn't run.", run: (go, ask) => this.recap(go, ask),
    });
    this.loads = 0; // bumps with each load and each saved recap, so an older read can't land late
  }

  // Loads the session's saved recap once per session shown.
  load(session, cx) {
    if (this.session === session) return;
    this.session = session;
    this.record = null;
    const load = ++this.loads;
    if (!session) return;
    cx.spawn(async (cx) => {
      const text = await readTextFile(recapFiles(appHome(), session).record).catch(() => null);
      if (this.loads !== load) return;
      this.record = text == null ? null : readRecord(text);
      cx.notify();
    });
  }

  async recap(go, { transcript, session, folder }) {
    const config = parseConfig(await readTextFile(configPath(appHome())));
    if (config.error) throw failure(config.error);
    let digest = null;
    if (wantsDigest(transcript, config.argv)) {
      digest = await loadOwnedFile(digestFile(appHome(), session));
      if (!digest) throw failure("Still reading this session. Try again in a moment.");
    }
    const plan = recapPlan({ source: transcript, session, argv: config.argv, digest });
    const at = Date.now();
    const out = await go.must(plan.argv[0], plan.argv.slice(1), {
      cwd: recapFolder(plan, folder),
      ...(plan.stdin != null ? { stdin: plan.stdin } : {}),
    }, "The recap command failed.");
    const answer = readAnswer(out.stdout);
    const card = parseRecap(answer);
    if (!card) throw failure("The recap command printed nothing to show.", out.stderr.trim());
    go.commit();
    const files = recapFiles(appHome(), session);
    const record = { at, ...card };
    try {
      await save(files.full, withoutImages(answer));
      await save(files.record, `${JSON.stringify(record, null, 2)}\n`);
    } catch (e) { throw failure("The recap ran, but couldn't be saved.", String(e?.message ?? e)); }
    if (this.session === session) { this.record = record; this.loads++; }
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
    const recap = session ? this.recaps.of(session) : null;
    const line = recap?.line(t) ?? null;
    const head = h_flex().id("timeline-head").h(44).flex_none().px(16).gap(8).items_center().border_b(1).border_color(t.border)
      .child(div().flex_1().min_w(0).truncate().text_size(TEXT.body).font_medium().child(agentName(agent, address ?? propSession)))
      .when(!stop, (el) => el.child(h_flex().flex_none().gap(8).items_center().text_size(TEXT.meta).text_color(t.done)
        .child(div().size(6).rounded(RADIUS.pill).bg(t.done)).child("Live")))
      .when(recap !== null && recap.state !== "failed", (el) => el.child(recap.button(t, { label: this.record ? "Recap again" : "Recap", args: [{ transcript: path, session, folder }] })));
    const root = v_flex().id("astrolabe-timeline").size_full().min_h(0).overflow_hidden().bg(t.background).text_color(t.foreground).child(head);
    if (stop) {
      return root.child(v_flex().id("timeline-empty").p(16).gap(8).text_size(TEXT.meta)
        .child(div().text_size(TEXT.body).font_medium().child(stop.title))
        .child(div().text_color(t.dim).child(stop.body)));
    }
    let list = sessionTimeline(path, utcOffsetMinutes());
    if (this.record) list = list.since(this.record.at).child(this.card(t, session, address ?? propSession));
    return root
      .when(line !== null, (el) => el.child(div().id("timeline-recap-says").flex_none().px(16).py(8).border_b(1).border_color(t.border).child(line)))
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
