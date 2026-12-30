// FORK(astrolabe-sessions): closing a chat from its row in the sidebar's Chats section: the ✕, the
// right-click menu, and Undo. The relay ends the chat's agent (`astrolabe-ctl kill`) and keeps its record,
// so opening the session again shows the chat, and the next message starts its agent.

import { div, svg } from "gpui-kit";
import { exec, notify, openOverlay, copyId, panes, run, setShared, shared, spaces } from "herdr";
import { RADIUS, liftText, sink } from "astrolabe/tokens.js";
import { UNDO_KEY, undoRecord } from "./undo.js";

const ID = /^[A-Za-z0-9_-]{1,64}$/;
const UNDO_MS = 20_000;
const LAND_MS = 10_000; // a closed chat still listed after this is running again, or never ended
const ASK = { width: 380, height: 170 };

// The chat's panes to close. A space that holds nothing else keeps one, as a chat that has ended: closing
// the last would close the space, which nobody asked for.
function closing(id) {
  const all = panes(), mine = (p) => p?.mod === "astrolabe-session" && p.session === id && Boolean(p.pane);
  const spaceOf = (p) => spaces().find((s) => s.tabs?.some((x) => x.id === p.tab))?.id;
  const kept = new Set(all.filter((p) => !mine(p)).map(spaceOf));
  return all.filter(mine).filter((p) => {
    const space = spaceOf(p);
    if (space === undefined || kept.has(space)) return true;
    kept.add(space);
    return false;
  });
}

export class Chats {
  constructor() {
    this.closed = new Map(); // id -> title: closed here, and still in the relay's list
    this.rows = new Map(); // id -> the row as last drawn
    this.menu = null;
    this.tokens = 0;
  }

  // The rows to draw: one being closed is gone at once.
  shown(list) {
    this.rows = new Map(list.map((c) => [c.id, c]));
    for (const id of this.closed.keys()) if (!this.rows.has(id)) this.closed.delete(id);
    return list.filter((c) => !this.closed.has(c.id));
  }

  // The ✕ at the end of a row. It keeps its room while it isn't drawn.
  button(t, chat, drawn) {
    const slot = div().id(`chat-close-${chat.id}`).size(20).flex_none().flex().items_center().justify_center().rounded(RADIUS.control);
    if (!drawn || chat.inTerminal) return slot;
    return slot.cursor_pointer().hover(liftText(t)).active(sink).accessibility_label(`Close ${chat.title}`).tooltip("Close chat")
      .on_mouse_down("left", (_e, cx) => cx.stop_propagation())
      .on_click((e, cx) => {
        cx.stop_propagation();
        if (e?.click_count > 1) return; // the first click may have moved the next row under the pointer
        this.ask(chat, cx);
      })
      .child(svg("mods/workspace-chrome/x.svg").size(12).text_color(t.dim));
  }

  openMenu(chat) {
    const items = [
      chat.click && { label: "Open chat", key: "open", run: chat.open },
      !chat.inTerminal && { label: "Close chat", ends: true, run: (cx) => this.ask(chat, cx) },
    ].filter(Boolean);
    if (!items.length) return;
    this.menu = { token: ++this.tokens, items };
    // The last item ends something, so a line goes before it.
    const drawn = items.flatMap((x, i) => [...(x.ends && i ? [null] : []), { label: x.label, key: x.key, off: false, ends: Boolean(x.ends) }]);
    this.menu.drawn = items.flatMap((x, i) => [...(x.ends && i ? [null] : []), x]);
    run("pane.menu", { copy: copyId(), token: this.menu.token, row: false, items: drawn });
  }

  // What came for the chats; false when it was something else.
  hear(text, cx) {
    const [, verb, arg] = /^(row-pick|chat-ask|chat-end|chat-back):(.+)$/.exec(text) ?? [];
    if (!verb) return false;
    if (verb === "row-pick") {
      const menu = this.menu;
      if (menu && arg.slice(0, -2) === String(menu.token)) {
        this.menu = null;
        menu.drawn[Number(arg.slice(-2))]?.run(cx);
      }
    } else if (ID.test(arg)) {
      if (verb === "chat-ask") { if (this.rows.has(arg)) this.ask(this.rows.get(arg), cx); } // a notice's Try again
      else if (verb === "chat-end") this.end(arg, cx); // the question's Close chat
      else this.back(arg, cx);
    }
    return true;
  }

  // Closing an agent at work can't be put back whole, so that asks first.
  ask(was, cx) {
    const chat = this.rows.get(was.id) ?? was; // it may have started work since the menu opened
    if (chat.status !== "working" && chat.status !== "blocked") return this.end(chat.id, cx);
    openOverlay({
      mod: "confirm", kind: "dialog", ...ASK, modal: true,
      props: {
        title: "Close this chat?",
        detail: `${chat.title}: its agent stops what it is doing${chat.status === "blocked" ? ", and what it asked is denied" : ""}.`,
        no: "Keep it", yes: "Close chat",
        command: { name: `astrolabe-agents.chat-end:${chat.id}` },
      },
    });
  }

  end(id, cx) {
    const chat = this.rows.get(id);
    if (!chat || chat.inTerminal || this.closed.has(id)) return;
    this.closed.set(id, chat.title);
    cx.notify();
    cx.spawn((cx) => this.kill(id, chat, cx)); // an event's own cx ends with it
  }

  async kill(id, chat, cx) {
    const res = await exec("astrolabe-ctl", ["kill", id], { timeout: 20_000 }).catch((e) => ({ code: -1, stdout: "", stderr: String(e?.message ?? e) })); // raw-exec: the row is gone at once, and a failure brings it back with a notice
    // One that already ended is closed too.
    if (res.code !== 0 && !/not running/.test(`${res.stdout}${res.stderr}`)) {
      this.closed.delete(id);
      cx.notify();
      notify({ title: "The chat didn't close", body: "Astrolabe's background service didn't end its agent.", level: "error", timeout: 86_400_000, verb: "Try again", action: { name: `astrolabe-agents.chat-ask:${id}` } });
      return;
    }
    for (const p of closing(id)) run("pane.close", { pane: p.pane });
    // Nobody wrote in it: there is nothing to bring back.
    if (chat.used) {
      const undo = `astrolabe-agents.chat-back:${id}`;
      setShared(UNDO_KEY, undoRecord("Closed a chat", undo));
      notify({ title: `Closed ${chat.title}`, level: "success", timeout: UNDO_MS, verb: "Undo", action: { name: undo } });
    }
    await cx.sleep(LAND_MS);
    if (this.closed.delete(id)) cx.notify();
  }

  back(id, cx) {
    this.closed.delete(id);
    if (shared(UNDO_KEY)?.action === `astrolabe-agents.chat-back:${id}`) setShared(UNDO_KEY, null);
    run("astrolabe-projects.main", {});
    const open = panes().find((p) => p?.mod === "astrolabe-session" && p.session === id && p.pane);
    if (open) run("pane.focus", { pane: open.pane });
    else run("tab.new", { mod: "astrolabe-session", props: { session: id } });
    cx.notify();
  }
}
