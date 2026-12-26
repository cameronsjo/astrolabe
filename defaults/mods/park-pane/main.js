// FORK(move): put the focused pane away while its terminal keeps running (no default key; the guide suggests Cmd+W).
// Cmd+W: put the focused pane away without ending what runs in it. A terminal
// pane is parked (terminal.park: the pane goes, the process keeps running in
// herdr-core); the toast's Undo, or the parked mod (Cmd+Shift+T), keeps it again as a
// tab in the space shown then (terminal.keep places it in the active space).
// The toast comes once the park applies: the popup stays open (up to 3 s) until
// then. mod.open toggles a mod's popup, so a second Cmd+W in that time closes it
// instead of parking the next pane: close() then toasts "Parking…" with the same
// Undo (which does nothing until the pane goes, as that toast says), and that
// Cmd+W needs pressing again. Undo is one command, so it can't show a space on
// this computer first: with a remote space shown, the app reports terminal.keep's
// refusal, and the parked mod (which does switch) brings it back.
//
// Known limits: a park that lands after the 3 s wait is reported as not parked
// yet; once its pane goes, the parked mod (Cmd+Shift+T) lists it.
// A mod or browser pane has no process to save, so it is closed (pane.close). So is a shell nobody
// used: unnamed, at its prompt, with nothing on it but that prompt. Parking those only
// filled the list and said so each time (Cameron, 2026-12-25). An unnamed shell at its prompt that was
// used still parks, without a notice: nothing runs in it, and the Parked row counts it.
//
// Why: Cmd+W was tab.close, which ends every terminal in the tab. herdr-core keeps
// terminals alive when the window goes away, not when the window is told to end
// them. A key can only mod.open a mod by name, so this opens as a 1x1 popup, acts
// on the focused pane, and closes itself (the smart-move pattern).

import { View, div } from "gpui-kit";
import { run, props, closeOverlay, notify, panes, spaces, focused, terminals, checking, exec, hc } from "herdr";

// The focused pane's terminal, if it is an unnamed shell at its prompt that nothing depends on.
function idleShell() {
  const f = focused();
  const id = f?.pane ? panes().find((p) => p.pane === f.pane)?.terminal : null;
  if (!id || id.includes("/")) return null;
  const all = terminals(), t = all.find((x) => x.address === id);
  const fg = t?.foreground;
  const atPrompt = fg?.pid != null && fg.pid === t.pid && Array.isArray(fg.argv) && fg.argv.length > 0
    && fg.argv.slice(1).every((a) => /^-[^c-]*$/.test(a) || a === "--login");
  const plain = t?.program?.shell === true && t.status == null && !t.name && !t.parent && !t.labels?.["herdr.pinned"];
  return plain && atPrompt && !all.some((x) => x.parent === id) ? { terminal: id, pane: f.pane, pid: t.pid } : null;
}

// Whether nobody used the shell: its text (`hc read`) is one prompt, one or two lines past the login line,
// that ends in the prompt's sign with nothing typed after it, and it has no child (`ps`'s parent ids), such
// as a job in the background. Any doubt: false. A cleared screen looks the same as a new one.
const TYPED = /[$%#>❯➜λ»](\s+\S|[^\s$%#>❯➜λ»])/; // a command after a prompt's sign, with or without a space: `~ $ cd work`, `❯cd work`
function unused(read, ps, pid) {
  if (read?.code !== 0 || ps?.code !== 0) return false;
  const lines = read.stdout.split("\n").map((l) => l.trim()).filter((l) => l && !l.startsWith("Last login:"));
  const prompt = lines.length > 0 && lines.length <= 2 && /[$%#>❯➜λ»]$/.test(lines.at(-1)) && !lines.some((l) => TYPED.test(l));
  return prompt && !ps.stdout.split("\n").some((p) => Number(p) === pid);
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
    notify({ title: "Park pane", body: `${label} (${t}) hasn't parked yet; if its pane goes, Cmd+Shift+T (the parked mod) brings it back.`, level: "warning" });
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
    timeout: 8000,
    verb: "Undo",
    action: { name: "terminal.keep", args: { terminal: t, place: "tab" } },
  });
}

export default class ParkPane extends View {
  init(_props, cx) {
    const id = props()?.overlay;
    const close = () => { if (id) closeOverlay(id); };
    let parking = null;
    const shell = checking() ? null : idleShell();
    if (shell) return void cx.spawn(async (cx) => { try { await this.shell(shell, cx); } finally { close(); } });
    try {
      if (!checking()) parking = this.parking = act();
    } finally {
      // Closing the popup cancels its tasks: it stays (1x1) until the park settles.
      if (parking) cx.spawn(async (cx) => { try { await settle(cx, parking); } finally { close(); } });
      else cx.timer.after(0, close);
    }
  }

  // Closes a shell nobody used; parks any other.
  async shell({ terminal, pane, pid }, cx) {
    const [read, ps] = await Promise.all([
      hc(["read", terminal, "--lines", "2000"]).catch(() => null), // enough to reach past a screen's blank rows
      exec("ps", ["-axo", "ppid="]).catch(() => null),
    ]);
    // The read took a moment: something may have started there, or another pane has the focus.
    const now = idleShell();
    if (now?.terminal === terminal && unused(read, ps, pid)) return void run("pane.close", { pane });
    if (focused()?.pane !== pane) return;
    const parking = this.parking = act();
    if (parking) await settle(cx, parking);
  }

  // The popup went before the park settled (a second Cmd+W toggles it closed):
  // its Undo must not be lost.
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
