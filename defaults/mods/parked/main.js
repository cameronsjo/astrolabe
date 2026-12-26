// FORK(move): list parked terminals and give one a pane again.
// Cmd+Shift+T: terminals on this computer that are running with no pane, the ones
// park-pane (Cmd+W) put away, plus any sub-agent nobody gave a pane. Enter or a
// click keeps it again as a tab in the shown space and focuses it; Esc leaves.
// FORK(parked-end): End on the selected row (hovering a row selects it), or Backspace,
// ends it with terminal.kill (an agent through parked-end.end, which keeps its record), which also ends its sub-agents. The first press arms it
// and a second within 3 s ends it, since ending loses what runs there; a held key's
// repeats are ignored. An idle shell shows the time left before the parked-end mod ends
// it, read from that mod's shared clocks.
// An agent parked-end ended is a row too, under the running ones: Enter brings it back with
// its conversation, and End becomes Forget, which only drops the row.
// Only this computer's terminals are listed (a remote address is "<machine>/<id>",
// as the changes and files mods read it). terminal.keep refuses a space on another
// machine, so with a remote space shown, Enter shows a space on this computer first.

import { View, div, svg, image } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { run, props, closeOverlay, notify, theme, panes, spaces, focused, terminals, home, checking, shared, layoutOptions } from "herdr";

const ICONS = "mods/workspace-chrome";
const ARMED_MS = 3000;
const HOUR = 3_600_000;
const idOf = (t) => t.address ?? t.terminal ?? t.id ?? null;
const local = (id) => !String(id).includes("/");

function tilde(p) {
  const h = home();
  return p && h && (p === h || p.startsWith(`${h}/`)) ? `~${p.slice(h.length)}` : p;
}

// Shows a space on this computer, unless one already is. false: there is none.
function showLocalSpace() {
  const all = spaces();
  const shown = all.find((s) => s.id === focused()?.space);
  if (shown && !shown.machine) return true;
  const sp = all.find((s) => !s.machine);
  if (!sp) return false;
  run("space.select", { id: sp.id });
  return true;
}

// The agents parked-end ended, as rows. One whose terminal is still going away isn't listed twice.
// astrolabe-agents/tree.js `parkedCount` counts the same ones.
function endedRows() {
  const live = new Map(terminals().filter((t) => (t.state ?? "live") === "live").map((t) => [idOf(t), t.pid ?? null]));
  const ended = shared("parked-end.ended");
  return (Array.isArray(ended) ? ended : [])
    .filter((r) => !(live.has(r.terminal) && live.get(r.terminal) === r.pid))
    .map((r) => ({ id: r.session, ended: r.at, program: r.program ?? null, status: null, kids: false, label: r.name, detail: [r.program?.name, tilde(r.cwd)].filter(Boolean).join("  ·  ") }));
}

// "ended 2h ago".
function endedAgo(at, now) {
  const m = Math.max(0, Math.floor((now - at) / 60_000));
  if (m < 1) return "ended just now";
  if (m < 60) return `ended ${m}m ago`;
  return m < 1440 ? `ended ${Math.floor(m / 60)}h ago` : `ended ${Math.floor(m / 1440)}d ago`;
}

function parked() {
  const shown = new Set(panes().map((p) => p.terminal).filter(Boolean));
  const all = terminals();
  const parents = new Set(all.map((t) => t.parent).filter(Boolean)); // FORK(parked-end): End's warning
  return all
    .filter((t) => idOf(t) && local(idOf(t)) && (t.state ?? "live") === "live" && !shown.has(idOf(t)))
    .map((t) => ({
      id: idOf(t),
      program: t.program ?? null,
      status: t.status ?? null,
      kids: parents.has(idOf(t)), // FORK(parked-end)
      label: t.name || t.template || t.title || t.program?.name || idOf(t),
      detail: [t.program?.name, tilde(t.cwd), t.parent ? `under ${t.parent}` : null].filter(Boolean).join("  ·  "),
    }));
}

// The program's own icon in a small tile, else a terminal glyph.
function glyph(t, p) {
  const inner = p?.icon
    ? (p.tint ? svg(p.icon).size(15).text_color(t.foreground) : image(p.icon).w(15).h(15))
    : svg(`${ICONS}/terminal.svg`).size(15).text_color(t.muted);
  return div().size(30).flex_none().rounded(8).bg(t.raised).border_1().border_color(t.border).flex().items_center().justify_center().child(inner);
}

const kbd = (t, key) =>
  div().px(6).h(18).flex().items_center().rounded(5).border_1().border_color(t.border).bg(t.raised)
    .text_size(10.5).text_color(t.muted).child(key);

