// FORK(astrolabe-folio): what Folio says while it is empty, and connecting Claude Code to it.
//
// Connect runs `claude mcp add` with a fixed command: the Folio server of `astrolabe-ctl`, whose tools
// add, change, list and read pieces and do nothing else. It is for the person's own Claude Code in
// every project, so the page shows the command before it runs and Disconnect takes it back.

import { action, load, plain, failure } from "./actions.js";
import { RADIUS, TEXT } from "./tokens.js";

const SERVER = "study-folio"; // the name the server gives itself (astrolabe/crates/astrolabe-ctl/src/mcp.rs)
const LIMIT = 60_000;

export const addArgs = (home) => ["mcp", "add", "--scope", "user", SERVER, "--", `${home}/.local/bin/astrolabe-ctl`, "mcp", "--role", "folio"];

// What `claude mcp get` said: true or false for the person's own Claude Code, null when it said neither.
export function connected({ code, stdout, stderr }) {
  if (code === 0) return /^\s*Scope: User\b/m.test(stdout) && /^\s*Command: .*astrolabe-ctl\s*$/m.test(stdout);
  return /No MCP server/i.test(`${stdout}\n${stderr}`) ? false : null;
}

export function connection(home) {
  const get = async (go) => {
    // From the home folder, so a project's own server of this name isn't the answer.
    const out = await go.exec("claude", ["mcp", "get", SERVER], { cwd: home });
    const on = connected(out);
    if (on === null) throw failure("Claude Code didn't answer.", out.stderr.trim() || out.stdout.trim());
    return on;
  };
  const check = load({ id: "folio-check", doing: "Asking Claude Code", limit: LIMIT, failed: "Claude Code didn't answer.", run: get });
  // The page follows what Claude Code says after the change, not what the change hoped for.
  const change = (spec, args, says) => action({ limit: LIMIT, stopped: "Nothing was changed.", ...spec, run: async (go) => {
    if (spec.ready) await spec.ready(go);
    go.commit();
    const out = await go.exec("claude", args, { cwd: home });
    check.value = await get(go);
    if (check.value !== spec.want) throw failure(says, out.stderr.trim() || out.stdout.trim());
  } });
  return {
    check,
    connect: change({ id: "folio-connect", label: "Connect", doing: "Connecting", want: true, ready: async (go) => {
      const there = await go.exec("test", ["-x", `${home}/.local/bin/astrolabe-ctl`]);
      if (there.code !== 0) throw failure("Astrolabe's helper isn't installed yet. Start a chat once, then try again.");
    } }, addArgs(home), "Claude Code couldn't add Folio."),
    disconnect: change({ id: "folio-disconnect", label: "Disconnect", doing: "Disconnecting", want: false }, ["mcp", "remove", "--scope", "user", SERVER], "Claude Code couldn't remove Folio."),
  };
}

const page = (div, id) => div().id(id).flex().flex_col().flex_1().min_h(0).justify_center().items_start().gap(12).p(24).overflow_y_scrollbar();
const title = (div, t, words) => div().text_size(TEXT.title).font_semibold().text_color(t.foreground).child(words);
const says = (div, t, words) => div().max_w(440).text_size(TEXT.body).text_color(t.muted ?? t.dim).child(words);
const row = (div) => div().flex().flex_wrap().items_center().gap(8);

// `start` opens the palette on the folders to start in, or null where the palette has no chats.
export function empty(div, t, mainButton, { start, connect }) {
  return page(div, "folio-empty")
    .child(title(div, t, "Nothing in Folio yet"))
    .child(says(div, t, "Agents put finished briefs, tables and notes here. Start a Study chat, then ask for one: “Write a brief on how login works and put it in Folio.”"))
    .child(row(div).children(start ? [mainButton(t, "folio-start", "Start a Study chat", start).h(28).px(12).text_size(TEXT.meta).font_medium()] : [])
      .child(plain(t, "folio-connect-open", "Connect Claude Code", (_e, cx) => connect(cx))));
}

export function connectPage(div, t, { check, connect, disconnect }, { home, mono, close }) {
  const wait = check.pane(t);
  const back = (label) => plain(t, "folio-connect-close", label, (_e, cx) => close(cx), true);
  if (wait) return page(div, "folio-connect-page").child(wait).when(!check.busy(), (el) => el.child(back("Cancel")));
  if (check.value) {
    return page(div, "folio-connect-page").child(title(div, t, "Connected"))
      .child(says(div, t, "New Claude Code sessions can add to Folio. Sessions already open need a restart."))
      .child(row(div).items_end().child(disconnect.view(t)).child(back("Back to Folio")));
  }
  return page(div, "folio-connect-page").child(title(div, t, "Connect Claude Code to Folio"))
    .child(says(div, t, "This lets Claude Code add and read Folio pieces in every project. It can’t run commands or approve anything through it. It runs:"))
    .child(div().max_w(440).p(12).rounded(RADIUS.control).bg(t.chrome ?? t.surface).font_family(mono).text_size(TEXT.mono).text_color(t.foreground)
      .child(["claude", ...addArgs(home)].join(" ").replace(`${home}/`, "~/")))
    .child(row(div).items_end().child(connect.view(t, { primary: true })).child(back("Cancel")));
}
