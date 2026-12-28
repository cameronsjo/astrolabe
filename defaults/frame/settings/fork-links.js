// FORK(browser-links): Settings > Browser. Where web links from terminals open. Saved in
// settings.json under `browser.links`, which `mods/browser-links/link.js` reads at each click.
import { div, svg } from "gpui-kit";
import { v_flex, h_flex, InputState, Input } from "gpui-base";
import { layout, window } from "herdr";

import { MONO } from "./ui.js";
import { profilesPage } from "./fork-profiles.js"; // FORK(browser-profiles)
import { DEFAULTS, entry, linkSettings, route } from "./fork-link-rules.js";

const LISTS = {
  inside: { title: "Open in Astrolabe", about: "Dev servers and sites you work in.", add: "Add host…" },
  outside: { title: "Always web browser", about: "Sign-ins that need passkeys or your saved logins.", add: "Add host or host/path…" },
};
const same = (a, b) => a.length === b.length && a.every((v, i) => v === b[i]);

// Why the lists don't apply here, if they don't.
function linksOff() {
  if (window()?.platform !== "macos") return "Browser panes are on macOS only. Here every link opens in your web browser.";
  if (!layout()?.link_handlers?.includes("browser-links")) return "This layout doesn't use these lists: every link opens in your web browser. Add \"browser-links\" to the layout's link_handlers to use them.";
}

/** Sets one field; a default is left out of the file, and so is an empty object. */
export function setLink(person, key, value) {
  const browser = person.browser && typeof person.browser === "object" ? person.browser : {};
  const links = { ...(browser.links ?? {}) };
  const fallback = DEFAULTS[key];
  if (Array.isArray(fallback) ? same(value, fallback) : value === fallback) delete links[key];
  else links[key] = value;
  const { links: _old, ...rest } = browser;
  const next = Object.keys(links).length ? { ...rest, links } : rest;
  if (Object.keys(next).length) person.browser = next;
  else delete person.browser;
}

