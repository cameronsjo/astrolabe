// FORK(browser-links): which web links from a terminal open in a browser pane. Pure: no imports.
// `defaults/frame/settings/fork-link-rules.js` is the same file, for the Settings page: a mod and a
// frame can't import each other. `scripts/fork/browser-links.test.ts` fails when they differ.

// Checked in this order: `outside`, then `inside`, then `other`.
export const DEFAULTS = {
  enabled: true, // clicks in a terminal
  programs: true, // links a program opens through $BROWSER
  other: "web", // hosts on neither list: "web" or "astrolabe"
  where: "space", // "space" (reuse the space's browser), "right" or "tab"
  inside: ["localhost", "127.0.0.1", "*.localhost", "github.com"],
  // Sign-ins that need passkeys or saved logins.
  outside: ["accounts.google.com", "appleid.apple.com", "github.com/login"],
};

// A backslash ends the host too: browsers read `https://a.test\@b.test` as a.test.
const WEB = /^https?:\/\/([^/\\?#]*)([^?#]*)/i;

function hostOf(authority) {
  const host = authority.slice(authority.lastIndexOf("@") + 1).toLowerCase();
  const bare = host.startsWith("[") ? host.replace(/\]:\d*$/, "]") : host.replace(/:\d*$/, "");
  return bare.replace(/\.$/, "");
}

/** `{ host, path }` of an http(s) url, or null. */
export function parts(url) {
  if (typeof url !== "string" || /[\s\x00-\x1f\x7f]/.test(url)) return null;
  const m = WEB.exec(url);
  const host = m && hostOf(m[1]);
  return host ? { host, path: m[2].replace(/\\/g, "/") } : null;
}

/** What a person typed as a list entry (`host`, `*.host`, `host/path`, or a whole url), or null. */
export function entry(text) {
  const typed = String(text ?? "").trim();
  const wild = /^(?:https?:\/\/)?\*\./i.test(typed);
  const rest = typed.replace(/^https?:\/\//i, "").replace(/^\*\./, "");
  const p = parts(`https://${rest}`);
  if (!p || !/^(?:\[[0-9a-f:.]+\]|[^*[\]:%"'<>]+)$/i.test(p.host)) return null;
  return (wild ? "*." : "") + p.host + p.path.replace(/\/+$/, "");
}

/** `*.host` covers the host itself and everything under it; `host/path` covers that path and below. */
export function matches(rule, { host, path }) {
  const slash = rule.indexOf("/");
  const name = slash < 0 ? rule : rule.slice(0, slash);
  const under = slash < 0 ? "" : rule.slice(slash);
  const hostOk = name.startsWith("*.") ? host === name.slice(2) || host.endsWith(name.slice(1)) : host === name;
  return hostOk && (!under || path === under || path.startsWith(`${under}/`));
}

const list = (value, fallback) => (Array.isArray(value) ? value.map(entry).filter(Boolean) : fallback);
const oneOf = (value, options, fallback) => (options.includes(value) ? value : fallback);

/** settings.json's `browser.links`, with a default for each missing or invalid field. */
export function linkSettings(person) {
  const saved = person?.browser?.links ?? {};
  return {
    enabled: saved.enabled !== false,
    programs: saved.programs !== false,
    other: oneOf(saved.other, ["web", "astrolabe"], DEFAULTS.other),
    where: oneOf(saved.where, ["space", "right", "tab"], DEFAULTS.where),
    inside: list(saved.inside, DEFAULTS.inside),
    outside: list(saved.outside, DEFAULTS.outside),
  };
}

/** Where a link goes: "astrolabe", "web", or null when it isn't a web link. */
export function route(links, url) {
  const p = parts(url);
  if (!p) return null;
  if (links.outside.some((rule) => matches(rule, p))) return "web";
  if (links.inside.some((rule) => matches(rule, p))) return "astrolabe";
  return links.other;
}
