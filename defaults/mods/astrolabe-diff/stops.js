// FORK(astrolabe-diff): which commits the Diff pane's line shows and what each is to you. Pure, so
// scripts/fork/astrolabe-diff.test.ts runs it on plain values.

// A stop's width, name and all.
export const STOP_W = 136;
const FEWEST = 2, MOST = 7;

// The commits (oldest first) as stops: [{ index, sha, subject, word }], at most `room`, and how many
// it leaves out on each side. `word`: "seen" up to the commit you last looked at ("looked"), "new"
// past it, or null when no commit here is that one (a first look, or one before this work).
//   picked: the commit on screen, which always shows; else the last look does, else the newest.
export function stopsOf(commits, lastLook, picked, room) {
  const n = Math.max(FEWEST, Math.min(MOST, Number.isFinite(room) ? room : FEWEST));
  const seen = lastLook ? commits.findIndex((c) => c.sha === lastLook) : -1;
  const on = picked ?? (seen >= 0 ? seen : commits.length - 1);
  // One stop before it, so what you came from shows too.
  const start = Math.max(0, Math.min(on - 1, commits.length - n));
  const stops = commits.slice(start, start + n).map((c, i) => {
    const index = start + i;
    return { index, sha: c.sha, subject: c.subject, word: seen < 0 ? null : index < seen ? "seen" : index === seen ? "looked" : "new" };
  });
  return { stops, earlier: start, later: Math.max(0, commits.length - start - n) };
}
