// FORK(astrolabe-diff): the Diff and PR pane (Linear CAM-2390). The tab row's Diff toggle opens it
// beside the agent; a PR row elsewhere opens it with props { pr, repo, folder, on }. It shows a PR (or,
// with none, the branch against its base) by file, reviews it whole, since the last look or one commit
// at a time, sends line notes to the agent that has the branch checked out, and merges.
// The diff drawing started from upstream's changes mod; its commit box is gone.
import { View, div } from "gpui-kit";
import { v_flex, h_flex, InputState, Input, Scrollbar, v_virtual_list } from "gpui-base";
import { agents, panes, focused, exec, hc, run, shared, setShared, theme, settings, window, props, copyShown } from "herdr";
import { diffRows, parseNumstat, parsePr, PR_FIELDS, subtitle, title, mergeBlock, githubUrl, remoteRepo, ownerAgent, ownerFolders, sendBlock, agentName, noteMessage, fixMessage, fixBatch, MODES, rangeFor, shortBranch, parseLog, lastLookKey, visible, NO_FETCH, RISKY_CONFIG, configRefusal, headerLines, parseUnified, displayWidth, blankRun, blanks, untab, SETTLED } from "./review.js";
import { action, actions, commands, failure, plain, pulse, waiting } from "astrolabe/actions.js";
import { TEXT, RADIUS, lift, sink, quiet, reaches } from "astrolabe/tokens.js";
import { headRow, paneName, segments, toolRow } from "astrolabe/toolbar.js";
import { checkWords, diffLook, noteBox } from "./difflook.js";
import { diffKeys, fileClick, filePicked, fileRow, lineText, prRow, sideways, startRows } from "./diffrows.js";
import { look, spaceHue } from "astrolabe/parts.js";

