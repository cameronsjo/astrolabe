// FORK(browser-profiles): Settings > Browser, the person's browser profiles: rename, sign out
// everywhere, delete. The app does each one and shares what is there: the list ("browser.profiles")
// and each profile's site count and whether it is signing out ("browser.profile_data"). What can't
// be undone asks in its own row first.
import { div } from "gpui-kit";
import { v_flex, h_flex, InputState, Input } from "gpui-base";
import { run, shared } from "herdr";
import { badge, profilesOf } from "astrolabe/badge.js";

const NAME_MAX = 24; // profiles.rs NAME_MAX
const DOUBLE_CLICK_MS = 500;

const PERSONAL = { id: "person", name: "Personal" };

/** The line under a profile's name. */
export function about(data, personal) {
  if (data?.busy) return "Signing out…";
  const n = data?.sites;
  if (personal) return "Your sign-ins today. Can't be deleted.";
  if (typeof n !== "number") return " "; // not counted yet: the row keeps its height
  return n === 0 ? "Nothing saved yet" : `Saved data for ${n} site${n === 1 ? "" : "s"}`;
}

/** Why a new name can't be saved, if it can't. */
export function nameProblem(name, id, list) {
  const typed = name.trim().toLowerCase();
  if (Array.from(typed).length > NAME_MAX) return `At most ${NAME_MAX} characters.`;
  if (["personal", "person", "agent"].includes(typed)) return "That name is taken.";
  if (list.some((p) => p.id !== id && p.name.toLowerCase() === typed)) return "That name is taken.";
}

export const profilesPage = {
  initProfiles() {
    this.profileAsk = null; // { id, what: "delete" | "sign-out" | "rename" }
    this.profileName = InputState.new({ placeholder: "Name" });
    this.profileName.on("submit", (_e, cx) => this.saveProfileName(cx));
    this.profileName.on("change", (_e, cx) => cx.notify());
  },

  // The Browser section opened.
  enterProfiles() {
    this.profileAsk = null;
    run("browser.count_profile_data");
  },

  askProfile(id, what, cx) {
    this.profileAsk = what ? { id, what, at: Date.now() } : null;
    if (!what) this.handle.focus();
    cx.notify();
  },

  startRename(p, cx) {
    this.profileName.set_value(p.name);
    this.askProfile(p.id, "rename", cx);
    cx.timer.after(0, () => { if (this.profileAsk?.what === "rename") this.profileName.focus(); }); // once it is drawn
  },

  saveProfileName(cx) {
    const ask = this.profileAsk;
    const { list } = profilesOf(shared("browser.profiles"));
    const name = this.profileName.value().trim();
    if (ask?.what !== "rename" || !name || nameProblem(name, ask.id, list)) return;
    if (name !== list.find((p) => p.id === ask.id)?.name) run("browser.rename_profile", { profile: ask.id, name });
    this.askProfile(null, null, cx);
  },

  profileRow(t, p, data, list) {
    const personal = p.id === PERSONAL.id;
    const ask = this.profileAsk?.id === p.id ? this.profileAsk.what : null;
    const button = (key, label, click, kind) => this.button(t, `st-prof-${key}-${p.id}`, label, click, kind);
    const back = (label) => button("keep", label, (_e, cx) => this.askProfile(null, null, cx));
    const problem = ask === "rename" ? nameProblem(this.profileName.value(), p.id, list) : null;
    const row = h_flex().w_full().min_h(62).px(14).py(13).gap(12).items_center().flex_wrap();
    if (ask === "rename") {
      const ready = Boolean(this.profileName.value().trim()) && !problem;
      return row.child(badge(t, p.name, personal, 26))
        .child(v_flex().flex_1().flex_basis(180).min_w(0).gap(2)
          .on_mouse_down("left", (_e, cx) => cx.stop_propagation())
          .on_key_down((e, cx) => {
            if (e.key !== "escape") return;
            cx.stop_propagation();
            this.askProfile(null, null, cx);
          })
          .child(Input.new(this.profileName).w_full().h(28).px(8).rounded(6).border_1().border_color(t.accent)
            .bg(t.canvas).text_size(13).text_color(t.foreground))
          .when(Boolean(problem), (el) => el.child(this.notice(t, problem))))
        .child(h_flex().flex_none().gap(8)
          .child(button("save", "Save", ready ? (_e, cx) => this.saveProfileName(cx) : null))
          .child(back("Cancel")));
    }
    const words = h_flex().flex_1().flex_basis(180).min_w(0).gap(12).items_center()
      .child(badge(t, p.name, personal, 26))
      .child(v_flex().flex_1().min_w(0).gap(2)
        .child(div().truncate().text_size(13).font_medium().text_color(t.foreground).child(p.name))
        .child(div().text_size(12).line_height("16px").text_color(t.dim).child(about(data, personal))));
    const sure = (question, label, command) => h_flex().flex_none().max_w_full().gap(8).items_center().flex_wrap()
      .child(div().text_size(12).text_color(t.muted).child(question))
      .child(button("sure", label, (_e, cx) => {
        // It appears where the first button was: a double click is no answer.
        if (Date.now() - this.profileAsk.at < DOUBLE_CLICK_MS) return;
        run(command, { profile: p.id });
        this.askProfile(null, null, cx);
      }, "confirm"))
      .child(back("Keep"));
    if (ask === "delete") return row.child(words).child(sure("Closes its tabs and signs out for good.", `Delete ${p.name}`, "browser.delete_profile"));
    if (ask === "sign-out") return row.child(words).child(sure("Its open pages load again, signed out.", "Sign out", "browser.sign_out_profile"));
    return row.child(words).child(h_flex().flex_none().max_w_full().gap(8).flex_wrap()
      .when(!personal, (el) => el.child(button("rename", "Rename", (_e, cx) => this.startRename(p, cx))))
      .child(button("out", "Sign out everywhere", data?.busy ? null : (_e, cx) => this.askProfile(p.id, "sign-out", cx)))
      .when(!personal, (el) => el.child(button("delete", "Delete…", (_e, cx) => this.askProfile(p.id, "delete", cx)))));
  },

  // Nothing where the engine keeps no named profiles.
  profilesGroup(t) {
    const { on, list } = profilesOf(shared("browser.profiles"));
    if (!on) return null;
    const data = shared("browser.profile_data") ?? {};
    return this.group(t, "Profiles", [PERSONAL, ...list].map((p) => this.profileRow(t, p, data[p.id], list)),
      "Each profile keeps its own sign-ins. Add one from the profile button in a browser pane.");
  },
};
