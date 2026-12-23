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

const WEB = /^https?:\/\/([^/?#]+)([^?#]*)/i;
// Parsers disagree on a backslash (`https://a.test\@b.test` is a.test to a browser and b.test to
// macOS) and on a port that isn't a number (`http://b.test:x.localhost`), and an escaped or non-ASCII
// host is spelled another way once loaded.
const UNCLEAR = /[\s\\\x00-\x1f\x7f]/;
const CLEAR_HOST = /^(?:\[[0-9a-f:.]+\]|[!-$&-9;-Z^-~]+)$/;

function hostOf(authority) {
  const host = authority.slice(authority.lastIndexOf("@") + 1).toLowerCase();
  const bare = host.startsWith("[") ? host.replace(/\]:\d*$/, "]") : host.replace(/:\d*$/, "");
  return bare.replace(/\.$/, "");
}

// Many servers read `/a/../login`, `//login` and `/%6cogin` as `/login`.
function plainPath(path) {
  const out = [];
  const plain = path.replace(/%[2-7][0-9a-f]/gi, (code) => {
    const char = String.fromCharCode(parseInt(code.slice(1), 16));
    return /[\w.~-]/.test(char) ? char : code;
  });
  // As a browser does, `..` can take back an empty part (`/login//..` is `/login/`), so those go last.
  for (const part of plain.split("/").slice(1)) {
    if (part === "..") out.pop();
    else if (part !== ".") out.push(part);
  }
  return `/${out.filter(Boolean).join("/")}`;
}

/** `{ host, path }` of an http(s) url, or null when it isn't one or its host isn't clear. */
export function parts(url) {
  if (typeof url !== "string" || UNCLEAR.test(url)) return null;
  const m = WEB.exec(url);
  const host = m && hostOf(m[1]);
  return host && CLEAR_HOST.test(host) ? { host, path: plainPath(m[2]) } : null;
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

/** `*.host` covers the host itself and everything under it; `host/path` covers that path and below, in any case. */
export function matches(rule, { host, path }) {
  const slash = rule.indexOf("/");
  const name = slash < 0 ? rule : rule.slice(0, slash);
  const under = slash < 0 ? "" : rule.slice(slash).toLowerCase();
  const at = path.toLowerCase();
  const hostOk = name.startsWith("*.") ? host === name.slice(2) || host.endsWith(name.slice(1)) : host === name;
  return hostOk && (!under || at === under || at.startsWith(`${under}/`));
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
  if (!p) return WEB.test(url) ? "web" : null; // an unclear host is on no list
  if (links.outside.some((rule) => matches(rule, p))) return "web";
  if (links.inside.some((rule) => matches(rule, p))) return "astrolabe";
  return links.other;
}
