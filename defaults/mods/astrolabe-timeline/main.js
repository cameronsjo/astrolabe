// FORK(session-timeline): the Timeline pane. What the person asked an agent session (Claude Code,
// Pi, Antigravity, Codex, or Astrolabe Relay), live: expandable rows with reply summaries, touched
// files, commits, errors, duration, filter pills, Copy, PRs/issues, and compactions. Herdr draws
// the list (`sessionTimeline` from `herdr-native`) and reads the source in Rust, so no raw
// transcript text passes through this mod.
//
// Recap (on demand, uses the model): pipes Rust's bounded, sanitized digest of the session
// (`<app home>/astrolabe/recaps/<session>.digest.txt`, <= 48 KB) to tool-less `claude -p`, or runs
// the command in `timeline.json`. Saves the answer under `<app home>/astrolabe/recaps/` and draws it
// on a page of its own (recaplook.js), the other of the pane's two tabs; Herdr counts how many asks
// came after it. Busy, Stop, errors and Try again are the shared button's (actions.js); closing the
// pane stops a recap too.
//
// Open it with `pane.split {direction, pane, mod: "astrolabe-timeline", props: {agent?, session?, on?, folder?}}`;
// the tab row's Timeline toggle does.
import { View, div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { sessionTimeline } from "herdr-native";
import { agents, appHome, props, readTextFile, run, terminals, theme, writeTextFile } from "herdr";
import {
  agentName, blocker, configPath, digestFile, parseConfig, parseRecap,
  readAnswer, readRecord, recapFiles, recapFolder, recapPlan, sessionOf, sourceOf, terminalOf, utcOffsetMinutes, wantsDigest, withoutImages, writerOf,
} from "./timeline.js";
import { actions, commands, failure } from "./actions.js";
import { recapBar, recapPage, tabBar } from "./recaplook.js";
import { headRow, paneName, toolRow } from "./toolbar.js";
import { TEXT, RADIUS } from "./tokens.js";

// A command of your own may take minutes: the model may read the whole session.
const RECAP_TIMEOUT = 600000;

export default class Timeline extends View {
  init(_props, cx) {
    commands(cx); // Tab and ⌘. reach it from the start
    this.session = null; // whose record is loaded
    this.record = null; // { at, by, lead, items }
    this.loading = false; // its record is being read, so which tab to open on isn't known yet
    this.tabs = new Map(); // session → the tab the person chose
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
    this.loading = Boolean(session);
    if (!session) return;
    cx.spawn(async (cx) => {
      const text = await readTextFile(recapFiles(appHome(), session).record).catch(() => null);
      if (this.loads !== load) return;
      this.loading = false;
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
    const record = { at, by: writerOf(plan.argv), ...card };
    try {
      await save(files.full, withoutImages(answer));
      await save(files.record, `${JSON.stringify(record, null, 2)}\n`);
    } catch (e) { throw failure("The recap ran, but couldn't be saved.", String(e?.message ?? e)); }
    if (this.session === session) { this.record = record; this.loading = false; this.loads++; }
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
    const name = agentName(agent, address ?? propSession);
    const root = v_flex().id("astrolabe-timeline").size_full().min_h(0).overflow_hidden().bg(t.surface ?? t.background).text_color(t.foreground);
    const title = (which) => headRow(t, "timeline-title").children(paneName(t, "Timeline", which));
    if (stop) {
      return root.child(title(name)).child(v_flex().id("timeline-empty").p(16).gap(8).text_size(TEXT.meta)
        .child(div().text_size(TEXT.body).font_medium().child(stop.title))
        .child(div().text_color(t.dim).child(stop.body)));
    }
    // A saved recap is what the pane opens on, until the person picks a tab.
    // A source with no session key has nowhere to keep a recap: it is only a list.
    const tab = !session ? "timeline" : this.tabs.get(session) ?? (this.loading ? null : this.record ? "recap" : "timeline");
    const recap = session ? this.recaps.of(session) : null;
    const bar = recap && tabBar(t, { tab, state: recap.busy() ? "busy" : recap.state === "failed" ? "failed" : "", pick: (next, cx) => { this.tabs.set(session, next); cx.notify(); } });
    if (tab === "recap") {
      return root.child(bar)
        .child(recapBar(t, {
          since: sessionTimeline(path, utcOffsetMinutes()).since(this.record?.at ?? 0),
          button: () => recap.state === "failed" ? null : recap.button(t, { primary: !this.record, small: true, label: this.record ? "Update" : "Recap this session", args: [{ transcript: path, session, folder }] }),
          // A run's time and Stop need the room.
          openFull: this.record && !recap.busy() ? () => this.openFull(session, address ?? propSession) : null,
        }))
        .child(recapPage(t, {
          record: this.record, name, now: Date.now(), offset: utcOffsetMinutes(), line: recap.line(t),
          openLink: (url) => { if (/^https:\/\//.test(url)) run("browser.open", { url, place: "right" }); },
        }));
    }
    // With no recap to keep there is one thing to see, so its name stands where the tabs would.
    return root.child(recap !== null ? bar : title(name)).when(tab !== null, (el) => el
      .child(toolRow(t, "timeline-head")
        .child(div().flex_none().child("Everything you asked"))
        .child(div().flex_1().min_w(0).truncate().text_color(t.dim).child(recap !== null ? name : ""))
        .child(h_flex().flex_none().gap(8).items_center().text_color(t.done)
          .child(div().size(6).rounded(RADIUS.pill).bg(t.done)).child("Live")))
      .child(div().flex_1().min_h(0).child(sessionTimeline(path, utcOffsetMinutes()))));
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
