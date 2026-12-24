// FORK(files-look): what a branch changed, for the Files pane under a theme with the look's colors.
// Pure but for the `git` it is handed, so scripts/fork/astrolabe-files.test.ts runs it on real git.

// Where a branch may leave the main one, first match wins (astrolabe-diff reads the same list).
const MAINS = ["origin/HEAD", "origin/main", "origin/master", "main", "master"];
const SHA = /^[0-9a-f]{40,64}$/;

// The repo's config is an agent's to write: no fsmonitor program, and never a fetch (a partial
// clone would start one, with that config's ssh command, to read an object it lacks). A config that
// names a transport these flags don't is refused first (`safeConfig`).
export const READ = ["--no-optional-locks", "--literal-pathspecs", "-c", "core.fsmonitor=false", "-c", "protocol.allow=never",
  ...["file", "git", "ssh", "http", "https", "ftp", "ftps", "ext", "fd"].flatMap((p) => ["-c", `protocol.${p}.allow=never`]), "-c", "credential.helper="];
export const RISKY_CONFIG = "^(extensions\\.partialclone|remote\\..*\\.(promisor|partialclonefilter)|remote\\..*\\.vcs|protocol\\..*\\.allow)$";

// Whether git may read objects here: not in a partial clone, nor with a remote helper or a protocol
// the repo's own config lets in. The rule and the key list are astrolabe-diff's (review.js).
export async function safeConfig(git) {
  const r = await git(["config", "-z", "--show-scope", "--get-regexp", RISKY_CONFIG]);
  if (r.code !== 0) return r.code === 1; // no such key; any other failure refuses
  const parts = r.stdout.split("\0");
  for (let i = 0; i + 1 < parts.length; i += 2) {
    const [key, ...value] = parts[i + 1].split("\n"), theirs = parts[i] === "global" || parts[i] === "system";
    if (!/^protocol\..*\.allow$/i.test(key) || !(theirs || value.join("\n").trim().toLowerCase() === "never")) return false;
  }
  return true;
}

const DIFF = ["diff", "--no-ext-diff", "--no-textconv", "--no-color", "--no-renames"];

// { base, head, files: Map(path from the repo's root -> "A" or "M") } for the commits HEAD has past
// the main branch, or null when git can't say. `last`: the answer before, kept while neither moved.
//   git(args): runs in the repo, gives { code, stdout }.
export async function branchFiles(git, last = null) {
  const at = await git(["rev-parse", "--verify", "--quiet", "HEAD"]), head = at.stdout.trim();
  if (at.code !== 0 || !SHA.test(head)) return null;
  for (const main of MAINS) {
    const found = await git(["merge-base", "HEAD", main]), base = found.stdout.trim();
    if (found.code !== 0 || !SHA.test(base)) continue;
    if (last?.base === base && last.head === head) return last;
    const names = await git([...DIFF, "--name-status", "-z", base, head]);
    return names.code === 0 ? { base, head, files: parseNames(names.stdout) } : null;
  }
  return null;
}

export function parseNames(stdout) {
  const fields = stdout.split("\0"), out = new Map();
  for (let i = 0; i + 1 < fields.length; i += 2) out.set(fields[i + 1], fields[i] === "A" ? "A" : "M");
  return out;
}

// The lines of the file on disk that the branch, or an edit not committed yet, changed, as
// [start, count] pairs. `base`: where the branch starts, or null for edits since the last commit.
export async function changedLines(git, base, path) {
  const r = await git([...DIFF, "--unified=0", base ?? "HEAD", "--", path]);
  return r.code === 0 ? parseHunks(r.stdout) : [];
}

// At most MOST ranges. Lines end at "\n" only: a file's own text may hold a "\r" with a header after it.
const MOST = 5000;
export function parseHunks(stdout) {
  const out = [];
  for (const line of stdout.split("\n")) {
    const m = /^@@ -\S+ \+(\d{1,9})(?:,(\d{1,9}))? @@/.exec(line);
    if (m && out.push([Number(m[1]), m[2] === undefined ? 1 : Number(m[2])]) === MOST) break;
  }
  return out;
}

// Every folder above these paths, down from `root`.
export function foldersOf(paths, root) {
  const top = root.endsWith("/") ? root : root + "/", out = new Set();
  for (const path of paths) {
    if (!path.startsWith(top)) continue;
    for (let at = path.lastIndexOf("/"); at >= top.length; at = path.lastIndexOf("/", at - 1)) {
      const folder = path.slice(0, at);
      if (out.has(folder)) break;
      out.add(folder);
    }
  }
  return out;
}
