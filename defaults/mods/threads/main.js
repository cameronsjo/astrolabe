// FORK(threads): labels each agent with its repo, its thread and, for Antigravity, its
// conversation title. A port of the dotfiles herdr-threads script, which a LaunchAgent ran;
// astrolabe-agents (project, repo and agent-title labels) and auto-sort (repo) read them.
//
// Every thirty seconds, for each live agent on this computer (a terminal that reports a status
// or was given a name):
// - repo=<name>: the git repo of its foreground folder (a worktree names its main checkout),
//   else that folder's own name. Written only when it differs.
// - project=<thread>: from <app home>/threads.rules ("<thread><TAB><regex>", # comments), the
//   first rule matching its title, else its tab's name, else its folder. Only while it has no
//   project label; threads.relabel overwrites one a rule matches.
// - agent-title=<title> for Antigravity (agy), which never retitles its terminal: its
//   conversation's title from agy's summary database, else its first prompt.
//
// Runs in the background, with no block of its own (src/window/fork_mods.rs).

import { View, div } from "gpui-kit";
import { terminals, agents, spaces, exec, hc, home, appHome, readTextFile, writeTextFile, notify, checking, nextCommand } from "herdr";

const EVERY = 30 * 1000;
// The first look waits for the app to settle (and stays out of the window tests' clock).
const START = 5 * 1000;
// A folder's repo is asked of git again after this long.
const REPO_TTL = 10 * 60 * 1000;
const REPO_CACHE = 256;
const TIMEOUT = 5000;
// The most labels a preview lists.
const LISTED = 12;
// Longest label value written; an agy title is at most this.
const LONGEST = 200;
// agy's preview stands in for an untitled conversation, cut to this many characters.
const PREVIEW = 80;
// Read-only through Homebrew's sqlite3: macOS's /usr/bin/sqlite3 cannot open agy's WAL
// database read-only, and a read-write open of another app's database is not worth a title.
const SQLITE = "/opt/homebrew/opt/sqlite/bin/sqlite3";
const AGY_DB = ".gemini/antigravity-cli/conversation_summaries.db";
const UUID = /^[0-9a-f-]{36}$/;
const GIT_READ = ["--no-optional-locks", "-c", "core.fsmonitor=false"];

const trim = (folder) => (folder ?? "").replace(/[\\/]+$/, "");
const base = (folder) => trim(folder).split(/[\\/]/).pop() ?? "";
const text = (v) => (typeof v === "string" ? v : "");
// A label value on one line: any process can set the text it comes from.
const oneLine = (v) => text(v).replace(/[\p{C}\p{Zl}\p{Zp}]+/gu, " ").trim().slice(0, LONGEST);

// "<thread>\t<regex>" lines, comments and blanks skipped. Case-insensitive; a regex JavaScript
// can't read lands in "bad" (thread, source, why) instead of matching nothing in silence.
function parseRules(source) {
  const rules = [], bad = [];
  for (const line of text(source).split(/\r?\n/)) {
    const tab = line.indexOf("\t");
    if (tab < 0) continue;
    const thread = line.slice(0, tab), re = line.slice(tab + 1);
    if (!thread || thread.startsWith("#") || !re) continue;
    try {
      rules.push({ thread, re: new RegExp(re, "i") });
    } catch (e) {
      bad.push({ thread, source: re, why: e?.message ?? String(e) });
    }
  }
  return { rules, bad };
}

// The agent's title without the spinner or glyph a harness puts first.
const stripLead = (title) => text(title).replace(/^[^\p{L}\p{N}]+/u, "");
// The tab's name in a "where" label ("<space> / <tab>").
function tabOf(where) {
  const w = text(where), at = w.indexOf("/ ");
  return at < 0 ? w : w.slice(at + 2);
}

// The thread for the first candidate any rule matches (best candidate first), or "".
function matchThread(rules, candidates) {
  for (const hay of candidates) {
    if (!hay) continue;
    for (const { thread, re } of rules) if (re.test(hay)) return thread;
  }
  return "";
}

// A folder's repo name from git's common dir (the main checkout's .git for a worktree), or
// the folder's own name when it is no repo (common null) or a bare one.
function repoName(cwd, common) {
  const c = trim(common);
  return /[\\/]\.git$/.test(c) ? base(c.slice(0, -5)) : base(cwd);
}

// agy's conversation id from "lsof -p" output: the presence/<id> file it holds. Only an id of
// 36 hex digits and dashes comes back, since it goes into SQL.
function agyId(lsof) {
  const m = /presence\/([0-9a-f-]{36})/.exec(text(lsof));
  return m && UUID.test(m[1]) ? m[1] : null;
}
const agySql = (id) => {
  if (!UUID.test(id)) throw new Error("not a conversation id: " + id);
  return "select coalesce(nullif(title, ''), substr(replace(preview, char(10), ' '), 1, " + PREVIEW + ")) from conversation_summaries where conversation_id = '" + id + "'";
};

