// FORK(palette-chats): "Chat with…" in the palette. Tab on a project of this computer lists the
// agents it can chat with, each with who decides when it asks. tidy.js draws the rows.
//
// Every row starts with `session.start`, so it is built here from fixed names and the project's own
// record, checked again each time the list is made. Nothing in shared state names a program or a
// mode: the list of installed agents only picks among PRESETS.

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
    missing: here ? PRESETS.filter(([preset]) => !here.has(preset)).map(([preset, name]) => (ALSO_CHATS.has(preset) ? `${name} for Study` : name)) : [],
  };
}

const chatRow = (args, head, title, meta) => ({ name: "session.start", args, id: `session.start:${JSON.stringify(args)}`, title, meta: meta.replace(/^./, (c) => c.toUpperCase()), head });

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
    const words = (harness, mode) => PROJECT_WORDS[harness].modes[mode] ?? PROJECT_WORDS[harness].unrestricted;
    const rows = mine ? [chatRow(mine.args, "Chat", PROJECT_WORDS[p.harness].label, [words(p.harness, p.mode), text(mine.args.model, 24)].filter(Boolean).join(" · "))] : [];
    for (const [harness, relay, mode] of CAREFUL) {
      if (mine?.args.harness === relay) continue;
      rows.push(chatRow({ harness: relay, folder: p.folder, permission_mode: mode }, "Chat", PROJECT_WORDS[harness].label, words(harness, mode)));
    }
    const { here, missing } = studyAgents(found);
    // The relay asks only what an agent's own rules send to it, so the row never says "asks first". Pi
    // has no such rules: its adapter runs what it likes.
    for (const [preset, name] of here) rows.push(chatRow({ harness: "acp", folder: p.folder, preset }, "Study chat: can use Folio and open panes", name, preset === "pi-acp" ? PROJECT_WORDS.pi.unrestricted : "asks when it decides to"));
    return { rows, missing };
  }
  return null;
}
