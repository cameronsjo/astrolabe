// FORK(astrolabe-trouble): crashed, stalled and offline states (Linear CAM-2391).
//
// Two kinds of copy:
// - the background copy (src/window/fork_mods.rs, on every layout) watches agents(), panes(),
//   terminals() and machines(), publishes shared "astrolabe.trouble" (trouble.js), shows or hides the astrolabe
//   layout's `trouble-banner` block, and owns three commands:
//     astrolabe-trouble.restart:<pane>   a crashed Claude Code picks up where it left off (--continue)
//                                        in a new tab in its folder, with the flags the app started
//                                        it with; once per crash
//     astrolabe-trouble.dismiss:<pane>   forgets a crash
//     astrolabe-trouble.retry:<machine>  asks the cores again about an offline machine
// - the banner block (`part: "banner"`) draws the offline banner, and its Try again asks the cores
//   once more. It reads no commands.
// Nothing here approves or denies, and nothing is typed into a terminal: a restart is a new tab.

import { View, div } from "gpui-kit";
import { h_flex } from "gpui-base";
import { agents, checking, hc, layout, machines, nextCommand, notify, panes, props, run, setShared, shared, terminals, theme } from "herdr";
import { bannerText, commandOf, offline, resumeArgv, track } from "./trouble.js";
import { action, commands, failure, plain } from "astrolabe/actions.js";
import { TEXT, RADIUS } from "astrolabe/tokens.js";

const KEY = "astrolabe.trouble";
const BANNER = "trouble-banner";
// How often the background copy looks. A crash shows within this; agents() is in memory, so a look is cheap.
const LOOK_MS = 2000;
// How long a machine that answered may take to show here again before the banner says it didn't.
const SETTLE_MS = 6000;

function find(node, id) {
  if (node?.id === id) return node;
  for (const child of node?.children ?? []) {
    const found = find(child, id);
    if (found) return found;
  }
  return null;
}

export default class AstrolabeTrouble extends View {
  init(_props, cx) {
    const p = props() ?? {};
    this.role = p.background === true ? "background" : "banner";
    if (this.role === "banner") this.asks = action({ id: "trouble-retry", label: "Try again", doing: "Connecting", limit: 60000, stopped: "Still offline.", run: (go) => this.ask(go) });
    if (this.role === "banner" && !checking()) commands(cx); // Tab and ⌘. reach it from the start
    if (this.role !== "background" || checking()) return;
    this.memory = {};
    this.crashed = {};
    this.offline = null; // null: not looked yet, so the first look sets the banner either way
    setShared(KEY, { crashed: {}, offline: [], at: Date.now() });
    // A background copy is never rendered (src/window/fork_mods.rs), so it looks on a timer.
    this.watch();
    cx.timer.every(LOOK_MS, () => this.watch());
    cx.spawn(async () => {
      for (;;) {
        const text = await nextCommand();
        // One failed command must not end the loop.
        try {
          await this.command(text);
        } catch (e) {
          notify({ title: "Astrolabe", body: `Can't do that: ${String(e?.message ?? e).slice(0, 200)}`, level: "error" });
        }
      }
    });
  }

  async command(text) {
    const c = commandOf(text);
    if (!c) return;
    if (c.action === "restart") return this.restart(c.id);
    if (c.action === "dismiss") return this.forget(c.id);
    if (c.action === "retry") return this.retry(c.id);
  }

  forget(pane) {
    if (!this.crashed[pane]) return;
    console.log(`astrolabe-trouble: crash in ${pane} forgotten`);
    const { [pane]: _, ...rest } = this.crashed;
    this.crashed = rest;
    setShared(KEY, { crashed: this.crashed, offline: this.offline ?? [], since: this.since, at: Date.now() });
  }

