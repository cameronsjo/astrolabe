// FORK(astrolabe-home): Home, the first screen (Linear CAM-2799): what needs you, what can wait, what
// finished while you were away and what is parked (Cameron 2026-12-26: one place for it), then every
// project with its agents. A theme that names the look's colors draws it with homelook.js, any other
// here. The lists are the tray's own rows (tray.js); a click on one does what main.js says.
//
// It sits here, not in astrolabe-projects, so the lists and the native approval card keep one owner.
// Projects are opened, added and started by that mod's background copy: this sends it commands.

import { Background, PathBuilder, div, svg } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { agents, home, layout, panes, run, shared, spaces, terminals } from "herdr";
import { MASCOT, STARS, dotOf, finishedWords, markOf, parseLast, skySteps } from "astrolabe/firstopen.js";
import { TEXT, RADIUS, tall, lift, brighten, sink, dimMore, dim } from "astrolabe/tokens.js";
import { LEDGER_KEY, pace, sessionToday, spentToday } from "astrolabe/cost.js";
import { cards, needsWords, span, stats } from "./home.js";
import { look } from "astrolabe/parts.js";
import { homeLook } from "./homelook.js";
import { complete } from "./rows.js";
import { WebField } from "./webfield.js"; // FORK(web-links)

const KEY = "astrolabe.projects";
const LAST = "astrolabe.lastSession";

// Text from the projects file drawn on one line: control, format and bidi characters dropped, cut to `n`.
const clip = (v, n = 200) => (typeof v === "string" ? Array.from(v.replace(/[\p{Cc}\p{Cf}\u{2028}\u{2029}]+/gu, " ").trim()).slice(0, n).join("") : "");

// The astrolabe layout's work stack, whose `first-open` child is Home, or null on another layout. A copy
// made before Home moved here has another mod in that child, or no `part`: it draws no approval, so it is not Home.
const isHome = (c) => c.id === "first-open" && c.content?.mod === "astrolabe-asks" && c.content.props?.part === "home";
export function homeStack(node) {
  if (node?.id === "work-main") return node.type === "stack" && (node.children ?? []).some(isHome) ? node : null;
  for (const c of node?.children ?? []) {
    const found = homeStack(c);
    if (found) return found;
  }
  return null;
}
export const homeInFront = (node) => homeStack(node)?.active === "first-open";

// By name through the background copy, which reads its own parse of the file: never a folder from shared state.
const openFromFile = (name) => run(`astrolabe-projects.open:${name}`, {});
const other = () => run("astrolabe-projects.other", {});
const reopen = () => run("astrolabe-projects.reopen", {});

export class HomeView {
  constructor(view) {
    this.view = view;
    this.hovered = null; // the project under the pointer
    this.web = new WebField();
  }

  // The lists, and what the heading says over them: `n` things are stopped on you, or `unsure`, why
  // that can't be said yet. Never "Nothing needs you" on part of a read.
  needs(t) {
    const inbox = this.view.inbox();
    const { data, relay, n } = inbox;
    const known = complete(data) && relay.read && !relay.unreadable;
    const unsure = known || n > 0 ? "" : !data || !relay.read ? "Checking what needs you" : "Not everything could be read";
    return { n, unsure, els: this.view.tray.home(t, inbox) };
  }

  // FORK(astrolabe-home): homelook.js draws; here is what its clicks do, the same as the cards'.
  drawLook(t, needs, { list, now, ag, stats, last, message }) {
    const view = globalThis.window.viewport_size?.() ?? { width: 1280, height: 820 };
    const side = besideWidth(layout());
    const cardsIn = list.map((c) => {
      const p = c.project;
      return { ...c, project: { ...p, shownName: clip(p.name, 40), reason: clip(p.reason, 160) }, where: p.machine ? clip(p.machine, 64) : clip(p.shownFolder ?? p.folder ?? "", 120), ago: c.last ? `last session ${finishedWords(c.last.at, now)}` : "" };
    });
    const since = new Map(ag.map((a) => [a.address, Number(a.since)]));
    const go = (c) => { if (!c) return; run(c.command, c.args ?? {}); run("astrolabe-projects.main", {}); };
    return homeLook(t, {
      width: view.width - side, height: view.height - 46, list: cardsIn, stats, message,
      needs, web: this.web.draw(t), scroll: this.view.rowsAt, focus: this.view.tray.handle, onKey: (e, cx) => this.view.tray.key(e, cx),
      steps: shared("astrolabe.steps"), colors: shared("space.colors"),
      waits: (address) => (since.get(address) > 0 ? span(now - since.get(address)) : ""),
      last: last?.name && last.folder && !list.some((c) => c.last) ? { name: clip(last.name, 40), program: clip(last.program, 40), ago: finishedWords(last.at, now), folder: clip(last.folder, 200) } : null,
      hovered: this.hovered, onHover: (position, on, cx) => { if (on) this.hovered = position; else if (this.hovered === position) this.hovered = null; cx.notify(); },
      act: {
        // One project that can start an agent: start it there. More: the palette lists each one.
        start: () => {
          const fresh = list.flatMap((c) => c.actions.filter((a) => a.id === "new" && a.run));
          if (fresh.length === 1) go(fresh[0].run); else run("app.palette");
        },
        go, other, reopen, openProject: openFromFile,
        action: (c, a) => { if (a.id === "resume") return reopen(); if (a.run) return go(a.run); openFromFile(c.project.name); },
      },
    });
  }

