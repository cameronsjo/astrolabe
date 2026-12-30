// FORK(spend): the words and numbers of the Cost pane's history (#443). Pure: no herdr
// import, so bun tests it without a host. The sums come from the spend ledger (src/fork/spend.rs).
import { DASH, money } from "astrolabe/cost.js";

// Shared: bumped by the background copy when the ledger gained a turn.
export const HISTORY_KEY = "astrolabe.cost.history";
// Between scans of the transcripts; while a backlog waits; and before the first one, so starting
// the app comes first.
export const SCAN_MS = 30_000;
export const SCAN_SOON_MS = 1_000;
export const SCAN_START_MS = 10_000;
// How often the pane hears how far a backlog is read: each time writes shared state to disk.
export const PROGRESS_MS = 10_000;

export const RANGES = [["24h", "24 hours"], ["7d", "7 days"], ["30d", "30 days"], ["all", "All time"]];
export const BY = [["project", "Project"], ["pr", "PR"], ["session", "Session"], ["day", "Day"], ["model", "Model"]];

// The transcripts status lines name on this computer (another machine's path means nothing here).
export function transcripts(terminals) {
  const out = new Set();
  for (const t of Array.isArray(terminals) ? terminals : []) {
    const path = t?.labels?.transcript_path;
    if (typeof path === "string" && path.trim() && !String(t.address ?? "").includes("/")) out.add(path.trim());
  }
  return [...out];
}

// "950", "12.3K", "4.5M".
export function count(n) {
  if (typeof n !== "number" || !Number.isFinite(n)) return DASH;
  const cut = (v, unit) => `${v >= 100 ? Math.round(v) : Math.round(v * 10) / 10}${unit}`;
  if (n < 1000) return String(n);
  if (n < 999_500) return cut(n / 1e3, "K");
  return n < 999_500_000 ? cut(n / 1e6, "M") : cut(n / 1e9, "B");
}

// "$1.25" as agents reported it, "~$1.25" when any of it is an estimate, "+" when some turns have
// no price and so more was spent. A dash when none has one, never a zero.
export function spent(sum) {
  if (sum?.cost === null || sum?.cost === undefined) return DASH;
  return `${sum.estimated ? "~" : ""}${sum.cost > 0 && sum.cost < 0.005 ? "<$0.01" : money(sum.cost)}${sum.unpriced > 0 ? "+" : ""}`;
}

// One group's cells, as text.
export const historyRow = (sum) => ({
  turns: count(sum?.turns), input: count(sum?.input), output: count(sum?.output),
  cacheRead: count(sum?.cacheRead), cacheWrite: count(sum?.cacheWrite), cost: spent(sum),
});

// While older transcripts wait to be read (on a first run, for minutes): the sums are not whole.
export const readingNote = (history) => (typeof history?.reading === "number"
  ? `Reading older transcripts: ${history.reading}% done. Sums are partial until then.` : null);

// Transcripts whose spend the sums leave out, or null. Told with or without rows: with none, the
// spend may all be in these.
export function missingNote(history) {
  const { skipped, unreadable } = history ?? {};
  const out = [];
  if (skipped > 0) out.push(`${skipped} older ${skipped === 1 ? "transcript is" : "transcripts are"} not read: there are too many.`);
  if (unreadable > 0) out.push(`${unreadable} ${unreadable === 1 ? "transcript" : "transcripts"} can't be read, so what they cost is missing.`);
  return out.join(" ") || null;
}

// What the figures are, under the table.
export function historyNote({ total, more, prices }) {
  const out = ["Tokens: New in is input sent fresh, Cached is input read back from the prompt cache, To cache is input written to it."];
  if (total?.estimated) out.push(`~ is an estimate at API list prices (table of ${prices}; older turns keep the table they were priced with). A subscription is not billed this way.`);
  if (total?.unpriced > 0) out.push(`+ leaves out ${total.unpriced} ${total.unpriced === 1 ? "turn" : "turns"} (subagents' included) on models with no known price.`);
  if (more > 0) out.push(`${more} more not listed; the total counts them.`);
  out.push("Claude Code and Pi on this computer; a Pi or subagent turn has a branch only if it ran while the app was open. A PR has the turns on its branch, when the agent's own gh pr create says which one that is; other turns are listed by branch.");
  return out.join(" ");
}
