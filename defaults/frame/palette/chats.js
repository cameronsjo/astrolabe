// FORK(palette-chats): who to chat with. Return on a folder under "Start a chat in", or Tab on a
// project of this computer, lists the agents, each with who decides when it asks. tidy.js draws them.
//
// Every row starts with `session.start`, so it is built here from fixed names and the project's own
// record, checked again each time the list is made, or from the folder of the row that was picked.
// Nothing in shared state names a program or a mode: the list of installed agents only picks among
// PRESETS.

import { shared } from "herdr";
import { extraChatStartRows, PROJECT_WORDS, projectStarts, text } from "./fork.js";

// src/fork/astrolabe.rs SAFE_ACP_PRESETS, with a name for each and the order they show in
// (scripts/fork/palette-tidy.test.ts holds the two lists equal).
export const PRESETS = [["agy", "Antigravity"], ["claude-acp", "Claude"], ["pi-acp", "Pi"], ["gemini", "Gemini"], ["opencode", "OpenCode"], ["codex-acp", "Codex"]];
// These are also ordinary chats, so "Not installed" says which one it means.
const ALSO_CHATS = new Set(["claude-acp", "pi-acp", "codex-acp"]);

// What a chat starts with in a project that is set up for another agent: the mode that asks most.
const CAREFUL = [["claude", "claude-code", "manual"], ["codex", "codex", "read-only"]];

// Which study agents are here: `installed` in shared "astrolabe.acp_presets", which the app
// publishes. Not known yet: the one agent the palette always offered, and nothing is called missing.
function studyAgents(found) {
  const here = Array.isArray(found?.installed) ? new Set(found.installed) : null;
  return {
    here: PRESETS.filter(([preset]) => (here ? here.has(preset) : preset === "agy")),
    missing: here ? PRESETS.filter(([preset]) => !here.has(preset)).map(([preset, name]) => (ALSO_CHATS.has(preset) ? `${name} for Results` : name)) : [],
  };
}

const short = (model) => (model?.length > 24 ? `${model.slice(0, 23)}…` : model);
const chatRow = (args, head, title, meta) => ({ name: "session.start", args, id: `session.start:${JSON.stringify(args)}`, title, meta: meta.replace(/^./, (c) => c.toUpperCase()), head });

const words = (harness, mode) => PROJECT_WORDS[harness].modes[mode] ?? PROJECT_WORDS[harness].unrestricted;

// The careful starts in `folder`, leaving out the harness the project starts itself (`mine`).
const carefulRows = (folder, mine) => CAREFUL.filter(([, relay]) => relay !== mine).map(([harness, relay, mode]) =>
  chatRow({ harness: relay, folder, permission_mode: mode }, "Chat", PROJECT_WORDS[harness].label, words(harness, mode)));

// The relay asks only what an agent's own rules send to it, so the row never says "asks first". Pi
// has no such rules: its adapter runs what it likes.
const studyRows = (folder, here) => here.map(([preset, name]) =>
  chatRow({ harness: "acp", folder, preset }, "Results chat: can add to Results and open panes", name, preset === "pi-acp" ? PROJECT_WORDS.pi.unrestricted : "asks when it decides to"));

// The chats of a folder with no project: { rows, missing }. `study`: only the ones that can use Results.
export function chatsIn(folder, found, study) {
  const { here, missing } = studyAgents(found);
  return { rows: [...(study ? [] : carefulRows(folder)), ...studyRows(folder, here)], missing };
}

// The chats of the project whose row has `key`: { rows, missing }, or null when no project of this
// computer has it (any more). `found` is shared "astrolabe.acp_presets" as it was when the list
// opened: read again, a late one could move another agent under the person's Return.
export function chatsWith(key, found) {
  const data = shared("astrolabe.projects");
  for (const p of (Array.isArray(data?.projects) ? data.projects : []).slice(0, 50)) {
    if (p?.machine != null || typeof p?.folder !== "string" || !p.folder.trim()) continue;
    // The same checks as the project's own row: no row, no chats.
    const one = { projects: [p] }, own = [...projectStarts(one, "astrolabe"), ...extraChatStartRows(one, "astrolabe")].filter((e) => e.project.key === key);
    if (!own.length) continue;
    const mine = own.find((e) => e.name === "session.start" && e.args.harness !== "acp");
    const rows = mine ? [chatRow(mine.args, "Chat", PROJECT_WORDS[p.harness].label, [words(p.harness, p.mode), short(text(mine.args.model, 80))].filter(Boolean).join(" · "))] : [];
    const { here, missing } = studyAgents(found);
    rows.push(...carefulRows(p.folder, mine?.args.harness), ...studyRows(p.folder, here));
    return { rows, missing };
  }
  return null;
}
