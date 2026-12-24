// FORK(astrolabe-diff): which commits the Diff pane's line shows and what each is to you. Pure, so
// scripts/fork/astrolabe-diff.test.ts runs it on plain values.

// A stop's width, name and all.
export const STOP_W = 136;
const FEWEST = 2, MOST = 7;

// The commits (oldest first) as stops: [{ index, sha, subject, word }], at most `room`, and how many
// it leaves out on each side. `word`: "looked" for the commit you last looked at, "seen" for what
// that one was built on, "new" for the rest, or null when no commit here is that one (a first look,
// or one before this work). By parents, never by place: the list goes by date, so a branch merged
// after your look can sit before it.
//   picked: the commit on screen, which always shows; else the last look does, else the newest.
export function stopsOf(commits, lastLook, picked, room) {
  const n = Math.max(FEWEST, Math.min(MOST, Number.isFinite(room) ? room : FEWEST));
  const seen = lastLook ? commits.findIndex((c) => c.sha === lastLook) : -1;
  const behind = seen >= 0 ? ancestors(commits, lastLook) : null;
  const on = picked ?? (seen >= 0 ? seen : commits.length - 1);
  // One stop before it, so what you came from shows too.
  const start = Math.max(0, Math.min(on - 1, commits.length - n));
  const stops = commits.slice(start, start + n).map((c, i) => {
    const index = start + i;
    return { index, sha: c.sha, subject: c.subject, word: seen < 0 ? null : index === seen ? "looked" : behind.has(c.sha) ? "seen" : "new" };
  });
  return { stops, earlier: start, later: Math.max(0, commits.length - start - n) };
}

function ancestors(commits, sha) {
  const parents = new Map(commits.map((c) => [c.sha, c.parents ?? []])), out = new Set(), todo = [...(parents.get(sha) ?? [])];
  while (todo.length) {
    const at = todo.pop();
    if (out.has(at) || !parents.has(at)) continue;
    out.add(at);
    todo.push(...parents.get(at));
  }
  return out;
}
