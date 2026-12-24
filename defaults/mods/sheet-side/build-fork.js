// FORK(update-line): which build is running, as the foot's Settings tooltip (Linear CAM-2829):
// "Astrolabe build 124 · a1b2c3d · latest" (an upstream version as itself). The window publishes
// shared "fork.build" ({ version, sha, latest }) and "fork.update_ready" ({ version } while a
// downloaded build waits for the app to quit). Only on a layout whose `update_line` switch is on
// (astrolabe), the one that draws the update line; other layouts keep upstream's "Settings".
// Reached from main.js by one marked seam.

import { layoutOptions, shared } from "herdr";

// A fork build by the name What's new gives it (frame/whatsnew/fork.js versionLabel):
// 0.1.22-fork-000124 is "Astrolabe build 124"; an upstream version stays as it is. Mods can't
// import across folders, so update.js and build-fork.js each hold this; a test pins them equal.
export function buildName(version) {
  const m = /^(\d+\.\d+\.\d+)-fork-(\d{6})$/.exec(String(version ?? ""));
  return m ? `Astrolabe build ${Number(m[2])}` : String(version ?? "");
}

const word = (v) => (typeof v === "string" && v.trim() ? v.trim() : null);

// The tooltip's words, or null for upstream's. sha: missing in a build that didn't record one.
// "latest" only when the app checked and found nothing newer; "update waiting" while a build waits.
export function buildTip(build, ready, options) {
  if (options?.update_line !== true) return null;
  const version = word(build?.version);
  if (!version) return null;
  const state = word(ready?.version) ? "update waiting" : build.latest === true ? "latest" : null;
  return [buildName(version), word(build.sha), state].filter(Boolean).join(" · ");
}

// The Settings button's tooltip on this layout.
export const settingsTip = () => buildTip(shared("fork.build"), shared("fork.update_ready"), layoutOptions()) ?? "Settings";
