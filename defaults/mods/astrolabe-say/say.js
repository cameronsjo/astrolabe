// FORK(say): what Astrolabe makes of a sentence, said or typed (docs/fork/say-it.md). Pure: no
// herdr import, so every sentence is tested in bun (scripts/fork/astrolabe-say.test.ts).
//
// `parse` turns words into one of the few things the bar can do. It never guesses at a name: when
// a word only sounds like one, it answers with the names it could be and the bar asks.

// Lowercase words with single spaces: "Open the diff, please!" → "open the diff please".
export const plain = (s) => String(s ?? "").toLowerCase().replace(/['’]/g, "").replace(/[^\p{L}\p{N}]+/gu, " ").trim();
const words = (s) => plain(s).split(" ").filter(Boolean);

// Control and format characters dropped and line breaks made spaces: what is shown is what is sent.
export const clean = (s, max = 300) => Array.from(String(s ?? "").replace(/[\p{Cc}\p{Zl}\p{Zp}]+/gu, " ").replace(/[\p{Cf}\p{Cs}]/gu, "").replace(/\s+/g, " ").trim()).slice(0, max).join("");

// How alike two words sound, by their letters: 1 the same, 0 nothing in common.
export function alike(a, b) {
  if (a === b) return 1;
  let row = Array.from({ length: b.length + 1 }, (_, i) => i);
  for (let i = 1; i <= a.length; i++) {
    const next = [i];
    for (let j = 1; j <= b.length; j++) next[j] = Math.min(next[j - 1] + 1, row[j] + 1, row[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
    row = next;
  }
  return 1 - row[b.length] / Math.max(a.length, b.length, 1);
}

// Words that say nothing about which one is meant.
const FILLER = new Set("a an the this that these my our your one ones agent agents project space tab session pane please now just me us to of for on in at from with and is it its up over out show open see look go switch take bring get let lets can could you would like want what whats how hows doing about".split(" "));
const CLOSE = 0.5, MOST = 3;

// Who a sentence means, among [{ id, name }]: { who } when it says the name, { maybe } when it only
// sounds like some, or {}.
export function who(text, list) {
  const said = ` ${plain(text)} `;
  const named = list.filter((p) => plain(p.name) && said.includes(` ${plain(p.name)} `));
  if (named.length) {
    const long = Math.max(...named.map((p) => plain(p.name).length));
    const best = named.filter((p) => plain(p.name).length === long);
    return best.length === 1 ? { who: best[0].id } : { maybe: best.slice(0, MOST).map((p) => p.id) };
  }
  const told = words(text).filter((w) => !FILLER.has(w));
  if (!told.length) return {};
  const scored = list.map((p) => {
    const parts = words(p.name).filter((w) => !FILLER.has(w));
    const score = parts.length ? parts.reduce((n, w) => n + Math.max(...told.map((t) => alike(w, t))), 0) / Math.max(parts.length, told.length) : 0;
    // Every word said is in the name ("login" for "login fix"): sure, when only one name has them.
    return { id: p.id, score, sure: parts.length > 0 && told.every((t) => parts.includes(t)) };
  });
  const sure = scored.filter((s) => s.sure);
  if (sure.length === 1) return { who: sure[0].id };
  const near = (sure.length ? sure : scored.filter((s) => s.score >= CLOSE)).sort((a, b) => b.score - a.score).slice(0, MOST);
  return near.length ? { maybe: near.map((s) => s.id) } : {};
}

// The name a sentence starts with, and the rest as it was said: "release notes to use main" →
// { who, rest: "use main" }. A name it only sounds like gives { maybe, rest }.
function leading(text, list, joins) {
  const parts = text.trim().split(/\s+/);
  const rest = (n) => parts.slice(n).join(" ").replace(joins, "");
  const whole = (n) => list.filter((p) => plain(p.name) && plain(p.name) === plain(parts.slice(0, n).join(" ")));
  for (let n = parts.length; n > 0; n--) {
    const hit = whole(n);
    if (hit.length) return { ...(hit.length === 1 ? { who: hit[0].id } : { maybe: hit.slice(0, MOST).map((p) => p.id) }), rest: rest(n) };
  }
  let best = null;
  for (const p of list) {
    const n = words(p.name).length;
    if (!n || n > parts.length) continue;
    const score = alike(plain(p.name), plain(parts.slice(0, n).join(" ")));
    if (score >= 0.6 && (!best || score > best.score)) best = { score, id: p.id, n };
  }
  return best ? { maybe: [best.id], rest: rest(best.n) } : { rest: text.trim() };
}

// The panes a person can ask for, by the words they use.
export const PANES = [
  { kind: "diff", label: "diff", mod: "astrolabe-diff", said: /\b(diffs?|changes|changed)\b/ },
  { kind: "doc", label: "doc", mod: "astrolabe-doc", agent: true, said: /\b(docs?|documents?)\b/ },
  { kind: "files", label: "files", mod: "files", said: /\bfiles?\b/ },
  { kind: "queue", label: "queue", mod: "astrolabe-queue", said: /\bqueue\b/ },
  { kind: "timeline", label: "timeline", mod: "astrolabe-timeline", agent: true, said: /\btimeline\b/ },
  { kind: "web", label: "browser", said: /\b(browser|web page|webpage)\b/ },
  { kind: "terminal", label: "terminal", said: /\b(terminal|shell)\b/ },
];

const POLITE = /^(?:(?:please|hey|ok|okay|so|um|uh|astrolabe|can you|could you|would you|go ahead and)[\s,]+)+/i;
const START = /^(?:start|spin up|fire up|launch|create|make|get|put|open|run|new)\s+(?:me\s+)?(?:(?:an?|another|the)\s+)?(?:new\s+)?(agent|claude code|claude|codex|pi|opencode|gemini)\b[\s,:]*(.*)$/i;
const TELL = /^(?:tell|answer|reply to|respond to|message|say to)\s+(.+)$/i;
// Only a click does these, whatever the sentence says after the word.
const CLICK = /^(?:(approve|allow|accept|merge|deny|refuse|reject|end|kill|stop|close|delete|remove|quit|restart|discard)\b|say (yes|no) to\b)\s*(.*)$/i;
const LEAD = /^(?:show(?: me)?|open|see|look at|go(?: back)? to|switch(?: over)? to|take me to|bring up|pull up|flip to|focus)\s+(?:the\s+)?/i;
const NTH = { first: 0, one: 0, 1: 0, second: 1, two: 1, 2: 1, third: 2, three: 2, 3: 2 };

// said: the sentence. now: { people: [{ id, name }], projects: [{ id, name }], scenes: [name] }.
export function parse(said, { people = [], projects = [], scenes = [] } = {}) {
  const text = clean(said).replace(POLITE, "").replace(/[\s.!?,]+$/, ""), t = plain(text);
  if (!t) return { do: "huh" };
  if (/^(undo( that| it)?|take (that|it) back|put (that|it) back|go back)$/.test(t)) return { do: "undo" };
  if (/^(no|nope|never ?mind|cancel|stop|wait|close|dismiss|not now|forget it|no thanks|thats all)$/.test(t)) return { do: "no" };
  if (/^(yes|yep|yeah|yes please|sure|go|go ahead|go for it|do it|start it|start)$/.test(t)) return { do: "yes" };
  if (/^(read|say) (it|them|that|your answers|answers|everything)? ?(aloud|out loud)$/.test(t)) return { do: "aloud", on: true };
  if (/^(stop reading|stop talking|be quiet|quiet|dont read)( aloud| out loud)?$/.test(t)) return { do: "aloud", on: false };

  const start = START.exec(text);
  if (start) {
    const harness = plain(start[1]) === "agent" ? null : plain(start[1]);
    const place = /^(?:on|in|for|at|inside)\s+(?:the\s+|my\s+)?(.*)$/i.exec(start[2]);
    const joins = /^(?:(?:project|space)\b\s*)?[,:]?\s*(?:(?:to|and|that will|which will)\s+)?/i;
    if (place) {
      const at = leading(place[1], projects, joins);
      if (at.who || at.maybe) return { do: "start", harness, brief: brief(at.rest), ...(at.who ? { project: at.who } : { projects: at.maybe }) };
      // "on the thing to do this": a place it doesn't know. "for the docs" with nothing after is work.
      const named = /^(.{1,40}?)\s+to\s+(.+)$/i.exec(place[1]);
      if (named) return { do: "start", harness, brief: brief(named[2]), unknown: clean(named[1], 40) };
      return { do: "start", harness, brief: brief(place[1]) };
    }
    return { do: "start", harness, brief: brief(start[2].replace(joins, "")) };
  }

  const tell = TELL.exec(text);
  if (tell) {
    const joins = /^[,:]?\s*(?:(?:to|that|with|saying)\s+)?/i;
    const it = /^(?:it|them|this one|this agent)\b\s*(.*)$/i.exec(tell[1]);
    if (it) return { do: "tell", it: true, words: message(it[1].replace(joins, "")) };
    const { rest, ...to } = leading(tell[1], people, joins);
    return { do: "tell", ...to, words: to.who || to.maybe ? message(rest) : message(tell[1]) };
  }

  const click = CLICK.exec(text);
  if (click) return { do: "click", verb: (click[1] ?? (click[2].toLowerCase() === "yes" ? "approve" : "deny")).toLowerCase(), ...who(click[3], people) };

  if (/\bneeds? (me|you|my|attention|an answer)\b|\bwaiting (on|for) (me|you)\b|^whats up$|\bcatch me up\b|^what needs\b|^what (do i need|is waiting|did i miss)/.test(t)) return { do: "needs" };
  const nth = /^(?:(?:show(?: me)?|open|go to|the|number|do|i mean) )*(first|second|third|one|two|three|1|2|3)(?: one)?$/.exec(t);
  if (nth) return { do: "nth", at: NTH[nth[1]] };

  const what = text.replace(LEAD, ""), asked = plain(what);
  const scene = scenes.find((s) => plain(s) && [plain(s), `${plain(s)} setup`, `${plain(s)} pane setup`, `${plain(s)} scene`, `scene ${plain(s)}`].includes(asked));
  if (scene) return { do: "scene", scene };

  // A name comes out first, so an agent called "docs cleanup" isn't a request for the doc.
  const names = (p) => plain(p.name) && ` ${asked} `.includes(` ${plain(p.name)} `);
  const person = people.find(names), whole = projects.find((p) => plain(p.name) === asked);
  if (whole && !person) return { do: "project", project: whole.id };
  const rest = person ? ` ${asked} `.replace(` ${plain(person.name)} `, " ").trim() : asked;
  const pane = PANES.find((p) => p.said.test(rest));
  if (pane) return { do: "pane", pane: pane.kind, ...(person ? who(asked, people) : who(rest.replace(pane.said, " "), people)) };

  const one = who(what, people);
  if (one.who) return { do: "show", ...one };
  const project = who(what, projects);
  if (project.who) return { do: "project", project: project.who };
  if (one.maybe) return { do: "show", ...one };
  return { do: "huh" };
}

const brief = (s) => { const b = clean(s, 2000); return b ? b[0].toUpperCase() + b.slice(1) : ""; };
// What an agent is told. A leading dash would read as a flag of the program that sends it.
const message = (s) => clean(s, 1000).replace(/^-+\s*/, "");

// A short tab name from what an agent is to do: "Fix the slow settings page" → "slow settings page".
export const nameOf = (b) => clean(b).replace(/[.!?].*$/, "").replace(/^(please )?(fix|add|make|write|find|check|clean up|speed up|look (into|at)|figure out)\s+/i, "").replace(/^(?:(?:why|how|the|a|an|our|my)\s+)+/i, "").split(" ").slice(0, 4).join(" ").toLowerCase();

const COUNT = ["Nothing", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine"];
const count = (n) => COUNT[n] ?? String(n);
// The one line for "what needs me": a count and no ids. need: how many wait on you. done: how many
// finished since you looked.
export function needsLine(need, done) {
  const first = need ? `${count(need)} ${need === 1 ? "needs" : "need"} you` : done ? "" : "Nothing needs you";
  const second = done ? `${need ? count(done).toLowerCase() : count(done)} ${done === 1 ? "is" : "are"} done` : "";
  return `${[first, second].filter(Boolean).join(", ")}.`;
}

const ASKED = { permission: "wants your approval", question: "has a question", auth: "needs you to sign in", error: "hit an error" };
export function stateOf(a) {
  if (a.status === "blocked") return (a.reason === "attention" && clean(a.attention, 70)) || ASKED[a.reason] || "needs you";
  return a.status === "done" ? "is done" : a.status === "working" ? "is working" : "is waiting for work";
}

export const agentName = (a) => clean(a?.pane_name, 40) || clean(a?.tab_name, 40) || clean(a?.title, 40) || clean(a?.program?.name, 40) || "agent";

// Why an agent can't be told something now, or null. The words are typed at its prompt and then
// Enter is pressed (`hc send`), so it has to be sitting at that prompt, and settled there: on an
// approval or a list of answers, that Enter would pick one. The Diff pane's notes go by the same
// rule (astrolabe-diff/review.js sendBlock). A question asked in plain words (the attention
// label) waits at the prompt.
export const SETTLED = 3000;
export function tellBlock(a, chat, now = Date.now()) {
  if (!a) return "That agent is gone.";
  const name = agentName(a);
  if (chat) return `${name} is a chat. Type your answer there.`;
  if (a.status === "working") return `${name} is still working. Tell it when it stops.`;
  if (a.status === "blocked" && a.reason !== "attention") return `${name} is showing choices. Pick one there.`;
  if (typeof a.since !== "number" || now - a.since < SETTLED) return `${name} just stopped. Say it again in a moment.`;
  return null;
}

// What a click-only word is answered with.
export function clickLine(verb) {
  if (verb === "merge") return "Merging needs your click.";
  if (verb === "approve" || verb === "allow" || verb === "accept") return "Approving needs your click.";
  if (verb === "deny" || verb === "refuse" || verb === "reject") return "Saying no needs your click.";
  return "Ending or closing things needs your click.";
}

// What the microphone said it can't do, as a line and what to do about it. The codes are
// src/fork/voice.rs's.
const MIC = {
  build: ["", ""],
  denied: ["Astrolabe can't use the microphone.", "Allow it in System Settings, Privacy & Security: Microphone and Speech Recognition."],
  model: ["This Mac has no speech recognition on it yet.", "Turn on Dictation in System Settings, Keyboard. Words are only ever read on this Mac."],
  mic: ["No microphone found.", "Plug one in, or type."],
  failed: ["The microphone stopped.", "Press ⌘E to try again, or type."],
};
export const micLine = (code) => MIC[code] ?? MIC.failed;
