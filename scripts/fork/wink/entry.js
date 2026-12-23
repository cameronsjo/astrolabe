// FORK(word-colors): what the app's word tagger loads. scripts/fork/vendor-wink bundles this with
// wink-nlp and its English model into crates/herdr-shell/src/fork_words/wink.js.
import winkNLP from "wink-nlp";
import model from "wink-eng-lite-web-model";

// The order of Kind in fork_words.rs. Helper verbs ("is", "could") count as verbs, as in yaae.
const KINDS = { NOUN: 0, PROPN: 0, VERB: 1, AUX: 1, ADJ: 2, ADV: 3, CCONJ: 4, SCONJ: 4 };
const nlp = winkNLP(model, ["sbd", "pos"]);

// PDFs join some letters into one character, which wink would cut out of its word.
const JOINED = { "ﬀ": "ff", "ﬁ": "fi", "ﬂ": "fl", "ﬃ": "ffi", "ﬄ": "ffl", "ﬅ": "st", "ﬆ": "st" };

// `text` as wink reads it, and where each of its units is in `text` (null: at the same place).
function readable(text) {
  // wink's time grows with the square of an unbroken run (a base64 blob, a line of dashes), and no
  // English word is this long: such a run reads as spaces.
  text = text.replace(/\S{49,}/g, (run) => " ".repeat(run.length));
  if (!/[ﬀ-ﬆ]/.test(text)) return [text, null];
  let split = "";
  const at = [];
  for (let i = 0; i < text.length; i++) {
    const letters = JOINED[text[i]] ?? text[i];
    for (let n = 0; n < letters.length; n++) at.push(i);
    split += letters;
  }
  at.push(text.length);
  return [split, at];
}

// The colored words of `text` as [start, end, kind, start, end, kind, ...], in UTF-16 units.
export function tag(text) {
  const [read, from] = readable(text), its = nlp.its, out = [];
  let at = 0;
  nlp.readDoc(read).tokens().each((token) => {
    const word = token.out(its.value);
    let start = at + token.out(its.precedingSpaces).length;
    // wink rewrites a few characters, so its lengths can drift from the text's: find the word
    // again, and skip one that isn't there.
    if (!read.startsWith(word, start)) start = read.indexOf(word, at);
    if (start < 0) return;
    at = start + word.length;
    const kind = KINDS[token.out(its.pos)];
    if (kind !== undefined) out.push(from ? from[start] : start, from ? from[at] : at, kind);
  });
  return out;
}
