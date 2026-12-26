// FORK(astrolabe-folio): the Study Folio shelf mod.
// Reads deliverables published by `astrolabe-ctl mcp --role folio` from
// `<home>/.local/state/astrolabe/folio/index.json` and lets the operator preview
// sanitized markdown inline or open the file beside the active pane in `astrolabe-doc`
// (`untrusted: true`, so remote images and raw HTML stay disabled).

import { View, div } from "gpui-kit";
import { v_flex, h_flex, TextView, InputState, Input } from "gpui-base";
import { props, home, readTextFile, watchFolder, theme, checking, run, settings } from "herdr";
import { FOLIO_KINDS, isValidFolioId, parseIndex, filterItems, sanitizePreviewMarkdown, openInDocArgs } from "./folio.js";
import { TEXT, RADIUS, brighten, dimMore, lift, liftText, reaches, sink, quiet } from "./tokens.js";

const BODY_LIMIT = 200000;
// From this width the shelf and the preview sit side by side.
const BESIDE_W = 480;

export default class Folio extends View {
  init(_props, cx) {
    const p = props() ?? {};
    const h = String(home() ?? "").replace(/\/+$/, "");
    this.folioDir = h ? `${h}/.local/state/astrolabe/folio` : "";
    this.items = [];
    this.selectedId = isValidFolioId(p.id) ? p.id : null;
    this.width = null; this.beside = null;
    this.reading = this.selectedId !== null; // narrow: the preview is up, not the shelf
    this.body = null;
    this.bodyFor = null;
    this.kind = "all";
    this.query = "";
    this.search = InputState.new({ placeholder: "Filter folio…" });
    this.search.on("change", (ev, cx) => {
      this.query = typeof ev?.value === "string" ? ev.value : this.search.value();
      this.reading = false; // a narrow pane shows what matches, not the preview over it
      this.syncSelection(cx);
      cx.notify();
    });
    this.loaded = false;
    this.error = null;
    this.watch = null;
    if (checking()) return;
    this.reload(cx);
    this.follow(cx);
  }

  async reload(cx) {
    if (!this.folioDir) {
      this.items = [];
      this.loaded = true;
      cx.notify();
      return;
    }
    try {
      const raw = await readTextFile(`${this.folioDir}/index.json`);
      if (raw == null || !String(raw).trim()) {
        this.items = [];
        this.body = null;
        this.bodyFor = null;
        this.error = null;
        this.loaded = true;
        cx.notify();
        return;
      }
      this.items = parseIndex(raw);
      this.error = null;
      this.loaded = true;
      if (!this.selectedId || !this.items.some((it) => it.id === this.selectedId)) {
        this.selectedId = this.items[0]?.id ?? null;
      }
      if (this.selectedId) {
        await this.loadBody(this.selectedId, cx);
      } else {
        this.body = null;
        this.bodyFor = null;
      }
      cx.notify();
    } catch (e) {
      this.error = String(e?.message ?? e);
      this.loaded = true;
      cx.notify();
    }
  }

  async loadBody(id, cx) {
    if (!this.folioDir || !isValidFolioId(id)) return;
    const raw = await readTextFile(`${this.folioDir}/${id}.md`).catch(() => null);
    if (this.selectedId !== id) return;
    const text = typeof raw === "string" ? raw.slice(0, BODY_LIMIT) : null;
    this.body = text == null ? null : sanitizePreviewMarkdown(text);
    this.bodyFor = id;
    cx.notify();
  }

  syncSelection(cx) {
    const visible = filterItems(this.items, this.kind, this.query);
    if (!visible.length) return;
    if (!visible.some((it) => it.id === this.selectedId)) {
      this.selectedId = visible[0].id;
      this.loadBody(this.selectedId, cx);
    }
  }

  follow(cx) {
    if (!this.folioDir) return;
    cx.spawn(async (cx) => {
      try {
        for (;;) {
          this.watch = watchFolder(this.folioDir);
          const changed = await this.watch;
          if (!changed.length) break;
          await this.reload(cx);
        }
      } catch {
        // Folder may not exist until the first deliverable is published.
      }
    });
  }

  openInDoc(id) {
    const args = openInDocArgs(this.folioDir, id, "right");
    if (!args) return;
    run("pane.split", args);
  }