// Which agents to look at: live, on this computer, reporting a status or named.
function local(all, agentList, spaceList) {
  const machineOf = new Map(spaceList.map((s) => [s.id, s.machine]));
  const spaceOf = new Map(agentList.map((a) => [a.address, a.space]));
  return all.filter((t) => {
    if (t?.state !== "live" || typeof t.address !== "string" || (t.status == null && t.name == null)) return false;
    // A remote terminal's address carries its machine ("vps/t1").
    if (t.address.includes("/")) return false;
    const space = spaceOf.get(t.address);
    return space === undefined || machineOf.get(space) === null;
  });
}

// The labels to write for one agent: [[key, value], ...]. "seen": {title, where, cwd, repo,
// agyTitle} as looked up; "relabel": replace a project label a rule matches.
// A look that writes "repo" leaves "project" for the next one: auto-sort moves a new session
// on its repo label within seconds, and leaves any session with a project label where it is.
function plan(labels, seen, rules, relabel) {
  const out = [];
  const repo = oneLine(seen.repo);
  if (repo && repo !== text(labels.repo)) out.push(["repo", repo]);
  const agy = oneLine(seen.agyTitle);
  if (agy && agy !== text(labels["agent-title"])) out.push(["agent-title", agy]);
  const current = text(labels.project);
  if ((!current || relabel) && !out.some(([key]) => key === "repo")) {
    const tab = tabOf(seen.where);
    const thread = matchThread(rules, [agy || stripLead(seen.title) || tab, tab, text(seen.cwd)]);
    if (thread && thread !== current) out.push(["project", thread]);
  }
  return out;
}

export default class Threads extends View {
  init(_props, cx) {
    if (checking()) return;
    this.repos = new Map();
    this.agyIds = new Map();
    this.rulesText = null;
    this.rules = [];
    this.reported = null;
    this.queue = Promise.resolve();
    this.looking = false;
    cx.spawn(async () => {
      await new Promise((done) => cx.timer.after(START, done));
      this.tick();
      cx.timer.every(EVERY, () => this.tick());
    });
    cx.spawn(async () => {
      for (;;) {
        const command = await nextCommand();
        // One bad command must not end the loop: later ones would go nowhere.
        try {
          await this.command(command);
        } catch (e) {
          notify({ title: "Threads", body: command + " failed: " + (e?.message ?? e), level: "error" });
        }
      }
    });
  }

  // One pass at a time: a command waits for the look in progress.
  run(options) {
    const next = this.queue.then(() => this.pass(options));
    this.queue = next.catch(() => {});
    return next;
  }

  // A look still running (a slow git or lsof) takes this tick's place: stacked looks would
  // repeat the same work back to back. Commands still queue behind it.
  tick() {
    if (localStorage.getItem("off") || this.looking) return Promise.resolve([]);
    this.looking = true;
    return this.run({})
      .catch((e) => console.log("threads: look failed: " + (e?.message ?? e)))
      .finally(() => { this.looking = false; });
  }

  async command(command) {
    if (command === "on" || command === "off") {
      localStorage.setItem("off", command === "off" ? "1" : "");
      notify({ title: "Threads", body: command === "off" ? "Off. Agents keep the labels they have." : "On. Agents get repo, thread and title labels.", level: "info" });
    } else if (command === "preview") {
      const rows = await this.run({ dry: true, relabel: false });
      const lines = rows.slice(0, LISTED).map((r) => r.address + ": " + r.key + "=" + r.value);
      if (rows.length > LISTED) lines.push("and " + (rows.length - LISTED) + " more");
      notify({ title: "Threads", body: lines.length ? "Would set:\n" + lines.join("\n") : "Every agent has the labels it would get.", level: "info" });
    } else if (command === "relabel") {
      const rows = await this.run({ relabel: true });
      const threads = rows.filter((r) => r.key === "project").length;
      notify({ title: "Threads", body: threads ? "Relabeled " + threads + " agent" + (threads === 1 ? "" : "s") + " from the rules." : "No project label changed.", level: "info" });
    } else {
      throw new Error("use preview, relabel, on or off");
    }
  }

  // Re-reads the rules when the file's text changed; reports each bad regex once per edit.
  // Migrates legacy `~/.config/herdr-app/threads.rules` into `<app home>/threads.rules` when absent.
  async loadRules() {
    const path = trim(appHome()) + "/threads.rules";
    let source = null;
    let sourcePath = path;
    try { source = await readTextFile(path); } catch { source = null; }
    if (source == null) {
      const legacy = trim(home()) + "/.config/herdr-app/threads.rules";
      if (legacy !== path) {
        try { source = await readTextFile(legacy); } catch { source = null; }
        if (source != null) {
          sourcePath = legacy;
          if (!checking() && typeof writeTextFile === "function") {
            try { await writeTextFile(path, source, null); sourcePath = path; } catch {}
          }
        }
      }
    }
    if (source === this.rulesText) return;
    this.rulesText = source;
    const { rules, bad } = parseRules(source);
    this.rules = rules;
    if (bad.length) {
      const body = bad.map((b) => b.thread + ": " + b.source + " (" + b.why + ")").join("\n");
      console.log("threads: rules in " + sourcePath + " that are not valid regexes, skipped: " + body);
      notify({ title: "Threads", body: "Rules skipped, not valid regexes:\n" + body, level: "warning" });
    }
  }

