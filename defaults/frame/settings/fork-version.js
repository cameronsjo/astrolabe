// FORK(app-update): the version beside "Settings", kept inside the page list. A fork build's
// version (0.1.21-fork-000623) is wider than the list, so it shows as "Build 623", the name the
// sidebar's update line uses; the tooltip and the Updates page have it in full. Any other version
// shows as itself and is cut short where the list ends.
import { div } from "gpui-kit";
import { MONO } from "./ui.js";

// "Build 623" for a fork build, null for any other version. The pattern is What's new's
// (frame/whatsnew/fork.js versionLabel): folders can't import each other, so a test pins them equal.
export function buildLabel(version) {
  const m = /^\d+\.\d+\.\d+-fork-(\d{6})$/.exec(String(version ?? ""));
  return m ? `Build ${Number(m[1])}` : null;
}

// What goes after the title: a list, for .children(). A small window's list has no room for
// "Build 623", so it leaves that out.
export function headerVersion(t, version, compact) {
  const build = buildLabel(version);
  if (!version || (compact && build)) return [];
  return [div().id("st-version").min_w(0).truncate().text_size(10.5).font_family(MONO).text_color(t.dim)
    .tooltip(version).child(build ?? version)];
}