export const linksPage = {
  ...profilesPage,

  initLinks() {
    this.initProfiles();
    this.linkInputs = {};
    this.linkErrors = {};
    for (const [key, { add }] of Object.entries(LISTS)) {
      const input = this.linkInputs[key] = InputState.new({ placeholder: add });
      input.on("submit", (_e, cx) => this.addLinkHost(key, cx));
      input.on("change", (_e, cx) => {
        delete this.linkErrors[key];
        cx.notify();
      });
    }
    this.linkTest = InputState.new({ placeholder: "Paste a link to see where it opens" });
    this.linkTest.on("change", (_e, cx) => cx.notify());
  },

  addLinkHost(key, cx) {
    const typed = this.linkInputs[key].value();
    if (!typed.trim()) return;
    const host = entry(typed);
    if (!host) {
      this.linkErrors[key] = "Not a host. Try example.com or *.example.com.";
      cx.notify();
      return;
    }
    this.linkInputs[key].set_value("");
    // From the file as it is at the save, so two quick edits both stay.
    this.change((p) => {
      const now = linkSettings(p)[key];
      if (!now.includes(host)) setLink(p, key, [...now, host]);
    }, cx, `links-${key}`);
  },

  removeLinkHost(key, host, cx) {
    this.change((p) => setLink(p, key, linkSettings(p)[key].filter((h) => h !== host)), cx, `links-${key}`);
  },

  // A field keeps the keyboard: the page takes focus on a press, and Escape closes Settings.
  linkField(t, state) {
    return div().w_full().min_w(0)
      .on_mouse_down("left", (_e, cx) => cx.stop_propagation())
      .on_key_down((e, cx) => {
        if (e.key !== "escape") return;
        state.set_value("");
        this.handle.focus();
        cx.notify();
        cx.stop_propagation();
      })
      .child(Input.new(state).w_full().h(28).px(8).rounded(6).border_1().border_color(t.border)
        .bg(t.canvas).text_size(12).text_color(t.foreground));
  },

  linkList(t, key, hosts) {
    const { title, about } = LISTS[key];
    const error = this.linkErrors[key] ?? this.settingsErrors?.[`links-${key}`];
    return v_flex().flex_1().flex_basis(230).min_w(0).p(10).gap(2)
      .rounded(8).border_1().border_color(t.subtleBorder).bg(t.card)
      .child(h_flex().px(4).gap(6).items_center()
        .child(div().text_size(13).font_medium().text_color(t.foreground).child(title))
        .child(div().text_size(11.5).text_color(t.dim).child(String(hosts.length))))
      .child(div().px(4).pb(6).text_size(11.5).line_height("16px").text_color(t.muted).child(about))
      .children(hosts.map((host) => h_flex().id(`st-link-${key}-${host}`).h(28).pl(8).pr(4).gap(8).items_center().rounded(6)
        .hover((s) => s.bg(t.rowHover))
        .child(div().flex_1().min_w(0).truncate().font_family(MONO).text_size(12).text_color(t.foreground).child(host))
        .when(DEFAULTS[key].includes(host), (el) => el.child(div().flex_none().text_size(11.5).text_color(t.dim).child("default")))
        .child(div().id(`st-link-rm-${key}-${host}`).size(20).flex_none().rounded(5).flex().items_center().justify_center()
          .cursor_pointer().text_color(t.dim).hover((s) => s.bg(t.controlHover).text_color(t.foreground))
          .role("button").accessibility_label(`Remove ${host}`).tooltip("Remove")
          .on_mouse_down("left", (_e, cx) => cx.stop_propagation())
          .on_click((_e, cx) => this.removeLinkHost(key, host, cx))
          .child(svg("mods/workspace-chrome/x.svg").size(12)))))
      .child(div().pt(6).child(this.linkField(t, this.linkInputs[key])))
      .when(Boolean(error), (el) => el.child(div().px(4).pt(4).child(this.notice(t, error))));
  },

  browser(t) {
    const links = linkSettings(this.person);
    const set = (key) => (value, cx) => this.change((p) => setLink(p, key, value), cx, `links-${key}`);
    const flip = (key) => (_e, cx) => set(key)(!links[key], cx);
    const tried = String(this.linkTest.value() ?? "").trim();
    const goes = tried && route(links, tried);
    const verdict = !tried ? null : goes === "astrolabe" ? this.pill(t, "Astrolabe", "accent")
      : goes === "web" ? this.pill(t, "Web browser") : this.pill(t, "Not a web link", "warn");
    const rows = [
      this.row(t, "Open terminal links here",
        "Cmd-click on a link in a terminal follows the lists below. Off, every link opens in your web browser.",
        this.toggle(t, "st-links-enabled", links.enabled, flip("enabled")), "links-enabled"),
      this.row(t, "Catch links programs open",
        "Programs that use $BROWSER, such as gh and Vite, follow the same lists. New terminals only.",
        this.toggle(t, "st-links-programs", links.programs, flip("programs")), "links-programs"),
      this.row(t, "Other links", "Hosts on neither list.",
        this.segmented(t, "st-links-other", [["astrolabe", "Astrolabe"], ["web", "Web browser"]], links.other, set("other")), "links-other"),
      this.row(t, "Where they open", null,
        this.segmented(t, "st-links-where", [["space", "Space's browser"], ["right", "Right of terminal"], ["tab", "New tab"]], links.where, set("where")), "links-where"),
    ];
    const profiles = this.profilesGroup(t);
    return v_flex().w_full().gap(14)
      .when(Boolean(profiles), (el) => el.child(profiles))
      .child(this.group(t, "Links from terminals", rows,
        linksOff()))
      .child(h_flex().w_full().gap(12).items_start().flex_wrap()
        .child(this.linkList(t, "inside", links.inside))
        .child(this.linkList(t, "outside", links.outside)))
      .child(v_flex().w_full()
        .child(this.heading(t, "Test a link"))
        .child(h_flex().w_full().gap(10).items_center()
          .child(div().flex_1().min_w(0).child(this.linkField(t, this.linkTest)))
          .when(Boolean(verdict), (el) => el.child(verdict))))
      .child(div().pt(12).child(this.browserGroups(t))); // FORK(custom-look)
  },
};
