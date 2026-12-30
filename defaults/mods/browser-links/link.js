// FORK(browser-links): a web link clicked in a terminal, or opened by a program in one
// (`browser.open_link`, which `$BROWSER` runs), opens in a browser pane when its host is listed.
// "pass" hands it to the usual opener, the default web browser.
import { appHome, browsers, panes, readTextFile, run } from "herdr";
import { linkSettings, route } from "astrolabe/rules.js";

async function person() {
  try {
    return JSON.parse((await readTextFile(`${appHome()}/settings.json`)) || "{}");
  } catch {
    return {}; // unreadable: the defaults
  }
}

export async function handleLink(click) {
  const { link, source } = click ?? {};
  // A remote terminal's localhost isn't this computer's, so its links keep the usual opener.
  if (link?.kind !== "url" || source?.machine || !source?.space) return "pass";
  const links = linkSettings(await person());
  if (!(link.program ? links.programs : links.enabled) || route(links, link.url) !== "astrolabe") return "pass";

  const all = panes();
  const tabOf = (pane) => all.find((p) => p.pane === pane)?.tab;
  // A program's link takes the keyboard only from its own terminal, never from where the person is.
  const focus = !link.program || all.some((p) => p.focused && p.pane === source.pane);
  if (links.where === "space") {
    // Links open in Personal, so a page in a named profile is never reused.
    const open = browsers().filter((b) => b.space === source.space && b.pane && b.profile === "person" && !b.profile_id && b.shown !== false);
    // Nor does it replace a page the person is on, or one in another tab, which they may be reading.
    const inUse = (pane) => link.program && all.some((p) => p.focused && p.pane === pane);
    const browser = open.find((b) => tabOf(b.pane) === source.tab && !inUse(b.pane)) ?? (link.program ? undefined : open[0]);
    if (browser) {
      // A page of its own beside the one there; an empty one is used.
      run(browser.url === "about:blank" ? "browser.navigate" : "browser.page_new", { browser: browser.browser, url: link.url });
      if (focus) run("pane.focus", { pane: browser.pane });
      return "handled";
    }
  }
  const pane = source.pane ? { pane: source.pane } : {};
  if (links.where === "tab" || !source.pane) run("browser.open", { url: link.url, place: "tab", ...pane, focus });
  else run("browser.open", { url: link.url, place: "right", ...pane, focus });
  return "handled";
}
