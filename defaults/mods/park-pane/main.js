// FORK(move): put the focused pane away while its terminal keeps running (no default key; the guide suggests Cmd+W).
// Cmd+W (`park-pane.park`, or legacy `mod.open:park-pane`): put the focused pane away without ending
// what runs in it. A terminal pane is parked (`terminal.park`: the pane goes, the process keeps running
// in herdr-core); the toast's Undo, or `astrolabe-asks.parked` (Cmd+Shift+T), keeps it again as a tab in
// the space shown then (`terminal.keep` places it in the active space).
// Running in the background (`src/window/fork_mods.rs`) avoids the old 1x1 popup toggle race on rapid
// Cmd+W presses: each command acts directly on whichever pane is focused now.
//
// Known limits: a park that lands after the 3 s wait is reported as not parked
// yet; once its pane goes, `astrolabe-asks.parked` (Cmd+Shift+T) lists it.
// A mod or browser pane has no process to save, so it is closed (pane.close). So is a shell nobody
// used: unnamed, at its prompt, with nothing on it but that prompt. Parking those only
// filled the list and said so each time (Cameron, 2026-12-25). An unnamed shell at its prompt that was
// used still parks, without a notice: nothing runs in it, and the Parked row counts it.

import { View, div } from "gpui-kit";
import { run, props, closeOverlay, notify, panes, spaces, focused, terminals, checking, exec, hc, nextCommand, hasChildProcesses } from "herdr";
import { idleTerminal, unused } from "astrolabe/blank.js"; // FORK(blank-shell)

// The focused pane's terminal, if it is an unnamed shell at its prompt that nothing depends on.
function idleShell() {
  const f = focused();
  const id = f?.pane ? panes().find((p) => p.pane === f.pane)?.terminal : null;
  const t = idleTerminal(terminals(), id);
  return t ? { terminal: id, pane: f.pane, pid: t.pid } : null;
}

function act() {
  const f = focused();
  const pane = f?.pane ? panes().find((p) => p.pane === f.pane) : null;
  if (!pane) {
    notify({ title: "Park pane", body: "No focused pane.", level: "warning" });
    return;
  }
  if (!pane.terminal) {
    run("pane.close", { pane: pane.pane });
    return;
  }
  // A parked remote terminal has no way back: parked lists this machine's only, and
  // terminal.keep refuses a space on another machine. Leave it be.
  if (spaces().find((s) => s.tabs.some((c) => c.id === pane.tab))?.machine) {
    notify({ title: "Park pane", body: "Only terminals on this computer park; exit it or close the pane instead.", level: "warning" });
    return;
  }
  const t = pane.terminal;
  const quiet = Boolean(idleShell());
  run("terminal.park", { terminal: t });
  const rec = terminals().find((x) => x.address === t);
  const title = pane.title === t ? "" : pane.title; // the app's stand-in for a program that set none
  return { terminal: t, label: pane.name || title || rec?.name || rec?.title || rec?.program?.name || t, quiet };
}

const STEP_MS = 3000;
const POLL_MS = 80;

// The park finishes in the background, and core refuses one while another pane
// change for the terminal is in progress: say "Parked" only once the pane is gone.
// parking.reported: a toast already went out (settle's, or close()'s).
async function settle(cx, parking) {
  const { terminal: t, label } = parking;
  const gone = () => !panes().some((p) => p.terminal === t);
  for (let left = STEP_MS; left > 0 && !gone(); left -= POLL_MS) await cx.sleep(POLL_MS);
  if (parking.reported) return gone();
  parking.reported = true;
  if (!gone()) {
    notify({ title: "Park pane", body: `${label} (${t}) hasn't parked yet; if its pane goes, Cmd+Shift+T (Open Parked) brings it back.`, level: "warning" });
    return false;
  }
  parked(parking);
  return true;
}

// early: the park may not have applied yet. Undo then does nothing (the pane is
// still there), so the toast says so.
function parked({ terminal: t, label, quiet }, early = false) {
  if (quiet) return;
  notify({
    title: early ? `Parking ${label}…` : `Parked ${label}`,
    ...(early ? { body: "Once its pane goes, Undo brings it back." } : {}),
    level: "info",
    timeout: 20_000, // docs/fork/interactions.md
    verb: "Undo",
    action: { name: "terminal.keep", args: { terminal: t, place: "tab" } },
  });
}

export default class ParkPane extends View {
  init(_props, cx) {
    const p = props() ?? {};
    const id = p.overlay;
    const close = () => { if (id) closeOverlay(id); };
    if (p.background === true) {
      if (checking()) return;
      cx.spawn(async (cx) => {
        for (;;) {
          if ((await nextCommand()) === "park") this.park(cx);
        }
      });
      return;
    }
    if (checking()) return void cx.timer.after(0, close);
    this.park(cx, close);
  }

  park(cx, done = () => {}) {
    let parking = null;
    const shell = idleShell();
    if (shell) return void cx.spawn(async (cx) => { try { await this.shell(shell, cx); } finally { done(); } });
    try {
      parking = this.parking = act();
    } finally {
      if (parking) cx.spawn(async (cx) => { try { await settle(cx, parking); } finally { done(); } });
      else cx.timer.after(0, done);
    }
  }

  // Closes a shell nobody used; parks any other.
  async shell({ terminal, pane, pid }, cx) {
    const fastKids = typeof hasChildProcesses === "function" ? hasChildProcesses(pid) : null;
    const [read, ps] = await Promise.all([
      hc(["read", terminal, "--lines", "2000"]).catch(() => null), // enough to reach past a screen's blank rows
      typeof fastKids === "boolean" ? { code: 0, stdout: fastKids ? ` ${pid}\n` : "" } : exec("ps", ["-axo", "ppid="]).catch(() => null),
    ]);
    // The read took a moment: something may have started there, or another pane has the focus.
    const now = idleShell();
    if (now?.terminal === terminal && unused(read, ps, pid)) {
      // pane.close on a tab's only pane holds the tab and says so; an empty shell needs no notice.
      const tab = panes().find((p) => p.pane === pane)?.tab;
      const only = panes().filter((p) => p.tab === tab).length === 1;
      if (only) return void run("tab.close", { id: tab, quiet: true });
      return void run("pane.close", { pane });
    }
    if (focused()?.pane !== pane) return;
    const parking = this.parking = act();
    if (parking) await settle(cx, parking);
  }

  // If run in an overlay that closes before the park settles, keep its Undo notice.
  async close() {
    const p = this.parking;
    if (!p || p.reported) return;
    p.reported = true;
    parked(p, true);
  }

  render() {
    return div();
  }
}