// The selected row's outline: the accent at 28 % (Cameron 2026-12-11: no gold left edge), else the border color.
const faintAccent = (t) => (/^#[0-9a-f]{6}$/i.test(t.accent ?? "") ? `${t.accent}47` : t.border);

// Reads write nothing under .git (no index refresh or lock, no fsmonitor cookie), and a path is
// always a literal path, never a pattern, `refs/replace` swaps no object, and git reaches no
// remote (NO_FETCH, review.js). From changes, plus the rest. Local objects still decide only what
// the views Merge never acts on draw: an agent can write them (a forged loose object, a graft), so
// the whole-PR view comes from GitHub.
const READ = ["--no-optional-locks", "--literal-pathspecs", "--no-replace-objects", "-c", "core.fsmonitor=false", "-c", "diff.autoRefreshIndex=false", ...NO_FETCH];
// Every diff compares two commits (never the work tree, whose filters the repo's attributes
// pick), with submodule changes shown. A patch is drawn as text even where the repo's attributes
// say binary (`--numstat` still counts such a file as "bin", but opening it shows its lines), so
// attributes an agent wrote can't hide a change or run a program. A submodule bump is drawn as its
// two commits whatever `diff.submodule` says (`log` hides it in a line with no hunk; `diff` runs
// git inside the submodule). The pane never fetches: the repo's config could steer a fetch.
const DIFF = ["--text", "--ignore-submodules=none", "--submodule=short", "--no-ext-diff", "--no-textconv", "--no-color"];
// owner/name; a part of only dots (`..`) could walk an API path.
const NOTE_MAX = 2000;
const SHA = /^[0-9a-f]{40}$/, REPO = /^(?!\.+\/)[\w.-]+\/(?!\.+$)[\w.-]+$/;
const LOOKS = "astrolabe-diff.looks", GITHUB_DOWN = "Couldn't reach GitHub; showing what was last read";
const PR_POLL_MS = 60000;
const MAX_LINES = 3000, MAX_FILES = 1000, MAX_COMMITS = 300, NOTES_MAX_H = 240, MAX_BLANK = 120;
// A narrow pane: the diff keeps a floor and the file list gives up width to it, and the bottom bar wraps its
// buttons to a second line instead of clipping them (the status text keeps a floor).
const NAV_W = 250, NAV_MIN = 140, DIFF_MIN = 240, STATUS_MIN = 120;
// Under this width the look puts the files above the lines (difflook.js).
const BESIDE_W = 400;
const rowHeight = (size) => Math.ceil(size * 1.8), charWidth = (size) => size * 0.64;
const short = (sha) => sha ? sha.slice(0, 12) : "working tree";

// What a file's lines lose when drawn, as cut entries (each keeps Merge off): lines past
// MAX_LINES, a line longer than 4000 characters, a blank run wide enough to push code out of sight, a
// long line that is mostly blank (padding broken up by the odd character), or stacked combining
// marks that paint over their neighbours.
function lineCuts(label, lines) {
  const cut = [];
  if (lines.length > MAX_LINES) cut.push(`${label}: showing ${MAX_LINES} of ${lines.length} lines`);
  // Measured as drawn: the marker off, tabs expanded, invisible characters as escapes.
  const shown = lines.slice(0, MAX_LINES).map((l) => visible(untab(l.slice(1))));
  // Rows draw at most 4000 characters. Width needs no cut: the row box is sized to its upper bound.
  if (lines.some((l) => l.length > 4000)) cut.push(`${label}: long lines cut`);
  // A line of at most MAX_BLANK columns trips neither blank rule, and few lines are blank enough to
  // hold a wide run, so the slower measures read few of a file's lines.
  const wide = shown.filter((l) => displayWidth(l) > MAX_BLANK).map((text) => ({ text, ...blanks(text) }));
  if (wide.some((l) => l.blank > MAX_BLANK && blankRun(l.text) > MAX_BLANK)) cut.push(`${label}: a line with ${MAX_BLANK}+ blank columns`);
  // Blank columns at most, against ink at least: a few wide-counted characters can't dilute it.
  if (wide.some(({ blank, ink }) => blank + ink > 160 && blank > (blank + ink) * 0.6)) cut.push(`${label}: a long line that is mostly blank`);
  if (shown.some((l) => /\p{M}{4}/u.test(l))) cut.push(`${label}: stacked combining marks`);
  return cut;
}
// A path drawn whole in the file list: no blank run that hides its end, no great length.
const pathCut = (path) => { const v = visible(path); return blankRun(v) > 4 || displayWidth(v) > 200 ? [`${v.slice(0, 60)}…: a path with a hidden end`] : []; };
const drawn = (lines) => lines.slice(0, MAX_LINES).map((l) => l.length > 4000 ? l.slice(0, 4000) + "… (line truncated)" : l);

function location() {
  const pin = props();
  if (typeof pin?.folder === "string" && pin.folder) return { cwd: pin.folder, on: pin.on ?? null };
  const f = focused(), pane = f?.pane ? panes().find((p) => p.pane === f.pane) : null;
  return { cwd: pane?.cwd || f?.cwd || null, on: null };
}

export default class Diff extends View {
  init(_props, cx) {
    commands(cx, diffKeys(this, cx)); // Tab, ⌘. and the lines' keys reach it from the start
    this.mode = "whole"; this.files = []; this.rows = []; this.notes = []; this.nextNote = 1; this.gen = 0; this.diffGen = 0; this.pending = 0;
    this.commits = []; this.commitIndex = 0; this.message = null; this.status = null; this.cut = []; this.handle = cx.focus_handle();
    this.input = InputState.new({ placeholder: "A note for the agent. Enter saves, Esc cancels" });
    this.input.on("submit", (_e, cx) => this.saveNote(cx));
    this.input.on("focus", (_e, cx) => { this.typing = true; cx.notify(); });
    this.input.on("blur", (_e, cx) => { this.typing = false; cx.notify(); });
    if (typeof props()?.file === "string") this.open = props().file; // the file to start on, from the repo's root
    this.load(cx);
    cx.timer.every(15000, (cx) => { if (window()?.active !== false && (typeof copyShown !== "function" || copyShown()) && !this.loading && !this.busy) this.load(cx, false, { poll: true }); });
    // Merge's second click is good for five seconds; then the button reads Merge again.
    // Send stays off until the agent has been idle for SETTLED; this redraws when that passes.
    cx.timer.every(1000, (cx) => {
      if (this.armed && Date.now() > this.armed.until) { this.armed = null; cx.notify(); }
      const since = this.notes.length ? this.owner()?.since : null;
      if (typeof since === "number" && Date.now() - since < SETTLED + 1000) cx.notify();
    });
  }

  // `cwd`: another folder of this repo (an agent's, for its git root); its config is an agent's too.
  // `execBy`: the way to run it, an action's own when it is part of one.
  git(args, cwd = this.root, timeout, execBy = exec) { return execBy("git", [...READ, ...args], { cwd, on: this.on, ...(timeout ? { timeout } : {}) }); }
  async ok(args) {
    const r = await this.git(args);
    if (r.code !== 0) throw new Error((r.stderr || r.stdout || `git ${args[0]} failed`).trim());
    return r.stdout;
  }
  gh(args, execBy = exec) { return execBy("gh", args, { cwd: this.root, on: this.on, timeout: 60000 }); }

  // The PR, null when GitHub says there is none, undefined when it couldn't be asked.
  async fetchPr(number, branch, repo = this.repo, execBy) {
    if (!repo || (number == null && !branch)) return null;
    const r = await this.gh(["pr", "view", String(number ?? branch), "-R", repo, "--json", PR_FIELDS], execBy).catch(() => undefined);
    if (!r) return undefined;
    if (r.code !== 0) return /no pull requests? found/i.test(r.stderr ?? "") ? null : undefined;
    try {
      const pr = parsePr(r.stdout);
      return pr && pr.head && SHA.test(pr.headOid) && SHA.test(pr.baseOid) ? pr : null;
    } catch { return undefined; }
  }

  // Everything but the diff text: the repo, the PR, the base, the commits and the last look. Built
  // in locals and taken whole, so a load that fails leaves the last good one on screen.
  // `keepStatus`: the footer's message stays (Merge's result, read again after a merge).
  // `poll`: true on the 15 s background timer — throttles `gh pr view` to PR_POLL_MS and skips
  // `prRange`/`branchRange`/`loadFiles` when nothing changed.
  load(cx, keepStatus = false, { poll = false } = {}) {
    if (this.loading) return;
    this.wait(cx);
    this.loading = true;
    cx.spawn(async (cx) => {
      const { error, quiet } = await this.read(keepStatus, poll);
      if (error) this.reads.report(error);
      else if (!quiet && this.reads.state === "failed") { this.reads.drop(); cx.notify(); }
      if (!quiet) cx.notify();
    });
  }

  // When the reading on screen began; the pane shows it only while it has nothing else to show.
  wait(cx) {
    const at = (this.readingAt = Date.now());
    pulse(cx, () => this.readingAt === at && this.reading());
  }
  reading() { return this.pending > 0 || this.reads.busy() || (this.loading && !this.message && !this.loadedState && this.reads.state !== "failed"); }

  // One load. Returns { error } when it failed, { quiet: true } when nothing changed.
  async read(keepStatus, poll) {
    try {
      const { cwd, on } = location();
      if (!cwd) { this.clear("No folder: open this pane beside a terminal"); return {}; }
      // Reads no object, so no fetch can start here; render tests answer this exact call.
      const top = await exec("git", ["rev-parse", "--show-toplevel"], { cwd, on });
      if (top.code !== 0) { this.clear("Not a git repository"); return {}; }
      const next = { root: top.stdout.trim(), on };
      const prevRoot = this.root, prevRepo = this.repo;
      // Another repo (a pane that follows focus): its last look is read afresh.
      if (this.root !== next.root) { this.roots = null; this.lookKey = null; this.lastLook = null; this.lastLookKnown = undefined; this.lastPrAt = 0; this.lastPrKey = null; this.loadedState = null; }
      this.root = next.root; this.on = on;
      // Config that could open a transport NO_FETCH doesn't name, or that fetches on demand, is
      // refused before any object is read. Exit 1 means no such key; any other failure refuses.
      const risky = await this.git(["config", "-z", "--show-scope", "--get-regexp", RISKY_CONFIG]);
      const refusal = risky.code === 0 ? configRefusal(risky.stdout) : risky.code === 1 ? null : "Couldn't read this repo's git config";
      if (refusal) { this.clear(refusal); return {}; }
      next.branch = (await this.git(["branch", "--show-current"])).stdout.trim() || null;
      const head = (await this.git(["rev-parse", "--verify", "HEAD"])).stdout.trim();
      next.localHead = SHA.test(head) ? head : null;
      const origin = remoteRepo((await this.git(["remote", "get-url", "origin"])).stdout);
      // A caller's repo (a PR row) must be the one this folder's config names as origin: catches a
      // same-named checkout of another owner's repo. Not proof of a clone: config can name anything.
      const asked = typeof props()?.repo === "string" && props().repo ? props().repo : null;
      if (asked && asked.toLowerCase() !== (origin ?? "").toLowerCase()) { this.clear(`This folder's origin is ${visible(origin ?? "not a github.com repo").slice(0, 120)}, not ${visible(asked).slice(0, 120)}. Open the PR from its GitHub page, or from a checkout of that repo`); return {}; }
      const repo = asked ?? origin;
      next.repo = repo && REPO.test(repo) ? repo : null;
      this.repo = next.repo;
      const wanted = Number.isInteger(props()?.pr) ? props().pr : null;
      const prKey = JSON.stringify([next.root, next.branch, next.localHead, next.repo, wanted]);
      const now = Date.now();
      let pr;
      if (poll && this.lastPrKey === prKey && this.lastPrAt && now - this.lastPrAt < PR_POLL_MS) {
        pr = this.pr;
      } else {
        pr = await this.fetchPr(wanted, next.branch);
        this.lastPrKey = prKey;
        this.lastPrAt = now;
      }
      if (pr === undefined) {
        // GitHub didn't answer: keep the PR already on screen, if it is this one; say so.
        pr = this.pr && (wanted ? this.pr.number === wanted : this.pr.head === next.branch) ? this.pr : null;
        this.status = GITHUB_DOWN;
      } else if (this.status === GITHUB_DOWN) this.status = null;
      // A branch name reused after an old PR merged: that PR isn't this work.
      if (pr && !wanted && pr.state !== "OPEN" && pr.headOid !== next.localHead) pr = null;
      // gh reads a branch named like a number ("212") as PR 212: found by branch, it must be this branch's.
      if (pr && !wanted && pr.head !== next.branch) pr = null;
      next.pr = pr;
      const stateSig = JSON.stringify([next.root, next.on, next.branch, next.localHead, next.repo, pr]);
      if (poll && !this.message && prevRoot === next.root && prevRepo === next.repo && this.loadedState === stateSig) {
        return { quiet: true };
      }
      Object.assign(next, pr ? await this.prRange(pr) : await this.branchRange(next.localHead));
      const headNow = pr ? pr.headOid : next.localHead;
      if (this.headNow !== headNow) { this.lastLookKnown = undefined; this.armed = null; }
      Object.assign(this, next, { headNow, loadedState: stateSig });
      this.loadLook();
      if (this.commitIndex >= this.commits.length) this.commitIndex = Math.max(0, this.commits.length - 1);
      // Newer than any mode change or pick started meanwhile: it reloads the mode now shown.
      await this.loadFiles(++this.gen);
      if (!keepStatus && this.status !== GITHUB_DOWN) this.status = null;
      return {};
    } catch (e) {
      this.loadedState = null; // so the next timed read reads it all again
      return { error: this.unread(e) };
    } finally {
      this.loading = false;
    }
  }

  unread(e) { return e?.says ? e : failure("Couldn't read this change.", visible(String(e?.message ?? e))); }

  // What the pane runs for the person (actions.js). Merge, and the message with every note, are kept
  // per piece of work, so what failed for one PR is never tried again on another.
  get acts() {
    if (this.actsMade) return this.actsMade;
    const sent = { doing: "Sending", limit: 60000, stopped: "Nothing was sent.", failed: "Not sent.", run: (go, ...message) => this.deliver(go, ...message) };
    return (this.actsMade = {
      // Through send(), which lets one message go at a time.
      notes: actions({ ...sent, id: "send", label: "Send", again: (cx, text, notes, left) => this.send(text, notes, cx, left) }),
      fixes: actions({ ...sent, id: "ask-fix", label: "Ask agent to fix", alone: true, again: (cx) => this.askFix(cx) }),
      // Try again asks for the two presses again, on the PR as it is drawn now.
      merges: actions({ id: "merge", label: "Merge", doing: "Merging", limit: 240000, stopped: "Nothing was merged.", failed: "Not merged.", alone: true,
        run: (go, shown) => this.mergeNow(go, shown), again: (cx) => { if (this.mergeOff()) return cx.notify(); this.merges.drop(); this.merge(cx); cx.notify(); } }),
      reads: action({ id: "diff-read", label: "Try again", doing: "Reading", limit: 300000, stopped: "Nothing changed.", again: (cx) => this.readAgain(cx),
        run: async (go) => {
          go.commit(); // many short reads, each with its own limit: nothing to stop
          const { error } = await this.read(false, false);
          if (error) throw error;
        } }),
    });
  }
  get fixes() { return this.acts.fixes.of(this.targetKey()); }
  get merges() { return this.acts.merges.of(this.targetKey()); }
  get reads() { return this.acts.reads; }
  get busy() { return Boolean(this.sending?.busy() || this.merging?.busy()); }

  // Try again: asks GitHub too, however lately it was asked.
  readAgain(cx) {
    if (this.loading) return;
    this.lastPrAt = 0;
    this.wait(cx);
    this.loading = true;
    this.reads.start(cx);
  }

  // Nothing on screen but the reason: the folder isn't one this pane can read.
  clear(message) {
    // A load started before this refusal can't publish after it.
    this.gen++; this.diffGen++;
    this.lastPrAt = 0; this.lastPrKey = null; this.loadedState = null;
    this.message = message; this.pr = null; this.files = []; this.commits = []; this.range = null; this.cut = [];
    this.open = null; this.editing = null; this.shown = null; this.armed = null; this.setLines([]);
    this.branch = null; this.repo = null; this.base = null; this.localHead = null; this.mergeBase = null; this.missing = null; this.headNow = null;
    if (this.status === GITHUB_DOWN) this.status = null;
  }

  // GitHub's diff of the PR's exact base and head (a compare by SHA, so it can't drift from the
  // head Merge binds to), kept per pair. What Merge acts on is drawn from this, never from the
  // checkout's objects.
  async githubDiff(pr) {
    const key = `${this.repo}:${pr.baseOid}...${pr.headOid}`;
    if (this.ghDiff?.key === key) return this.ghDiff.files;
    if (!REPO.test(this.repo ?? "") || !SHA.test(pr.baseOid) || !SHA.test(pr.headOid)) throw new Error("no PR to compare");
    const r = await this.gh(["api", "-H", "Accept: application/vnd.github.diff", `repos/${this.repo}/compare/${pr.baseOid}...${pr.headOid}`]);
    if (r.code !== 0) throw failure("GitHub's diff couldn't be read.", (r.stderr || r.stdout || "gh api failed").trim());
    const files = parseUnified(r.stdout);
    this.ghDiff = { key, files };
    return files;
  }

  async have(oid) { return (await this.git(["cat-file", "-e", `${oid}^{commit}`])).code === 0; }

  async prRange(pr) {
    if (!(await this.have(pr.headOid)) || !(await this.have(pr.baseOid))) {
      return { base: pr.base, mergeBase: null, commits: [], missing: `This checkout doesn't have PR ${pr.number}'s commits. Fetch them (git fetch origin) to review it by commit here; Whole PR comes from GitHub` };
    }
    // A shallow checkout can hold both tips but not their common ancestor: only the local modes need it.
    const mb = await this.git(["merge-base", "--end-of-options", pr.baseOid, pr.headOid]);
    const mergeBase = mb.code === 0 ? mb.stdout.trim() : "";
    if (!SHA.test(mergeBase)) return { base: pr.base, mergeBase: null, commits: [], missing: `This checkout doesn't have the history under PR ${pr.number}. Fetch it (git fetch --unshallow) to review it by commit here; Whole PR comes from GitHub` };
    const commits = parseLog(await this.ok(["log", "--reverse", `--max-count=${MAX_COMMITS}`, "--no-show-signature", "--format=%H%x00%P%x00%s", "--end-of-options", `${mergeBase}..${pr.headOid}`]));
    return { base: pr.base, mergeBase, commits, missing: null };
  }

  // No PR: the branch against the remote's default branch, with uncommitted work.
  async branchRange(localHead) {
    let base = null;
    for (const ref of ["origin/HEAD", "origin/main", "origin/master", "main", "master"]) {
      const r = await this.git(["rev-parse", "--verify", "--quiet", "--abbrev-ref", ref]);
      if (r.code === 0 && r.stdout.trim()) { base = ref === "origin/HEAD" ? r.stdout.trim() : ref; break; }
    }
    if (!localHead) return { base: base ? base.replace(/^origin\//, "") : null, mergeBase: null, commits: [], missing: null };
    // The head already read, never HEAD again: a checkout meanwhile can't mix two branches.
    const mb = base ? await this.git(["merge-base", "--end-of-options", base, localHead]) : null;
    const mergeBase = mb?.code === 0 && SHA.test(mb.stdout.trim()) ? mb.stdout.trim() : null;
    if (!mergeBase) return { base: base ? base.replace(/^origin\//, "") : null, mergeBase: null, commits: [], missing: base ? `Couldn't find where this branch leaves ${visible(base)}` : "Couldn't find this repo's main branch to compare against" };
    const commits = parseLog(await this.ok(["log", "--reverse", `--max-count=${MAX_COMMITS}`, "--no-show-signature", "--format=%H%x00%P%x00%s", "--end-of-options", `${mergeBase}..${localHead}`]));
    return { base: base.replace(/^origin\//, ""), mergeBase, commits, missing: null };
  }

  // The head this person last opened this pane on, per repo and branch. Read once per pane, then
  // the head shown now is saved as the next last look.
  loadLook() {
    const head = this.headNow, branch = this.pr ? this.pr.head : this.branch;
    if (!head || !branch) return;
    // Read again when the reviewed repo or branch changes, even at the same head.
    const key = lastLookKey(this.repo ?? this.root, branch), looks = shared(LOOKS) ?? {};
    if (this.lookKey === key) return;
    this.lookKey = key; this.lastLookKnown = undefined;
    this.lastLook = SHA.test(looks[key] ?? "") ? looks[key] : null;
    if (looks[key] === head) return;
    const next = { ...looks, [key]: head }, keys = Object.keys(next);
    for (const k of keys.slice(0, Math.max(0, keys.length - 200))) delete next[k];
    setShared(LOOKS, next);
  }

  state() {
    return { pr: this.pr, headOid: this.pr?.headOid ?? null, localHead: this.localHead, mergeBase: this.mergeBase,
      lastLook: this.lastLook, lastLookKnown: this.lastLookKnown, commits: this.commits, commitIndex: this.commitIndex };
  }

  // The files of the shown mode, then the first (or still open) file's diff. A newer load, pick or
  // mode change (a higher `gen`) wins: an older one's result is dropped.
  async loadFiles(gen) {
    if (this.lastLook && this.lastLookKnown === undefined) {
      const head = this.headNow, look = this.lastLook;
      const known = (await this.have(look)) && (await this.git(["merge-base", "--is-ancestor", "--end-of-options", look, head])).code === 0;
      // A newer load for another head may have reset it meanwhile: that head's answer isn't this.
      if (this.headNow === head && this.lastLook === look) this.lastLookKnown = known;
    }
    const pr = this.pr, fromGithub = this.mode === "whole" && Boolean(pr);
    let range, files = [];
    const cut = [];
    if (fromGithub) {
      // Every file is checked here, not just the open one: Merge needs all of it drawable.
      try { files = await this.githubDiff(pr); } catch (e) {
        // Nothing of the last head stays under this one's header; Merge says why it's off.
        if (gen === this.gen) { this.diffError = "GitHub's diff couldn't be read"; this.files = []; this.range = null; this.cut = []; this.open = null; this.shown = null; this.setLines([]); }
        throw e;
      }
      range = files.length ? { from: `github:${pr.baseOid}`, to: pr.headOid, github: true } : { empty: "This PR has no changes" };
      for (const f of files.slice(0, MAX_FILES)) {
        const label = visible(f.path);
        // GitHub can't be made to draw a binary-looking file as text (a NUL byte is enough, and a
        // script with one past its first line still runs), so it is never counted as seen.
        if (f.binary) cut.push(`${label}: binary, not shown`);
        else if (!f.lines.length) cut.push(`${label}: not shown`);
        cut.push(...lineCuts(label, f.lines), ...pathCut(f.path));
      }
      // A diff cut short in transit (herdr's exec keeps 8 MiB) loses files or hunks: the counts
      // GitHub gives for the PR must match what was read.
      // Counts GitHub didn't give can't vouch for the diff either.
      if (pr.changedFiles === null || pr.additions === null || pr.deletions === null) cut.push("GitHub didn't give the PR's file and line counts");
      else {
        if (files.length !== pr.changedFiles) cut.push(`GitHub's diff lists ${files.length} of ${pr.changedFiles} files`);
        const add = files.reduce((n, f) => n + f.add, 0), del = files.reduce((n, f) => n + f.del, 0);
        if (add !== pr.additions || del !== pr.deletions) cut.push(`GitHub's diff shows +${add} -${del} of +${pr.additions} -${pr.deletions}`);
      }
    } else {
      range = this.missing ? { empty: this.missing } : rangeFor(this.mode, this.state());
      if (!range.empty && range.from && range.to) files = parseNumstat(await this.ok(["diff", "--numstat", "-z", "--no-renames", ...DIFF, "--end-of-options", range.from, range.to]));
    }
    if (files.length > MAX_FILES) cut.push(`showing ${MAX_FILES} of ${files.length} files`);
    if (gen !== this.gen) return;
    this.diffError = null;
    this.range = range; this.message = range.empty ?? range.note ?? null; this.cut = cut;
    this.files = files.slice(0, MAX_FILES);
    if (this.open && !this.files.some((f) => f.path === this.open)) this.open = null;
    if (!this.open && this.files.length) this.open = this.files[0].path;
    if (!this.open) { this.setLines([]); this.shown = null; return; }
    await this.loadDiff(this.open, ++this.diffGen);
    // What Merge may act on: the PR whose diff is drawn, as it was when drawn.
    if (gen === this.gen) this.shown = range.github && this.pr === pr ? { repo: this.repo, number: pr.number, headOid: pr.headOid, base: pr.base, baseOid: pr.baseOid } : null;
  }

  // One file's diff. `diffGen` is per diff: a newer pick or list load wins over this one.
  async loadDiff(path, diffGen) {
    const file = this.files.find((f) => f.path === path), range = this.range;
    if (!file || !range?.from || !range.to) return;
    if (range.github) {
      // GitHub's diff, read whole by loadFiles, which also counted what it cuts.
      if (diffGen !== this.diffGen || this.open !== path || this.range !== range) return;
      this.setLines(drawn(file.lines.length ? file.lines : ["No text diff available"]));
      return;
    }
    let lines, failed = false;
    try {
      const r = await this.git(["diff", ...DIFF, "--end-of-options", range.from, range.to, "--", path]);
      if (r.code !== 0) throw new Error(r.stderr);
      const all = r.stdout.replace(/\n$/, "").split("\n"), start = all.findIndex((l) => l.startsWith("@@"));
      // The header lines (a mode change, a submodule) come first, hunks or not.
      lines = start >= 0 ? [...headerLines(all.slice(0, start)), ...all.slice(start)] : headerLines(all);
      // Nothing this pane can draw: say so, and count it as cut so Merge stays off.
      if (!lines.length) { lines = ["No text diff available"]; failed = true; }
    } catch {
      lines = ["Cannot preview this diff (too large or unreadable)"]; failed = true;
    }
    if (diffGen !== this.diffGen || this.open !== path || this.range !== range) return;
    const label = visible(path), cut = this.cut.filter((c) => !c.startsWith(`${label}:`));
    if (failed) cut.push(`${label}: not shown`);
    cut.push(...lineCuts(label, lines));
    this.cut = cut;
    this.setLines(drawn(lines));
  }

  setLines(lines) {
    this.rowsGen = (this.rowsGen ?? 0) + 1;
    this.rows = diffRows(lines).map((r, i) => {
      const code = r.number === undefined ? null : lines[i].slice(1).replace(/\r$/, "");
      // raw: the line as it is in the file, for a copy, unless something in it can't be seen.
      return { ...r, text: visible(r.text), raw: code !== null && visible(untab(code)) === untab(code) ? code : null };
    });
    // Columns as drawn (tabs expanded, wide characters two), so the row's box fits its text.
    this.longest = Math.max(0, ...this.rows.map((r) => displayWidth(r.text)));
    this.gutterChars = Math.max(4, String(Math.max(0, ...this.rows.map((r) => r.number ?? 0))).length);
  }

  pick(path, cx) {
    if (this.open === path) return;
    const diffGen = ++this.diffGen;
    this.closeNote();
    this.open = path; this.setLines([]);
    cx.spawn(async (cx) => { await this.loadDiff(path, diffGen); cx.notify(); });
    cx.notify();
  }

  setMode(mode, cx) {
    if (this.mode === mode) return;
    this.mode = mode;
    this.reloadFiles(cx);
  }

  // One commit, picked on the line of stops.
  pickCommit(index, cx) {
    if (!this.commits[index] || (this.mode === "commits" && this.commitIndex === index)) return;
    this.mode = "commits"; this.commitIndex = index;
    this.reloadFiles(cx);
  }

  step(by, cx) {
    const next = this.commitIndex + by;
    if (next < 0 || next >= this.commits.length) return;
    this.commitIndex = next;
    this.reloadFiles(cx);
  }

  // A mode change or step runs even while the poll loads: its higher gen wins. The old list goes
  // at once, so nothing of the last mode shows under the new one's name.
  reloadFiles(cx) {
    const gen = ++this.gen;
    this.pending++;
    this.wait(cx);
    this.closeNote(); this.open = null; this.shown = null; this.files = []; this.range = null; this.cut = []; this.setLines([]);
    cx.spawn(async (cx) => {
      try { await this.loadFiles(gen); if (gen === this.gen && this.reads.state === "failed") this.reads.drop(); } catch (e) { if (gen === this.gen) { this.loadedState = null; this.reads.report(this.unread(e)); } }
      finally { this.pending--; cx.notify(); }
    });
    cx.notify();
  }

  // Notes. A note belongs to one line of one side of one file in one compared range: its line
  // numbers mean nothing in another, so it shows only there and names its commit when sent.
  rangeKey() { return `${this.range?.from ?? ""}..${this.range?.to ?? ""}`; }
  // The reviewed work a note belongs to: it goes only to that work's agent.
  targetKey() { return JSON.stringify([this.on ?? null, this.root, this.repo, this.pr ? this.pr.number : null, this.pr ? this.pr.head : this.branch]); }
  unsent() { const t = this.targetKey(); return this.notes.filter((n) => !n.sent && n.target === t); }

  startNote(row, cx) {
    if (!this.open || row.number === undefined) return;
    // A removed line's number is on the old side: GitHub's old side is the merge base it found.
    const r = this.range, old = row.side === "old";
    const at = !old ? short(r?.to) : r?.github ? (this.mergeBase ? short(this.mergeBase) : "the PR's merge base") : short(r?.from);
    this.closeNote();
    this.editing = { path: this.open, line: row.number, side: row.side, range: this.rangeKey(), target: this.targetKey(), at };
    const draft = this.drafts?.get(this.spot());
    this.editing.draft = Boolean(draft);
    this.input.set_value(draft ?? "");
    this.input.focus();
    cx.notify();
  }

  // Closing the box keeps what was typed for its line, until it is saved or emptied.
  spot() { const { path, line, side, range, target } = this.editing; return JSON.stringify([target, range, path, side, line]); }
  closeNote() {
    if (!this.editing) return;
    const text = this.input.value();
    this.drafts ??= new Map();
    if (text.trim()) this.drafts.set(this.spot(), text); else this.drafts.delete(this.spot());
    this.editing = null; this.input.set_value("");
  }

  saveNote(cx) {
    const text = this.input.value().trim();
    // A note is sent whole or not at all: one longer than a message carries is refused here.
    if (text.length > NOTE_MAX) { this.status = `A note holds at most ${NOTE_MAX} characters`; cx.notify(); return; }
    if (this.editing && text) this.notes.push({ id: this.nextNote++, ...this.editing, text, sent: false });
    if (this.editing) this.drafts?.delete(this.spot());
    this.editing = null; this.input.set_value(""); this.handle.focus();
    cx.notify();
  }

  // A fork's PR has no local owner: a local branch of the same name is other work.
  // `rootOf`: each candidate folder's git root. By default the roots the last Send read (render and
  // the 1 s timer call this, so it runs no git); a folder not read yet counts until Send reads it.
  owner(rootOf = (cwd) => this.roots?.get(cwd)) {
    if (this.pr?.crossRepo) return null;
    return ownerAgent(agents(), panes(), this.ownerBranch(), focused()?.tab ?? null, this.root, this.on ?? null, rootOf);
  }
  ownerBranch() { return this.pr ? this.pr.head : this.branch; }
  // What the Send buttons show, with no git: while a candidate folder's root is unread, the owner
  // isn't known (a nested repo's agent may be the one named), so Send stays on and its click reads
  // the roots and decides. Without that, a busy nested agent would keep Send off and the idle owner
  // unreachable.
  sendGate() {
    const folders = this.pr?.crossRepo ? [] : ownerFolders(agents(), panes(), this.ownerBranch(), this.root, this.on ?? null);
    if (folders.some((cwd) => !this.roots?.has(cwd))) return { owner: null, block: null };
    const owner = this.owner();
    return { owner, block: sendBlock(owner) };
  }

  // The one place text reaches a terminal. At the click, each candidate folder's git root is read
  // (`rev-parse --show-toplevel` there, with READ: that folder's config is an agent's to write);
  // then the owner and its status are read again, and the send goes out in the same turn as that check.
  // Only Send reads these roots, never a poll or a render. No owner check comes before the reads:
  // one made on unread roots could pick a nested repo's busy agent and refuse the real owner.
  // `by`: the button that was pressed. One message at a time: two at once could run together.
  send(text, sent, cx, left = 0, by = this.acts.notes.of(sent[0]?.id)) {
    if (this.sending?.busy() || sent.some((n) => n.sent)) return;
    this.status = null;
    this.sending = by;
    by.start(cx, text, sent, left);
  }

  async deliver(go, text, sent, left) {
    const target = this.targetKey(), root = this.root, on = this.on;
    if (sent.some((n) => n.target !== target)) throw failure("These notes are for other work. Look again.");
    const folders = ownerFolders(agents(), panes(), this.ownerBranch(), root, on ?? null);
    const roots = new Map(await Promise.all(folders.map(async (cwd) => {
      const r = await this.git(["rev-parse", "--show-toplevel"], cwd, 5000, go.exec).catch(() => null);
      return [cwd, r?.code === 0 ? r.stdout.trim() : null];
    })));
    go.check(); // stopped meanwhile: those roots say nothing
    if (this.root !== root || this.on !== on || this.targetKey() !== target) throw failure("Not sent. The pane moved to other work, so look again.");
    this.roots = roots;
    // Strict: a folder whose root wasn't read just now (an agent that moved) doesn't count.
    const agent = this.owner((cwd) => roots.get(cwd) ?? null);
    const block = sendBlock(agent);
    if (block) throw failure(`Not sent. ${block}.`);
    go.commit(); // a message on its way can't be called back
    // Same turn as the check above: nothing can run between it and the send leaving.
    let r;
    try { r = await hc(["send", agent.address, text]); } catch (e) { throw failure(`Couldn't tell if ${agentName(agent)} got it. Look at its terminal before you send again.`, visible(String(e?.message ?? e))); }
    if (r.code !== 0) throw failure(`${agentName(agent)} didn't take the message.`, (r.stderr || r.stdout).trim());
    for (const n of sent) n.sent = true;
    if (this.fixes.state === "failed" && !this.unsent().length) this.fixes.drop(); // nothing is left to try again
    this.status = left ? `Sent ${sent.length} ${sent.length === 1 ? "note" : "notes"} to ${agentName(agent)}; ${left} more didn't fit, click again` : `Sent to ${agentName(agent)}`;
  }

  // Every unsent note that fits, as one message. Read again on Try again: notes come and go.
  askFix(cx) {
    const unsent = this.unsent(), batch = fixBatch(unsent, this.pr);
    if (batch.length) this.send(fixMessage(batch, this.pr), batch, cx, unsent.length - batch.length, this.fixes);
    else { this.fixes.drop(); cx.notify(); }
  }

  openOnGithub() {
    const url = githubUrl(this.pr?.url);
    if (url) run("browser.open", { url, place: "right" });
  }

  // Why Merge is off, or null: the PR's own state, plus this pane's (the whole PR drawn, nothing cut).
  mergeOff() {
    if (this.merging?.busy()) return "Merging";
    if (this.loading || this.pending > 0) return "Loading";
    const block = mergeBlock(this.pr);
    if (block) return block;
    if (this.mode !== "whole") return "Review the whole PR to merge it";
    if (this.diffError) return this.diffError;
    if (!this.files.length) return "No changes to merge";
    if (!this.shown || this.shown.number !== this.pr.number || this.shown.headOid !== this.pr.headOid) return "Loading";
    if (this.cut.length) return `Part of the PR isn't shown (${this.cut[0]})`;
    return null;
  }

  // Merge takes two clicks within five seconds on the same drawn PR, then reads the PR again and
  // merges only the head and base that were drawn, as a merge commit.
  merge(cx) {
    if (this.mergeOff()) return;
    const shown = this.shown;
    const same = (a) => a && a.repo === shown.repo && a.number === shown.number && a.headOid === shown.headOid && a.base === shown.base && a.baseOid === shown.baseOid;
    if (!this.armed || Date.now() > this.armed.until || !same(this.armed.pr)) { this.armed = { until: Date.now() + 5000, pr: { ...shown } }; cx.notify(); return; }
    this.armed = null; this.status = null;
    this.merging = this.merges;
    this.merging.start(cx, shown);
  }

  async mergeNow(go, shown) {
    const moved = (why) => failure(`Not merged. ${why}.`);
    try {
      const now = await this.fetchPr(shown.number, null, shown.repo, go.exec);
      if (!now) throw moved("Couldn't read the PR again");
      const block = mergeBlock(now) ?? (now.headOid !== shown.headOid ? "New commits arrived since this pane drew the PR. Look again"
        : now.base !== shown.base ? `The PR now targets ${visible(now.base)}. Look again`
        : now.baseOid !== shown.baseOid ? `${visible(now.base)} moved since this pane drew the PR. Look again` : null);
      if (block) throw moved(block);
      go.commit(); // from here GitHub may have it: no Stop
      let r;
      try { r = await go.exec("gh", ["pr", "merge", String(shown.number), "-R", shown.repo, "--merge", "--match-head-commit", shown.headOid], { cwd: this.root, on: this.on, timeout: 60000 }); }
      catch (e) { throw failure(`Couldn't tell if PR ${shown.number} merged. Look on GitHub before you try again.`, visible(String(e?.message ?? e))); }
      if (r.code !== 0) throw failure("GitHub didn't merge it.", (r.stderr || r.stdout).trim());
      // A merge queue takes the request without merging yet: say which happened.
      const after = await this.fetchPr(shown.number, null, shown.repo, go.exec);
      this.status = after?.state === "MERGED" ? `Merged PR ${shown.number}`
        : after ? `Merge requested for PR ${shown.number}; GitHub hasn't merged it yet`
        : `Merge sent for PR ${shown.number}; couldn't read whether it merged`;
    } finally { this.load(go.cx, true); }
  }

  // What the open file shows under its diff in this range: its notes, and the open editor.
  fileNotes() {
    const key = this.rangeKey(), target = this.targetKey();
    const here = (n) => n.path === this.open && n.range === key && n.target === target;
    return { notes: this.notes.filter(here), editing: this.editing && this.editing.path === this.open && this.editing.range === key ? this.editing : null };
  }

  // A click on a row. The list takes one handler for all rows (one inside a row throws, and then
  // nothing draws), so the key says which row, and which lines it was drawn from.
  clickRow(key, cx) {
    this.list.letGo(cx);
    this.list.pressed(key);
    const [gen, i] = key.split(":").map(Number);
    if (gen === this.rowsGen && this.rows[i]) this.startNote(this.rows[i], cx);
  }

  gutter(size) { return Math.ceil(this.gutterChars * charWidth(size)) + 2; }

  diffRow(row, t, size, i, noted) {
    const height = rowHeight(size);
    if (row.kind === "@") return div().id(`r${i}`).w_full().px(16).h(height).flex_none().truncate().text_color(t.dim).child(lineText(this, row.text, i, t));
    const add = row.kind === "+", del = row.kind === "-";
    return h_flex().id(`r${i}`).relative().children(this.list.mark(t, `${this.rowsGen}:${i}`)).w_full().h(height).flex_none().gap(12).px(4)
      .when(add, (e) => e.bg(t.ansi2 + "22").text_color(t.ansi2))
      .when(del, (e) => e.bg(t.ansi1 + "22").text_color(t.ansi1).when(!look(t), (e) => e.line_through()))
      .when(row.number !== undefined, (e) => e.cursor_pointer().hover(lift(t)).active(sink))
      .child(div().w(this.gutter(size)).flex_none().text_right().text_color(noted ? look(t) ? t.foreground : t.accent : t.dim).when(noted, (e) => e.font_medium()).child(row.number === undefined ? "" : String(row.number)))
      // No ellipsis: a cut-off tail would hide code. The row's box is sized to the widest line.
      .child(div().flex_1().min_w(0).overflow_hidden().whitespace_nowrap().child(lineText(this, row.text, i, t)));
  }

  noteCard(n, t, owner, block) {
    // The look's card is as light as a button: its buttons take the pane's color to stand out on it.
    const on = look(t) ? { ...t, raised: t.background } : t;
    const where = n.side === "old" ? `removed line ${n.line}` : `line ${n.line}`;
    const act = this.acts.notes.of(n.id), says = n.sent ? null : act.line(on, { why: this.sending?.busy() ? "Another message is going out." : null });
    // A failed one has Try again in its line. Why it can't go now is said once, in the bottom row.
    const send = n.sent || act.state === "failed" ? null : act.button(on, { small: true, label: owner ? `Send to ${agentName(owner)}` : "Send to the agent",
      off: !act.busy() && (Boolean(block) || Boolean(this.sending?.busy())), press: (cx) => this.send(noteMessage(n, this.pr), [n], cx) });
    const remove = act.busy() ? null : plain(t, `drop-${n.id}`, "Remove", (_e, cx) => { this.notes = this.notes.filter((m) => m !== n); cx.notify(); }, true);
    const line = says && div().w_full().child(says);
    if (look(t)) {
      return noteBox(t, `note-${n.id}`, where, div().w_full().whitespace_normal().child(n.text), [
        remove,
        n.sent ? div().text_color(t.dim).child(`Sent to ${agentName(owner)}`) : send,
        n.sent ? null : line,
      ].filter(Boolean));
    }
    return div().id(`note-${n.id}`).flex_none().py(4).px(16).child(
      v_flex().w_full().px(12).py(8).gap(8).rounded(RADIUS.card).border_1().border_color(t.input).bg(t.background).font_family(settings().ui_font_family).text_size(TEXT.body)
        .child(h_flex().gap(8).min_w(0).child(div().flex_none().font_semibold().child(`Your note on ${where}`)).child(div().flex_1().min_w(0).truncate().text_color(t.muted).child(n.text)))
        .child(h_flex().gap(8).children([n.sent ? div().text_color(t.dim).child(`Sent to ${agentName(owner)}`) : send, remove].filter(Boolean)))
        .when(!n.sent && line !== null, (e) => e.child(line)));
  }

  editor(t) {
    const where = `${this.editing.side === "old" ? "removed line" : "line"} ${this.editing.line}${this.editing.draft ? ", as you left it" : ""}`;
    const escape = (e, cx) => { if (e.key === "escape") { this.closeNote(); this.handle.focus(); cx.stop_propagation(); cx.notify(); } };
    const field = div().id("note-input").h(28).px(8).flex().items_center().rounded(RADIUS.control).border_1().border_color(this.typing ? look(t) ? t.ring : t.accent : t.input)
      .on_mouse_down("left", (_e, cx) => cx.stop_propagation()).child(Input.new(this.input).h_full().text_size(TEXT.body).text_color(t.foreground));
    if (look(t)) return noteBox(t, "note-editor", where, field, []).on_key_down(escape);
    return div().id("note-editor").flex_none().py(4).px(16).child(
      v_flex().w_full().px(12).py(8).gap(8).rounded(RADIUS.card).border_1().border_color(t.accent).bg(t.background).font_family(settings().ui_font_family).text_size(TEXT.body)
        .on_key_down(escape)
        .child(div().font_semibold().child(`Your note on ${where}`))
        .child(field));
  }

  render(cx) {
    const t = theme(), size = settings().font_size ?? 12;
    startRows(this);
    const add = this.files.reduce((n, f) => n + f.add, 0), del = this.files.reduce((n, f) => n + f.del, 0);
    const { notes, editing } = this.fileNotes(), { owner, block } = this.sendGate();
    const unsent = this.unsent(), batch = fixBatch(unsent, this.pr);
    const mergeOff = this.mergeOff();
    const { fixes, merges, reads } = this, sending = Boolean(this.sending?.busy());
    const fixOff = !unsent.length ? "Click a line to write the agent a note" : block;
    const spot = (n) => `${n.side}:${n.line}`, noted = new Set([...notes, ...(editing ? [editing] : [])].map(spot));
    const modeLabel = (m) => m.key === "whole" && !this.pr ? "Whole branch" : m.label;
    const commit = this.mode === "commits" ? this.commits?.[this.commitIndex] : null;
    const drawnLines = div().flex_1().min_h(0).relative().pt(12).font_family(settings().font_family ?? "JetBrains Mono").text_size(size)
      .child(sideways(this, div().id("diff-x").size_full().overflow_x_scrollbar(), div().w_full().min_w(Math.max(300, this.longest * charWidth(size) + this.gutter(size) + 40) + (this.find.shown ? this.find.parts ?? 0 : 0)).h_full()
          .child(v_virtual_list("diff-rows", this.rows.length, rowHeight(size), (i) => `${this.rowsGen}:${i}`,
            (range) => this.rows.slice(range.start, range.end).map((row, k) => this.diffRow(row, t, size, range.start + k, row.number !== undefined && noted.has(`${row.side}:${row.number}`))))
            .on_item_click((key, cx) => this.clickRow(key, cx)).on_item_secondary_click((key, _e, cx) => this.list.press(key, cx)).track_scroll(this.lineScroll).size_full()), ({ line, column }) => 4 + this.gutter(size) + 12 + displayWidth((this.rows[line]?.text ?? "").slice(0, column)) * size * 0.6))
      .child(Scrollbar.vertical("diff-rows").viewport_from_layout().absolute().inset_0())
      .when(!this.rows.length, (e) => e.child(div().absolute().inset_0().flex().font_family(settings().ui_font_family)
        .child(this.reading() ? waiting(t, "diff-loading", "Reading the change", this.readingAt ?? Date.now())
          : !this.files.length && reads.state === "failed" ? div().size_full().flex().items_center().justify_center().p(24).child(div().w(280).child(reads.line(t)))
          : quiet(div, t, this.message ? { id: "diff-message", title: this.message }
          : this.files.length ? { id: "diff-pick", title: "Pick a file", hint: "Its changes show here." }
          : { id: "diff-none", title: "No changes" }))));
    const code = this.find.area(v_flex().flex_1().min_h(0).child(drawnLines), t, cx);
    const noteList = notes.length > 0 || editing ? v_flex().id("diff-notes").flex_none().max_h(NOTES_MAX_H).overflow_y_scroll().py(8).border_t(1).border_color(t.border)
      .when(Boolean(editing), (e) => e.child(this.editor(t))).children(notes.map((n) => this.noteCard(n, t, owner, block))) : null;
    // What went wrong last, else the news, then why a button is off: said here, not left to a tooltip.
    const wrong = [merges, fixes, reads].find((a) => a.state === "failed" && (a !== reads || this.files.length));
    const failed = wrong ? wrong.line(t, { why: wrong === merges ? mergeOff : wrong === fixes ? (unsent.length ? block : null) ?? (sending ? "Another message is going out" : null) : null }) : null;
    const stopped = [merges, fixes].find((a) => a.state === "stopped");
    const news = this.status ?? (stopped ? `Stopped. ${stopped.spec.stopped}` : this.cut.length ? `Not all shown: ${this.cut.join("; ")}` : this.rows.length ? this.message ?? (look(t) ? checkWords(this.pr) : "") : "");
    const why = [this.pr && this.files.length && mergeOff && mergeOff !== "Loading" && mergeOff !== "Merging" && (this.status || stopped || !this.cut.length) ? `Can't merge: ${mergeOff}` : null, this.rows.length && !sending ? fixOff : null].filter(Boolean).join(" · ");
    const words = h_flex().flex_1().min_w(STATUS_MIN).gap(8).items_center().text_size(TEXT.meta)
      .child(div().min_w(0).truncate().text_color(t.muted).child(news))
      .when(!failed && (this.status === GITHUB_DOWN || (reads.busy() && this.files.length > 0)), (e) => e.child(reads.button(t, { small: true, press: (cx) => this.readAgain(cx) })));
    const bar = h_flex().flex_none().flex_wrap().gap(12).px(16).py(12).items_center().border_t(1).border_color(t.border)
      .when(Boolean(why) && !failed, (e) => e.child(div().id("diff-why").w_full().text_size(TEXT.meta).text_color(t.dim).whitespace_normal().child(why)))
      .child(failed ? div().flex_1().min_w(STATUS_MIN).child(failed) : words)
      .when(fixes.state !== "failed", (e) => e.child(fixes.button(t, { off: !fixes.busy() && (Boolean(fixOff) || sending), press: (cx) => this.askFix(cx) })));
    const said = (cut) => subtitle(this.pr && { ...this.pr, head: cut(this.pr.head) }, cut(this.branch), this.base, this.repo);
    // The two rows at the top: what is on review, then the ways to look at it and what to do with it.
    const rows = [
      prRow(this, t, headRow(t, "diff-head").children(paneName(t, "Diff", title(this.pr, this.branch), said(shortBranch), said((name) => name)))),
      toolRow(t, "diff-bar").child(segments(t, "diff-modes", MODES.map((m) => ({ id: `mode-${m.key}`, label: modeLabel(m), on: this.mode === m.key, press: (cx) => this.setMode(m.key, cx) }))))
        .child(div().flex_1())
        .when(Boolean(githubUrl(this.pr?.url)), (e) => e.child(plain(t, "open-github", "GitHub", () => this.openOnGithub(), true, true).tooltip("Open on GitHub")))
        .when(Boolean(this.pr) && merges.state !== "failed", (e) => e.child(merges.button(t, { small: true, primary: true, label: this.armed && Date.now() < this.armed.until ? `Merge PR ${this.armed.pr.number} into ${visible(this.armed.pr.repo)} ${visible(this.armed.pr.base)}?` : "Merge",
          off: Boolean(mergeOff) && !merges.busy(), press: (cx) => this.merge(cx) }))),
    ];
    const own = look(t);
    if (own) {
      const width = (this.width ?? 720) / (settings().zoom || 1);
      const beside = reaches(width, BESIDE_W, this.beside);
      if (this.width) this.beside = beside; // a guess before the first layout is no answer to hold to
      return this.filter.area(v_flex().id("astrolabe-diff")).size_full().min_h(0).overflow_hidden().bg(t.background).text_color(t.foreground).text_size(TEXT.body).track_focus(this.handle)
        .on_size_change(({ width }, cx) => { if (width !== this.width) { this.width = width; cx.notify(); } })
        .child(diffLook(t, {
          rows,
          commits: (this.commits ?? []).map((c) => ({ sha: c.sha, parents: c.parents, subject: visible(c.subject) })), capped: (this.commits?.length ?? 0) >= MAX_COMMITS, lastLook: this.lastLookKnown === false ? null : this.lastLook, picked: this.mode === "commits" ? this.commitIndex : null,
          width, beside, hue: spaceHue(t, focused()?.space, shared("space.colors")) ?? own.hues[0], onCommit: (i, cx) => this.pickCommit(i, cx),
          filter: this.filter, shown: this.shownFiles, scroll: this.fileScroll, files: this.files, totals: `+${add} -${del}`, path: this.open, onFile: (path, cx) => this.pick(path, cx), filePicked: (path) => filePicked(this, path), click: (path, go) => fileClick(this, path, go), fileRow: (path, el) => fileRow(this, t, path, el), mono: settings().font_family ?? "JetBrains Mono", show: visible, minCode: DIFF_MIN,
          code, notes: noteList, bar,
        }));
    }
    return this.filter.area(v_flex().id("astrolabe-diff")).size_full().min_h(0).overflow_hidden().bg(t.background).text_color(t.foreground).text_size(TEXT.body)
      .track_focus(this.handle)
      .children(rows)
      .child(h_flex().flex_1().min_h(0)
        .child(v_flex().id("diff-nav").w(NAV_W).min_w(NAV_MIN).flex_shrink(1).h_full().p(12).gap(4).border_r(1).border_color(t.border).text_size(TEXT.meta)
          .children(this.filter.shown ? [this.filter.bar(t, this.shownFiles.length, this.files.length)] : [])
          .child(div().mb(4).text_color(t.muted).child(`${this.files.length} ${this.files.length === 1 ? "file" : "files"} · +${add} -${del}`))
          .child(div().flex_1().min_h(0).relative()
            .child(v_flex().id("diff-files").absolute().inset_0().overflow_y_scroll().track_scroll(this.fileScroll).gap(2).children(this.filter.words && !this.shownFiles.length ? [this.filter.none(t, "name")] : []).children(this.shownFiles.map((f) =>
              fileRow(this, t, f.path, h_flex().id(`file-${f.path}`)).px(8).py(4).gap(8).rounded(RADIUS.control).border_1().border_color("#00000000").cursor_pointer().font_family(settings().font_family ?? "JetBrains Mono")
                .when(this.open === f.path, (e) => e.bg(t.selected).border_color(faintAccent(t)).font_medium()).when(!filePicked(this, f.path), (e) => e.hover(lift(t)).active(sink))
                .on_click(fileClick(this, f.path, (_e, cx) => this.pick(f.path, cx))).tooltip(visible(f.path))
                .child(div().flex_1().min_w(0).child(this.filter.text(t, visible(f.path))))
                .child(div().flex_none().text_color(t.muted).child(f.binary ? "bin" : `+${f.add} -${f.del}`)))))
            .child(Scrollbar.vertical("diff-files").absolute().inset_0()))
          .when(this.mode === "commits" && (this.commits?.length ?? 0) > 0, (e) => e.child(h_flex().mt(4).gap(8).items_center()
            .child(div().id("commit-prev").px(8).rounded(RADIUS.control).cursor_pointer().text_color(this.commitIndex > 0 ? t.foreground : t.dim).hover(lift(t)).active(sink).on_click((_e, cx) => this.step(-1, cx)).child("‹"))
            .child(div().text_color(t.muted).child(`${this.commitIndex + 1} of ${this.commits.length}${this.commits.length >= MAX_COMMITS ? " (the newest)" : ""}`))
            .child(div().id("commit-next").px(8).rounded(RADIUS.control).cursor_pointer().text_color(this.commitIndex < this.commits.length - 1 ? t.foreground : t.dim).hover(lift(t)).active(sink).on_click((_e, cx) => this.step(1, cx)).child("›"))))
          .when(Boolean(commit), (e) => e.child(div().text_color(t.dim).truncate().child(visible(commit.subject)))))
        .child(v_flex().flex_1().min_w(DIFF_MIN).min_h(0).h_full() // h_flex centers its children: without h_full the bar floats mid-pane
          // The open file's whole path, wrapped (gpui breaks a long word where it must): the list
          // truncates it, and its end (conftest.py, build.rs) decides what runs it.
          .when(Boolean(this.open), (e) => e.child(div().id("diff-path").flex_none().w_full().min_w(0).px(16).pt(12).text_size(TEXT.meta).text_color(t.muted)
            .font_family(settings().font_family ?? "JetBrains Mono").whitespace_normal().child(visible(this.open))))
          .child(code)
          // The file's notes and the editor sit under the diff: a row of the list can't hold a button.
          .when(Boolean(noteList), (e) => e.child(noteList))
          .child(bar)));
  }
}