  // Only a pane this copy saw crash, on this computer, once: the crash is forgotten before the
  // new tab starts, so a second press finds nothing to restart.
  restart(pane) {
    const c = this.crashed[pane];
    const fail = (why) => {
      console.log(`astrolabe-trouble: restart ${pane} refused: ${why}`);
      notify({ title: "Restart", body: why, level: "error" });
    };
    if (!c) return fail("That agent is not stopped, so there is nothing to restart.");
    const p = (panes() ?? []).find((x) => x.pane === pane);
    if (!p || p.terminal !== c.terminal || c.terminal.includes("/")) return fail("Its pane has closed. Nothing started.");
    if ((agents() ?? []).some((a) => a.pane === pane)) return fail("An agent is already running in that pane. Nothing started.");
    if (!c.cwd || !c.space) return fail("Its folder is not known. Nothing started.");
    const t = (terminals() ?? []).find((x) => x.address === c.terminal);
    const r = resumeArgv(t?.argv, c.program);
    if (r.why) return fail(r.why);
    this.forget(pane);
    const name = Array.from(`${c.name || c.program || "agent"} (restarted)`).slice(0, 40).join("");
    console.log(`astrolabe-trouble: restart ${pane} started in space ${c.space}, folder ${c.cwd}: ${JSON.stringify(r.argv)}`);
    run("tab.new", { space: c.space, folder: c.cwd, name, argv: r.argv });
    notify({ title: "Restart", body: "Picking up where it left off, in a new tab. Its old pane keeps the log.", level: "success" });
  }

  // `hc machine ls` asks each core again; the layout follows when one answers.
  async retry(machine) {
    if (!(this.offline ?? []).includes(machine)) return;
    const out = await hc(["machine", "ls", "--json"]).catch(() => null);
    if (!out || out.code !== 0) notify({ title: machine, body: "Still unreachable.", level: "warning" });
  }

  // One look: crashes, offline machines, and the banner block to match.
  watch() {
    const now = Date.now();
    const r = track(this.memory, this.crashed, agents(), panes(), terminals(), now);
    this.memory = r.memory;
    const off = offline(machines());
    const offChanged = this.offline === null || off.join("\n") !== this.offline.join("\n");
    if (r.changed) this.crashed = r.crashed;
    if (offChanged) { this.offline = off; this.since = now; } // which outage the banner is about
    // Every look, not only on a change: the banner exists only on the astrolabe layout, which may
    // show after the machine went away, and a saved click may have left it shown.
    const node = find(layout(), BANNER);
    if (node && Boolean(node.hidden) === off.length > 0) run(off.length ? "layout.show" : "layout.hide", { id: BANNER });
    if (r.changed || offChanged) setShared(KEY, { crashed: this.crashed, offline: this.offline, since: this.since, at: now });
  }

  // `hc machine ls` asks each core again; the layout follows when one answers, and the banner goes.
  async ask(go) {
    go.commit(); // one short question: nothing to stop
    let out;
    try { out = await hc(["machine", "ls", "--json"]); } catch (e) { throw failure("Couldn't ask.", String(e?.message ?? e)); }
    if (out.code !== 0) throw failure("Couldn't ask.", (out.stderr || out.stdout).trim());
    const until = Date.now() + SETTLE_MS;
    while (offline(machines()).length) {
      if (Date.now() >= until) throw failure("Still no answer.");
      await new Promise((next) => go.cx.timer.after(500, next));
    }
  }

  renderBanner() {
    const t = theme();
    const text = bannerText(shared(KEY)?.offline ?? []);
    if (!text) return div().size_full();
    // A failure is about the outage it was asked in, not a later one.
    const { asks } = this, { since } = shared(KEY), failed = asks.state === "failed" && this.asked === since;
    return h_flex().size_full().px(16).pt(8).bg(t.background).child(
      h_flex().w_full().h(44).px(16).gap(12).items_center().rounded(RADIUS.card).border_1().border_dashed().border_color(t.blocked)
        .bg(t.hover).text_size(TEXT.body).text_color(t.blocked)
        .child(div().flex_none().font_semibold().child(text.title))
        .child(div().id("trouble-says").flex_1().min_w(0).truncate().when(Boolean(failed && asks.error.details), (el) => el.tooltip(asks.error.details)).child(failed ? asks.error.says : text.body))
        .child(asks.button({ ...t, raised: t.background }, { press: (cx) => { this.asked = since; asks.start(cx); } }))
        .child(plain(t, "trouble-details", "Machines", () => run("app.settings", { section: "machines" }), true)));
  }

  render() {
    return this.role === "banner" ? this.renderBanner() : div();
  }
}
