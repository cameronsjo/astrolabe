// FORK(astrolabe-studio): Studio is one web page, Cadence Studio, and the tab row's Studio chip opens it in a browser
// pane (Linear CAM-2996). This small pane comes instead when there is something to settle first: which page is
// yours, or the boards this app saved before. It draws no board and changes no board file.
import { View, div } from "gpui-kit";
import { Input, InputState, v_flex } from "gpui-base";
import { appHome, checking, exec, focused, home, panes, readTextFile, run, theme, window, writeTextFile } from "herdr";
import { RADIUS, TEXT, dim, dimMore } from "astrolabe/tokens.js";
import { commands, plain, reach } from "astrolabe/actions.js";
import { boardText, hostIo, keep, opens, pageLink, pages, studio } from "astrolabe/studio.js";

const io = () => hostIo({ home, appHome, readTextFile, writeTextFile, exec, window });

export default class Studio extends View {
  init(_props, cx) {
    this.ready = false;
    this.url = null; // the page
    this.old = []; // the boards to bring over: [{ file, title }]
    this.found = []; // pages of other Claude profiles: [{ name, url }]
    this.copied = null; // the board file last copied
    this.trouble = null;
    this.link = InputState.new({ placeholder: "https://claude.ai/artifact/…" });
    this.link.on("change", (_e, cx) => { this.trouble = null; cx.notify(); });
    this.link.on("submit", (_e, cx) => this.use(this.link.value(), cx));
    if (checking()) return;
    commands(cx); // Tab reaches its buttons
    cx.spawn(async (cx) => {
      const host = io();
      Object.assign(this, await studio(host));
      if (!this.url) this.found = await pages(host);
      this.ready = true;
      cx.notify();
    });
  }

  // Keeps a choice; the pane says so when it can't.
  async keep(change, cx) {
    try { await keep(io(), change); return true; } catch { this.trouble = "Your choice couldn't be saved. Try again."; cx.notify(); return false; }
  }

  use(text, cx) {
    const url = pageLink(text);
    if (!url) { this.trouble = "That isn't a Studio page's link. It starts with https://claude.ai/artifact/"; return cx.notify(); }
    const pane = this.pane();
    cx.spawn(async (cx) => {
      if (!await this.keep({ url }, cx)) return;
      this.url = url;
      cx.notify();
      if (!this.old.length) this.open(pane, true);
    });
  }

  // This pane, while it has the keyboard: a press here gives it that first.
  pane() { const at = focused()?.pane; return panes().find((p) => p.pane === at && p.mod === "astrolabe-studio")?.pane ?? null; }

  // Opens the page beside this pane, or, with `instead`, in its place.
  open(pane, instead = false) {
    const { command, args } = opens(this.url, window()?.platform, pane);
    run(command, args);
    if (instead && pane) run("pane.close", { pane });
  }

  copy(board, cx) {
    cx.spawn(async (cx) => {
      const text = await boardText(io(), board.file);
      if (text) { cx.write_to_clipboard(text); this.copied = board.file; this.trouble = null; } else this.trouble = `${board.title} can't be read.`;
      cx.notify();
    });
  }

  moved(cx) {
    const pane = this.pane();
    cx.spawn(async (cx) => { if (await this.keep({ moved: true }, cx)) this.open(pane, true); });
  }

  page(id) { return div().id(id).flex().flex_col().flex_1().min_h(0).items_start().gap(12).p(24).overflow_y_scrollbar(); }
  title(t, words) { return div().text_size(TEXT.title).font_semibold().text_color(t.foreground).child(words); }
  says(t, words) { return div().max_w(440).text_size(TEXT.body).text_color(t.muted ?? t.dim).child(words); }
  wrong(t) { return div().id("studio-trouble").max_w(440).text_size(TEXT.meta).text_color(t.blocked).when(Boolean(this.trouble), (el) => el.child(this.trouble)); }
  main(t, id, label, press) {
    return reach(div().id(id).flex().h(32).flex_none().px(12).items_center().rounded(RADIUS.control).bg(t.solid ?? t.foreground).text_color(t.solid_foreground ?? t.background).text_size(TEXT.meta).font_medium()
      .cursor_pointer().hover(dim).active(dimMore).on_click((_e, cx) => press(cx)), t, id, label, false, true);
  }

  // No page yet: paste its link, or take the one another Claude profile has.
  which(t) {
    return this.page("studio-which").justify_center()
      .child(this.title(t, "Which page is your Studio?"))
      .child(this.says(t, "Studio is a web page on your Claude account. Paste its link once, and the Studio button opens it here from then on."))
      .child(div().flex().flex_wrap().items_center().gap(8).w_full().max_w(440)
        .child(Input.new(this.link).flex_1().min_w(200).h(32).px(8).rounded(RADIUS.control).border(1).border_color(t.input ?? t.border).focus((s) => s.border_color(t.ring ?? t.accent)).bg(t.background).text_size(TEXT.body).text_color(t.foreground))
        .child(this.main(t, "studio-use", "Use this page", (cx) => this.use(this.link.value(), cx))))
      .child(this.wrong(t))
      .children(this.found.map((p, i) => plain(t, `studio-found-${i}`, `Use the one from your “${p.name}” Claude profile`, (_e, cx) => this.use(p.url, cx))))
      .child(this.says(t, "No page yet? In Claude Code, run /studio:studio open."));
  }

  // Boards from before: each is copied here and pasted on the page.
  bring(t) {
    const n = this.old.length;
    return this.page("studio-bring")
      .child(this.title(t, n === 1 ? "1 board is still in the old Studio" : `${n} boards are still in the old Studio`))
      .child(this.says(t, `Open Studio, copy a board here, then click an empty spot in Studio and paste (${window()?.platform === "macos" ? "⌘V" : "Ctrl V"}). It comes in as a new board.`))
      .child(this.main(t, "studio-open", "Open Studio", () => this.open(this.pane())))
      .child(v_flex().id("studio-old").w_full().max_w(440).gap(4).children(this.old.map((b, i) => div().id(`studio-old-${i}`).flex().items_center().gap(8).p(8).rounded(RADIUS.control).bg(t.raised)
        .child(div().flex_1().min_w(0).truncate().text_size(TEXT.body).text_color(t.foreground).child(b.title))
        .child(plain(t, `studio-copy-${i}`, this.copied === b.file ? "Copied" : "Copy", (_e, cx) => this.copy(b, cx), true, true)))))
      .child(plain(t, "studio-moved", "I have them all", (_e, cx) => this.moved(cx), true))
      .child(this.says(t, "The old files stay on this computer either way."))
      .child(this.wrong(t));
  }

  render(_cx) {
    const t = theme();
    const body = !this.ready ? div().flex_1() : !this.url ? this.which(t) : this.old.length ? this.bring(t)
      : this.page("studio-here").justify_center().child(this.title(t, "Studio is a web page now")).child(this.says(t, "The Studio button opens it in a browser pane.")).child(this.main(t, "studio-open", "Open Studio", () => this.open(this.pane(), true)));
    return v_flex().id("studio").size_full().bg(t.background)
      .child(body);
  }
}