  draw(t) {
    const needs = this.needs(t);
    const data = shared(KEY);
    const projects = Array.isArray(data?.projects) ? data.projects : [];
    const last = parseLast(JSON.stringify(shared(LAST) ?? null));
    const now = Date.now();
    const line = (text, color, size = TEXT.meta) => div().text_size(size).text_color(color).truncate().child(text);
    const mono = "JetBrains Mono";
    // First run (no project yet) keeps the full poster; after that the brand is a 96 px band.
    const poster = projects.length === 0;
    const ledger = shared(LEDGER_KEY);
    const ag = agents() ?? [];
    const all = terminals() ?? [];
    const top = stats(ag, spentToday(ledger, now), pace(all, now)?.pct ?? null);
    const homeDir = home();
    const list = cards({
      projects, spaces: spaces() ?? [], agents: ag, panes: panes() ?? [], chats: shared("astrolabe.sessions"), terminals: all,
      homeDir, now, spendOf: (address) => sessionToday(ledger, address, now), last,
    });
    // FORK(astrolabe-home): a theme that names the look's colors gets the sky.
    if (look(t)) return this.drawLook(t, needs, { list, now, ag, stats: top, last, message: data?.message ? clip(data.message, 400) : "" });
    // Gold and filled when it is the row's one action (Review); else a plain text link.
    const button = (id, label, onClick, gold = false) =>
      div().id(id).flex_none().h(26).flex().items_center().rounded(RADIUS.control).text_size(TEXT.meta)
        .when(gold, (el) => el.px(12).bg(t.accent).text_color(t.accent_foreground).font_weight(600).hover(dim).active(dimMore))
        .when(!gold, (el) => el.text_color(t.muted).hover(brighten(t)).active(dimMore))
        .cursor_pointer()
        .on_click((_e, cx) => { cx.stop_propagation(); onClick(); })
        .child(label);
    // A row or button that goes somewhere also lets go of the home view, so the tabs show.
    const go = (c) => { if (!c) return; run(c.command, c.args ?? {}); run("astrolabe-projects.main", {}); };
    // The sidebar's status marks: a spinner while working, a dot when done, a ring when idle, gold when it needs you.
    const mark = (status) => {
      if (status === "working") return svg("mods/workspace-chrome/spinner.svg").id("working").size(12).mx(1).flex_none().text_color(t.working ?? t.dim).spin(900);
      if (status === "idle") return div().size(8).mx(2).flex_none().rounded(RADIUS.pill).border(1.5).border_color(t.idle ?? t.dim);
      return div().size(8).mx(2).flex_none().rounded(RADIUS.pill).bg(status === "blocked" ? t.blocked : t[status] ?? t.dim);
    };
    const row = (cardId, r) =>
      h_flex().id(`${cardId}-${r.key}`).h(tall(30)).px(8).gap(8).items_center().rounded(RADIUS.control).min_w(0)
        .when(r.needs, (el) => el.bg(t.raised))
        .when(Boolean(r.click), (el) => el.cursor_pointer().hover(lift(t)).active(sink).on_click(() => go(r.click)))
        .child(mark(r.status))
        .child(div().flex_1().min_w(0).truncate().text_size(TEXT.body).text_color(t.foreground).child(r.why ? `${r.name} · ${r.why}` : r.name))
        .when(r.needs && Boolean(r.click), (el) => el.child(button(`${cardId}-${r.key}-review`, "Review", () => go(r.click), true)))
        .when(!r.needs && Boolean(r.meta), (el) => el.child(div().flex_none().text_size(TEXT.meta).text_color(t.dim).child(r.meta)));
    const card = (c) => {
      const p = c.project;
      const id = `home-card-${p.position}`;
      const where = p.machine ? clip(p.machine, 64) : clip(p.shownFolder ?? p.folder ?? "", 120);
      const problem = !p.openable ? (p.exists === false ? "Folder not found" : clip(p.reason, 160)) : "";
      const act = (a) => () => {
        if (a.id === "resume") return reopen();
        if (a.run) return go(a.run);
        openFromFile(p.name);
      };
      return v_flex().id(id).min_w(0).p(12).gap(2).rounded(RADIUS.card).bg(t.surface).border_1().border_color(t.border)
        .child(
          h_flex().id(`${id}-head`).gap(8).px(8).pb(8).items_center().min_w(0)
            .when(p.openable, (el) => el.cursor_pointer().on_click(() => openFromFile(p.name)))
            .child(div().size(9).rounded(RADIUS.mark).flex_none().bg(t[dotOf(p.position)] ?? t.accent))
            .child(div().flex_none().text_size(TEXT.body).font_weight(600).text_color(t.foreground).child(clip(p.name, 40)))
            .child(div().flex_1())
            .child(div().min_w(0).truncate().text_size(TEXT.meta).text_color(problem ? t.blocked : t.dim).child(problem || where)),
        )
        .children(c.rows.map((r) => row(id, r)))
        .when(c.more > 0, (el) => el.child(line(`+${c.more} more`, t.dim).px(8).py(4)))
        .when(Boolean(c.last), (el) => el.child(line(`Last session ${finishedWords(c.last.at, now)}`, t.dim, TEXT.body).px(8).py(8)))
        .when(c.rows.length === 0 && !c.last && !problem, (el) => el.child(line("Nothing running here.", t.dim, TEXT.body).px(8).py(8)))
        .when(c.actions.length > 0 && p.openable, (el) =>
          el.child(h_flex().id(`${id}-actions`).mt(8).pt(8).px(8).gap(16).border_t_1().border_color(t.border).flex_wrap()
            .children(c.actions.map((a) => button(`${id}-${a.id}`, a.label, act(a))))));
    };
    // A plain link under the cards, not a dashed placeholder card.
    // With no project listed it is the view's one action, so it reads at the body size in the text color.
    const otherLink = div().id("home-other").self_start().px(4).text_size(poster ? TEXT.body : TEXT.meta).text_color(poster ? t.foreground : t.muted).cursor_pointer()
      .hover(brighten(t)).active(dimMore)
      .on_click(other)
      .child("Open another folder…");
    const cells = list.map(card);
    const grid = [];
    for (let i = 0; i < cells.length; i += 2) {
      const pair = cells.slice(i, i + 2).map((c) => c.flex_1().flex_basis(0));
      while (pair.length < 2) pair.push(div().flex_1().flex_basis(0));
      grid.push(h_flex().id(`home-row-${i / 2}`).gap(16).items_start().children(pair));
    }
    // The sky: a night sky (a dusk on a light sheet) behind the top of the view, fading into the
    // sheet with no edge, a few faint stars, and the mascot asleep in its helmet at the right.
    const art = (lines, color, bold, h) =>
      v_flex().absolute().top(0).left(0).children(lines.map((l) => div().h(h).whitespace_nowrap().text_color(color).when(bold, (el) => el.font_weight(700)).child(l || " ")));
    const mascot = (rowH, size, width) => div()
      .id("first-open-mascot")
      .relative()
      .flex_none()
      .w(width)
      .h(5 * rowH)
      .opacity(0.75)
      .font_family(mono)
      .text_size(size)
      .line_height(`${rowH}px`)
      .child(art(MASCOT.body, t.accent, true, rowH))
      .child(art(MASCOT.snore, t.muted, false, rowH))
      .child(art(MASCOT.helmet, t.muted, false, rowH));
    const bandH = poster ? 360 : 230;
    const band = div()
      .id("first-open-band")
      .absolute()
      .top(0)
      .left(0)
      .w_full()
      .h(bandH)
      .overflow_hidden()
      // Each step in whole pixels, one over the next, so no seam shows between them.
      // `window` here is herdr's `window()` import; the painter is the global one.
      .children(skySteps(t.canvas).map(([at, h, from, to], i) => div().id(`sky-${i}`).absolute().left(0).top(Math.floor(at * bandH / 100)).w_full().h(Math.ceil(h * bandH / 100) + 1)
        .child(globalThis.window.paint_path(RECT(), Background.linear_gradient(180, from, to)).size_full())))
      .children(STARS.map(([x, y, size, o], i) => div().id(`star-${i}`).absolute().left(`${x}%`).top(`${y * 0.35}%`).size(Math.min(size, 2)).rounded(RADIUS.pill).bg(t.foreground).opacity(o * 0.5)));
    const stat = (id, text) => div().id(id).flex_none().child(text);
    const sep = () => div().flex_none().child("·");
    // The top: what needs you, the counts under it, and the mascot on the sky at the right.
    const head = h_flex().id("home-top").gap(16).items_start().min_w(0)
      .child(v_flex().flex_1().min_w(0).gap(4)
        .child(div().id("home-needs").min_w(0).truncate().text_size(TEXT.title).font_weight(600).text_color(t.foreground).child(needs.unsure || needsWords(needs.n)))
        .child(h_flex().gap(8).min_w(0).text_size(TEXT.meta).text_color(t.dim)
          .child(stat("home-agents", top.agents))
          .when(top.spend !== null, (el) => el.child(sep()).child(stat("home-spend", `${top.spend} today`)))
          .when(top.limit !== null, (el) => el.child(sep()).child(stat("home-limit", `${top.limit} of limit`)))))
      .child(poster ? mascot(26, TEXT.title, 16 * 12.1) : mascot(13, TEXT.meta, 16 * 7.4));
    // The last session row stays at the foot only when no card shows it.
    const lastRow = last?.name && !list.some((c) => c.last)
      ? (() => {
          const m = markOf(last.key, last.program || last.name);
          return h_flex()
            .id("first-open-last")
            .p(16)
            .gap(8)
            .items_center()
            .rounded(RADIUS.card)
            .border_1()
            .border_color(t.border)
            .child(div().size(18).rounded(RADIUS.control).flex_none().flex().items_center().justify_center().bg(m.color ? t[m.color] ?? t.raised : t.raised).text_color(m.color ? t.accent_foreground : t.foreground).text_size(TEXT.meta).font_weight(700).child(m.letter))
            .child(div().flex_none().font_weight(600).text_color(t.foreground).child(clip(last.name, 40)))
            .child(div().min_w(0).truncate().text_color(t.dim).child([clip(last.program, 40), finishedWords(last.at, now)].filter(Boolean).join(" · ")))
            .child(div().flex_1())
            .when(Boolean(last.folder), (el) =>
              el.child(div().id("first-open-reopen").flex_none().cursor_pointer().text_color(t.accent).hover(brighten(t)).active(dimMore).tooltip(`Opens a shell in ${clip(last.folder, 200)}`).on_click(reopen).child("Reopen")),
            );
        })()
      : null;
    const web = this.web.draw(t);
    return v_flex()
      .id("first-open")
      .relative()
      .size_full()
      .min_h(0)
      .bg(t.canvas)
      .text_size(TEXT.body)
      .child(band)
      .child(
        v_flex()
          .id("first-open-body")
          .flex_1()
          .min_h(0)
          .px(48)
          .pb(24)
          .track_focus(this.view.tray.handle)
          .on_key_down((e, cx) => this.view.tray.key(e, cx))
          .overflow_y_scrollbar()
          .track_scroll(this.view.rowsAt)
          // Two children over the lists, as homelook.js has: HOME_ABOVE (tray.js).
          // The space on top is the first one's own, so scrolling to it shows that too.
          .child(head.flex_none().pt(48))
          .child(web ? div().flex_none().pt(16).pb(8).max_w(760).child(web) : div().flex_none().h(16))
          .children(needs.els.map((el) => el.w_full().max_w(760)))
          .child(
            v_flex()
              .flex_none()
              .pt(24)
              .gap(8)
              .child(div().id("first-open-heading").text_size(TEXT.meta).font_weight(500).text_color(t.dim).child("Projects"))
              .when(Boolean(data?.message), (el) => el.child(div().id("first-open-message").text_size(TEXT.meta).text_color(t.blocked).child(clip(data.message, 400))))
              .child(v_flex().gap(16).children(grid))
              .child(otherLink.mt(8)),
          )
          .child(div().flex_1())
          .when(Boolean(lastRow), (el) => el.child(lastRow.flex_none().mt(16))),
      );
  }
}

// FORK(astrolabe-home): how much of the window's width the layout gives to what sits beside the
// home view: the sidebar and the margins, each only while shown.
function besideWidth(node) {
  if (!node || typeof node !== "object" || node.hidden) return 0;
  if (node.id === "sidebar") return Number(node.size?.px) || 268;
  if (node.id === "sheet-left-margin" || node.id === "sheet-right-margin") return Number(node.size?.px) || 0;
  return (Array.isArray(node.children) ? node.children : []).reduce((sum, c) => sum + besideWidth(c), 0);
}

const RECT = () => PathBuilder.fill().move_to("0%", "0%").line_to("100%", "0%").line_to("100%", "100%").line_to("0%", "100%").close().build();