// parked-end's limit (ms) from the layout option, or null when off. Its own copy of
// parked-end's `limitMs` (pinned equal by scripts/fork-mods.test.ts).
function limitMs(options, key = "parked_auto_end") {
  const hours = Number(options?.[key]);
  return Number.isFinite(hours) && hours > 0 ? hours * HOUR : null;
}

// "ends in 3h 40m" for a terminal parked-end keeps a clock for, else null.
function endsIn(clock, limit, now) {
  if (!limit || !clock || typeof clock.at !== "number") return null;
  const left = Math.max(0, limit - (now - clock.at));
  if (left === 0 && clock.why) return `stays: ${clock.why}`; // an agent parked-end checked and left
  const m = Math.ceil(left / 60_000);
  if (m < 1) return "ends soon";
  const h = Math.floor(m / 60);
  return h ? `ends in ${h}h ${m % 60}m` : `ends in ${m}m`;
}

// "4 h", "1 day", "2 days" for the footer.
function span(limit) {
  const h = limit / HOUR;
  if (h === 24) return "1 day";
  return h % 24 === 0 ? `${h / 24} days` : `${h} h`;
}

const hint = (t, key, what) => h_flex().gap(6).items_center().child(kbd(t, key)).child(div().text_size(11).text_color(t.dim).child(what));

export default class Parked extends View {
  init(_props, cx) {
    this.at = 0;
    this.armed = null; // { id, gen }: End pressed once on this terminal
    this.gen = 0;
    this.handle = cx.focus_handle();
    this.handle.focus();
    if (!checking()) {
      cx.timer.after(200, () => this.handle.focus()); // none left pending after herdr-app check
      cx.timer.every(30_000, (cx) => cx.notify()); // the time left counts down
    }
  }

  // First press arms End on this row; a second within ARMED_MS ends the terminal.
  end(row, cx) {
    if (!row) return;
    if (this.armed?.id === row.id) {
      this.armed = null;
      // A refused kill is reported by the app ("terminal.kill failed").
      if (row.ended) run(`parked-end.forget:${row.id}`);
      else if (row.status) run(`parked-end.end:${row.id}`); // an agent: keeps what brings it back
      else run("terminal.kill", { terminal: row.id });
      cx.notify();
      return;
    }
    const gen = ++this.gen;
    this.armed = { id: row.id, gen };
    cx.timer.after(ARMED_MS, (cx) => {
      if (this.armed?.gen !== gen) return;
      this.armed = null;
      cx.notify();
    });
    cx.notify();
  }

  disarm() {
    this.armed = null;
  }

  dismiss() {
    const id = props()?.overlay;
    if (id) closeOverlay(id);
  }

  keep(row) {
    if (!row) return;
    if (row.ended) { run(`parked-end.restore:${row.id}`); return this.dismiss(); }
    // A refused keep is reported by the app ("terminal.keep failed").
    if (showLocalSpace()) run("terminal.keep", { terminal: row.id, place: "tab" });
    else notify({ title: "Parked", body: `No space on this computer to keep ${row.id} in: open one, then try again.`, level: "warning" });
    this.dismiss();
  }