  render() {
    const t = theme();
    const visible = filterItems(this.items, this.kind, this.query);
    const active = visible.find((it) => it.id === this.selectedId) ?? visible[0] ?? null;

    const header = h_flex().w_full().px(12).py(8).gap(8).items_center().border_b_1().border_color(t.border)
      .child(div().text_size(TEXT.title).font_semibold().text_color(t.foreground).child("Folio"))
      .child(div().flex_1())
      .child(div().w(180).child(Input.new(this.search)));

    const filters = h_flex().w_full().px(12).py(8).gap(4).flex_wrap().border_b_1().border_color(t.border)
      .children(FOLIO_KINDS.map((k) => {
        const lit = this.kind === k;
        return div().id(`folio-kind-${k}`).px(8).py(4).rounded(RADIUS.pill).cursor_pointer()
          .text_size(TEXT.meta).font_medium()
          .when(lit, (el) => el.bg(t.selected))
          .text_color(lit ? t.foreground : t.dim)
          .hover(liftText(t)).active(sink)
          .on_click((_e, cx) => {
            this.kind = k;
            this.reading = false;
            this.syncSelection(cx);
            cx.notify();
          })
          .child(k);
      }));

    if (this.error) {
      return v_flex().id("astrolabe-folio").size_full().min_h(0).bg(t.background).text_color(t.foreground)
        .child(header)
        .child(quiet(div, t, { id: "folio-error", title: "Could not read Folio shelf", hint: this.error, error: true, action: { label: "Try again", onClick: (cx) => this.reload(cx) } }));
    }

    if (!this.items.length) {
      return v_flex().id("astrolabe-folio").size_full().min_h(0).bg(t.background).text_color(t.foreground)
        .child(header)
        .child(quiet(div, t, { id: "folio-empty", title: "No Folio deliverables yet", hint: "Publish a brief, walkthrough, table, or proposal with study-folio to see it here." }));
    }

    // Without room for both, the shelf is the pane, and what is picked takes its place until ←.
    const beside = !this.width || reaches(this.width / (settings().zoom || 1), BESIDE_W, this.beside);
    if (this.width) this.beside = beside; // a guess before the first layout is no answer to hold to
    const alone = !beside && this.reading && active !== null;
    const list = v_flex().id("folio-list").h_full().min_h(0).when(beside, (el) => el.w(268).min_w(200).border_r_1().border_color(t.border)).when(!beside, (el) => el.flex_1().min_w(0)).p(8).gap(4).overflow_y_scrollbar()
      .children(visible.length
        ? visible.map((it) => {
          const lit = active?.id === it.id;
          return v_flex().id(`folio-item-${it.id}`).w_full().p(8).gap(4).rounded(RADIUS.card).cursor_pointer()
            .when(lit, (el) => el.bg(t.selected))
            .hover(lift(t)).active(sink)
            .on_click((_e, cx) => {
              this.selectedId = it.id;
              this.reading = true;
              this.loadBody(it.id, cx);
              cx.notify();
            })
            .child(div().text_size(TEXT.body).font_medium().text_color(t.foreground).child(it.title))
            .child(h_flex().gap(8).items_center()
              .child(div().text_size(TEXT.meta).text_color(t.dim).child(`${it.kind} · v${it.version}`))
              .when(it.nodeId !== "local", (el) => el.child(div().text_size(TEXT.meta).text_color(t.muted).child(it.nodeId))));
        })
        : [quiet(div, t, { id: "folio-none", title: "Nothing matches", action: { label: "Show all", onClick: (cx) => { this.kind = "all"; this.query = ""; this.search.set_value(""); this.syncSelection(cx); cx.notify(); } } })]);

    const detail = active
      ? v_flex().id("folio-detail").flex_1().h_full().min_h(0).min_w(0).p(16).gap(12).overflow_y_scrollbar()
        .child(h_flex().w_full().gap(8).items_center()
          .when(alone, (el) => el.child(div().id("folio-back").flex_none().px(4).cursor_pointer().text_color(t.dim).tooltip("Back to the shelf")
            .hover(brighten(t)).active(dimMore).on_click((_e, cx) => { this.reading = false; cx.notify(); }).child("←")))
          .child(v_flex().flex_1().min_w(0).gap(4)
            .child(div().text_size(TEXT.title).font_semibold().text_color(t.foreground).child(active.title))
            .child(div().text_size(TEXT.meta).text_color(t.dim).child([active.kind, `v${active.version}`, active.room || null, active.nodeId].filter(Boolean).join(" · "))))
          .child(div().id("folio-open-doc").flex_none().px(12).py(8).rounded(RADIUS.control).bg(t.raised).cursor_pointer()
            .text_size(TEXT.meta).font_medium().text_color(t.foreground)
            .hover(lift(t)).active(sink)
            .on_click(() => this.openInDoc(active.id))
            .child("Open in Doc")))
        .when(Boolean(active.summary), (el) => el.child(div().text_size(TEXT.body).text_color(t.muted).child(active.summary)))
        .child(this.bodyFor === active.id && this.body != null
          ? TextView.markdown(`folio-body-${active.id}`, this.body).raw_html(false).selectable(true)
          : div().text_size(TEXT.meta).text_color(t.dim).child("Loading preview…"))
      : quiet(div, t, { id: "folio-select", title: "Select a deliverable" });

    return v_flex().id("astrolabe-folio").size_full().min_h(0).bg(t.background).text_color(t.foreground)
      .on_size_change(({ width }, cx) => { if (width !== this.width) { this.width = width; cx.notify(); } })
      .child(header)
      .child(filters)
      .child(h_flex().flex_1().min_h(0).w_full()
        .when(!alone, (el) => el.child(list))
        .when(beside || alone, (el) => el.child(detail)));
  }
}
