// FORK(web-links): what Enter does with typed text: opens an address, searches plain words, holds the
// rest. A copy of the browser bar's rules (sheet-pane/browser.js; mods can't import across folders),
// held equal by scripts/fork/web-links.test.ts. Pure.

/** Whether `text` is a hostname by the strict rule (the host's `strict_host`
 *  too, which has no IPv6 case): localhost, an IPv4 address, a bracketed IPv6 literal, or labels of
 *  ASCII letters, digits and - (1-63 each, none starting or ending with -,
 *  253 in all) whose last is letters only, at least 2. A pasted JWT, or a
 *  dotted secret whose last label holds a digit, `_` or one letter, fails, so
 *  it is never looked up as a host. A dotted string whose last label is
 *  letters only passes and is looked up (an accepted limit, plan Q3). */
export function strictHost(text) {
  const h = text.toLowerCase();
  if (h === "localhost" || /^\[[0-9a-f:.]+\]$/.test(h)) return true;
  if (/^\d{1,3}(\.\d{1,3}){3}$/.test(h)) return h.split(".").every((n) => Number(n) <= 255);
  const labels = h.split(".");
  return h.length <= 253
    && labels.length >= 2
    && labels.every((l) => /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(l))
    && /^[a-z]{2,}$/.test(labels[labels.length - 1]);
}

/** One word of a plain query: letters and digits, with ' ’ . + # - inside and
 *  ? ! , . at its end (what is rust?, node.js, c++, hello,). */
const WORD = /^[\p{L}\p{N}][\p{L}\p{N}'’.+#-]*[?!,]?$/u;

/** A number word: decimal digits (any script), groups joined by any joiner
 *  WORD allows inside a word, and WORD's end mark. Keep the joiners equal to
 *  WORD's, or a code joined by the missing one searches unheld (CAM-2538). */
const NUMBER_WORD = /^\p{Nd}+(?:['’.+#-]\p{Nd}+)*[?!,.]?$/u;

/** Whether `text` reads as a plain-words query, safe to send to a search
 *  engine unasked: every word is a WORD; no word of 20 or more characters
 *  but all-lowercase letters; no run of 6 or more digits in a word, and no
 *  6 or more digits across adjacent number words (digits joined by any
 *  joiner WORD allows, - . ' ’ + #, inside a word, or by spaces between
 *  them: a code or card number typed in groups, "482 913", "482-913",
 *  "482+913", "1234 5678 9012 3456"). A digit is any Unicode decimal digit
 *  (\p{Nd}: full-width "４８２９１３", Arabic-Indic "٤٨٢٩١٣"), as WORD
 *  accepts them (CAM-2538); and a one-word
 *  query of 8 or more characters doesn't mix letters and digits.
 *  An allowlist of what a query looks like, not a list of key formats.
 *  Accepted limits (CAM-2398 plan, Q3): a short mixed word inside a longer
 *  query ("rust 1a2b3c"), a run-together lowercase passphrase, and one
 *  letters-only word under 20 characters ("Kubernetes", or a password
 *  like it) still pass. */
export function plainWords(text) {
  const words = text.trim().split(/\s+/);
  if (!words.every((w) => WORD.test(w))) return false;
  if (words.some((w) => w.length >= 20 && !/^[\p{Ll}'’-]+[?!,.]?$/u.test(w))) return false;
  let digits = 0; // in the current run of adjacent number words
  for (const w of words) {
    if (/\p{Nd}{6}/u.test(w)) return false;
    digits = NUMBER_WORD.test(w) ? digits + w.replace(/\P{Nd}/gu, "").length : 0;
    if (digits >= 6) return false;
  }
  const w = words[0];
  if (words.length === 1 && w.length >= 8 && /\p{L}/u.test(w) && /\p{N}/u.test(w)) return false;
  return true;
}

/** What Enter does with the field's text, given the address it shows:
 *  { leave } (empty or unchanged), { open: url } (an http, https or
 *  about:blank url as typed, the only ones a page opens; another scheme is
 *  held, so pasted "name:value" text never reaches the navigate error; a
 *  strict host, then a port or path, with https://, or http:// for
 *  localhost and IP literals; a dotless name:port with http://),
 *  { search: url } (plain words), or { held: url } (anything else, with the
 *  search url the person may still choose). */
export function decide(text, shown) {
  const s = text.trim();
  if (!s || s === shown) return { leave: true };
  const search = "https://duckduckgo.com/?q=" + encodeURIComponent(s);
  // A space typed into the shown address's path or query is part of it. Pasted text with another
  // site's address and more after it stays held.
  const site = (u) => /^https?:\/\/[^\s/?#]+(?=[/?#])/i.exec(u ?? "")?.[0];
  if (site(s) && site(s) === site(shown) && s.indexOf("://", 8) < 0) return { open: s.replace(/\s/g, encodeURIComponent) };
  const words = () => (plainWords(s) ? { search } : { held: search });
  if (/\s/.test(s)) return words();
  if (/^[a-z][a-z0-9+.-]*:(?!\d)/i.test(s)) return /^(https?:\/\/|about:blank$)/i.test(s) ? { open: s } : { held: search };
  // A port past 65535 marks no address.
  if (Number(/^[^/?#]*:(\d+)(?:[/?#]|$)/.exec(s)?.[1] ?? 0) > 65535) return words();
  const m = /^([^/?#]+?)(?::\d{1,5})?(?:[/?#].*)?$/.exec(s);
  if (m && strictHost(m[1])) {
    const local = m[1].toLowerCase() === "localhost" || m[1].startsWith("[") || /^[\d.]+$/.test(m[1]);
    return { open: (local ? "http://" : "https://") + s };
  }
  if (/^[a-z0-9-]+:\d{1,5}(?:[/?#].*)?$/i.test(s)) return { open: "http://" + s };
  return words();
}
