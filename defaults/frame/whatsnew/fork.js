// FORK(app-update): What's new names a fork build the way a person reads it.
// A fork build's version is <upstream>-fork-<6-digit build number>
// (scripts/fork/stamp-version): 0.1.21-fork-000412 shows as
// "Astrolabe build 412", with "on Herdr 0.1.21" beside its date. Upstream's
// own versions keep upstream's "Herdr <version>".

export const APP_NAME = "Astrolabe";

export function versionLabel(version) {
  const m = /^(\d+\.\d+\.\d+)-fork-(\d{6})$/.exec(String(version ?? ""));
  if (!m) return { name: `Herdr ${version}`, base: "" };
  return { name: `${APP_NAME} build ${Number(m[2])}`, base: `on Herdr ${m[1]}` };
}