  async repoOf(cwd, now) {
    if (!cwd) return "";
    const hit = this.repos.get(cwd);
    if (hit && now - hit.at < REPO_TTL) return hit.repo;
    let repo;
    try {
      // Reads only: no index refresh or lock, no fsmonitor program from a config an agent wrote.
      const r = await exec("git", [...GIT_READ, "-C", cwd, "rev-parse", "--path-format=absolute", "--git-common-dir"], { cwd, timeout: TIMEOUT });
      if (r.code === 0) repo = repoName(cwd, r.stdout.trim());
      else if (/not a git repository/i.test(r.stderr)) repo = repoName(cwd, null);
      else {
        // Any other failure (dubious ownership, no git, an old git) says nothing about the
        // folder: no label, and asked again next look rather than cached as a wrong name.
        console.log("threads: git in " + cwd + " exited " + r.code + ": " + text(r.stderr).trim());
        return "";
      }
    } catch {
      // No such folder (exec can't start there): no repo label.
      repo = "";
    }
    this.repos.delete(cwd);
    if (this.repos.size >= REPO_CACHE) this.repos.delete(this.repos.keys().next().value);
    this.repos.set(cwd, { repo, at: now });
    return repo;
  }

  async agyTitle(address, pid) {
    if (!/^\d+$/.test(String(pid ?? ""))) return "";
    this.agyIds ??= new Map();
    const key = `${address ?? ""}:${pid}`;
    let id = this.agyIds.get(key);
    try {
      if (!id) {
        const l = await exec("lsof", ["-p", String(pid)], { timeout: TIMEOUT });
        id = agyId(l.stdout);
        if (!id) return "";
        this.agyIds.set(key, id);
      }
      const r = await exec(SQLITE, ["-readonly", trim(home()) + "/" + AGY_DB, agySql(id)], { timeout: TIMEOUT });
      return r.code === 0 ? r.stdout.trim() : "";
    } catch {
      // No lsof, no Homebrew sqlite3: no title.
      return "";
    }
  }

  // The foreground process: from the app's terminal record, else "hc get" (null: it closed).
  async foreground(t) {
    if (t.foreground && typeof t.foreground === "object") return t.foreground;
    try {
      const r = await hc(["get", t.address, "--json"]);
      if (r.code !== 0) return null;
      return JSON.parse(r.stdout)?.foreground ?? {};
    } catch {
      return null;
    }
  }

  // One look. Returns the labels it set (or, dry, would set): [{address, key, value}].
  async pass({ dry = false, relabel = false }) {
    await this.loadRules();
    const now = Date.now();
    const done = [];
    const live = local(terminals(), agents(), spaces());
    if (this.agyIds?.size) {
      const byAddress = new Map(live.map((t) => [t.address, t]));
      for (const key of [...this.agyIds.keys()]) {
        const sep = key.lastIndexOf(":");
        const addr = sep >= 0 ? key.slice(0, sep) : key;
        const pid = sep >= 0 ? key.slice(sep + 1) : "";
        const t = byAddress.get(addr);
        if (!t || (t.foreground?.pid != null && String(t.foreground.pid) !== pid)) this.agyIds.delete(key);
      }
    }
    for (const t of live) {
      try {
        const fg = await this.foreground(t);
        if (fg === null) continue;
        const cwd = text(fg.cwd) || text(t.cwd);
        const seen = {
          title: t.title, where: t.labels?.where, cwd,
          repo: await this.repoOf(cwd, now),
          agyTitle: fg.name === "agy" ? await this.agyTitle(t.address, fg.pid) : "",
        };
        for (const [key, value] of plan(t.labels ?? {}, seen, this.rules, relabel)) {
          if (!dry) {
            const r = await hc(["label", t.address, key + "=" + value]);
            if (r.code !== 0) {
              // Closed since the list was read: skip it.
              if (terminals().some((x) => x.address === t.address && x.state === "live")) console.log("threads: label " + t.address + " " + key + " failed: " + (r.stderr || r.stdout).trim());
              break;
            }
          }
          done.push({ address: t.address, key, value });
        }
      } catch (e) {
        console.log("threads: " + t.address + " skipped: " + (e?.message ?? e));
      }
    }
    return done;
  }

  render() {
    return div();
  }
}