  render() {
    const t = theme();
    const rows = [...parked(), ...endedRows()];
    this.at = Math.max(0, Math.min(this.at, rows.length - 1));
    if (this.armed && !rows.some((r) => r.id === this.armed.id)) this.armed = null;
    const limit = limitMs(layoutOptions());
    const agentLimit = limitMs(layoutOptions(), "parked_agent_end");
    const clocks = shared("parked-end.since") ?? {};
    const now = Date.now();

    const endButton = (r) => {
      const armed = this.armed?.id === r.id;
      return div()
        .id(`pk-end-${r.id}`)
        .px(10).h(24).flex_none().flex().items_center().rounded(6).border_1()
        .text_size(12).cursor_pointer()
        .when(armed, (el) => el.border_color(t.blocked).text_color(t.blocked))
        .when(!armed, (el) => el.border_color(t.input).text_color(t.muted).hover((st) => st.text_color(t.foreground)))
        .on_click((_e, cx) => { cx.stop_propagation(); this.end(r, cx); })
        .child(armed ? `${r.ended ? "Forget" : "End"} ${r.label}${r.kids ? " and its sub-agents" : ""}? Click again` : r.ended ? "Forget" : "End");
    };

    const row = (r, i) => {
      const on = i === this.at;
      const showEnd = on || this.armed?.id === r.id;
      // Shown beside End too: with one row parked, that row is always selected.
      const left = this.armed?.id === r.id ? null : r.ended ? endedAgo(r.ended, now) : endsIn(clocks[r.id], r.status ? agentLimit : limit, now);
      return h_flex()
        .id(`pk-${i}`)
        .px(10)
        .h(48)
        .flex_none()
        .rounded(9)
        .gap(12)
        .items_center()
        .cursor_pointer()
        .when(on, (el) => el.bg(t.selected))
        .when(!on, (el) => el.hover((st) => st.bg(t.hover)))
        .on_hover((hovered, cx) => {
          if (hovered && this.at !== i) { this.at = i; this.disarm(); }
          else if (!hovered && this.armed?.id === r.id) this.disarm();
          cx.notify();
        })
        .on_click(() => this.keep(r))
        .child(glyph(t, r.program))
        .child(
          v_flex().flex_1().min_w(0).gap(2)
            .child(div().truncate().text_size(13).font_semibold().text_color(t.foreground).child(r.label))
            .child(div().truncate().text_size(11.5).text_color(t.dim).child(r.detail || r.id)),
        )
        .when(Boolean(r.status), (el) => el.child(div().size(7).flex_none().rounded_full().bg(t[r.status] ?? t.dim)))
        .when(Boolean(left), (el) => el.child(div().flex_none().text_size(11).text_color(t.dim).child(left)))
        .when(showEnd, (el) => el.child(endButton(r)))
        .child(div().w(44).flex_none().text_right().text_size(11).text_color(t.dim).child(r.ended ? "" : r.id))
        .when(on && !showEnd, (el) => el.child(svg(`${ICONS}/chevron-right.svg`).size(12).flex_none().text_color(t.muted)));
    };

    const empty = v_flex().flex_1().items_center().justify_center().gap(10)
      .child(div().size(40).rounded(12).bg(t.raised).flex().items_center().justify_center()
        .child(svg(`${ICONS}/circle-check.svg`).size(18).text_color(t.muted)))
      .child(div().text_size(13).text_color(t.foreground).child("Nothing parked"))
      .child(div().text_size(11.5).text_color(t.dim).child("Every running terminal has a pane. park-pane parks one."));

    return v_flex()
      .id("parked")
      .track_focus(this.handle)
      .size_full()
      .min_h(0)
      .bg(t.popover)
      .text_size(13)
      .on_key_down((e, cx) => {
        const k = e.key;
        const n = Math.max(1, rows.length);
        if (k === "escape") {
          if (this.armed) { this.disarm(); cx.stop_propagation(); cx.notify(); return; }
          return this.dismiss();
        }
        if (k === "enter") return this.keep(rows[this.at]);
        if (k === "backspace" || k === "delete") {
          cx.stop_propagation();
          if (e.is_held) return; // a held key would arm and end in one press
          return this.end(rows[this.at], cx);
        }
        if (k === "down") this.at = (this.at + 1) % n;
        else if (k === "up") this.at = (this.at + n - 1) % n;
        else return;
        this.disarm();
        cx.stop_propagation();
        cx.notify();
      })
      .child(
        h_flex().px(18).pt(16).pb(12).items_center().gap(10)
          .child(svg(`${ICONS}/archive.svg`).size(15).flex_none().text_color(t.muted))
          .child(div().text_size(15).font_semibold().text_color(t.foreground).child("Parked"))
          .when(rows.length > 0, (el) => el.child(
            div().px(7).h(18).flex().items_center().rounded_full().bg(t.raised).text_size(11).text_color(t.muted).child(String(rows.length))))
          .child(div().flex_1())
          .child(kbd(t, "esc")),
      )
      .child(div().h(1).flex_none().bg(t.border))
      .child(
        rows.length
          ? v_flex().flex_1().min_h(0).p(8).gap(2).overflow_y_scrollbar().children(rows.map(row))
          : empty,
      )
      .child(div().h(1).flex_none().bg(t.border))
      .child(
        h_flex().px(18).h(38).flex_none().items_center().gap(16)
          .child(hint(t, "↵", "bring back"))
          .child(hint(t, "⌫", rows[this.at]?.ended ? "forget" : "end"))
          .child(hint(t, "↑↓", "move"))
          .child(div().flex_1())
          .when(Boolean(limit || agentLimit), (el) => el.child(div().text_size(11).text_color(t.dim).child(
            [limit && `shells end after ${span(limit)}`, agentLimit && `idle agents after ${span(agentLimit)}`].filter(Boolean).join(", ")))),
      );
  }
}
