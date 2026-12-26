// FORK(word-colors): what the app's word tagger loads. scripts/fork/vendor-wink bundles this with
// wink-nlp and its English model into crates/herdr-shell/src/fork_words/wink.js.
import winkNLP from "wink-nlp";
import model from "wink-eng-lite-web-model";

// The order of Kind in fork_words.rs. Helper verbs ("is", "could") count as verbs, as in yaae.
const KINDS = { NOUN: 0, PROPN: 0, VERB: 1, AUX: 1, ADJ: 2, ADV: 3, CCONJ: 4, SCONJ: 4 };
const nlp = winkNLP(model, ["sbd", "pos"]);

// PDFs join some letters into one character, and mark where a word may break with a hyphen nobody
// sees; wink would cut the word there.
const JOINED = { "\u00AD": "", "ﬀ": "ff", "ﬁ": "fi", "ﬂ": "fl", "ﬃ": "ffi", "ﬄ": "ffl", "ﬅ": "st", "ﬆ": "st" };

// wink knows a plain word or a bare number at once and takes a dozen splits over anything else, and over an unbroken
// run the square of its length. So ids, hashes, "%s" and runs longer than any English word never
// reach it, and of the rest that isn't PLAIN ("(see", "half-baked", "café", "50%", "1.") a paragraph gets
// ODD, several times what prose has. What is left out stays uncolored.
const PUNCTUATION = ".,;:!?'\"“”‘’«»()\\[\\]\\-\u2010-\u2015…/";
const READ = new RegExp(`^(?:[\\p{L}\\p{M}${PUNCTUATION}]+|[\\d$€£%${PUNCTUATION}]+)$`, "u");
const PLAIN = /^(?:[A-Za-z]+[.,;:!?]?|\d+)$/;
const ODD = 600;

// `text` as wink reads it, and where each of its units is in `text` (null: at the same place).
function readable(text) {
  // The spaces wink doesn't split at would make one run of many.
  text = text.replace(/[^\S \t\r\n]/g, " ");
  let from = null;
  if (/[\u00ADﬀ-ﬆ]/.test(text)) {
    let split = "";
    from = [];
    for (let i = 0; i < text.length; i++) {
      const letters = JOINED[text[i]] ?? text[i];
      for (let n = 0; n < letters.length; n++) from.push(i);
      split += letters;
    }
    from.push(text.length);
    text = split;
  }
  let odd = 0;
  const reads = (run) => run.length <= 48 && (PLAIN.test(run) || (READ.test(run) && ++odd <= ODD));
  return [text.replace(/\S+/g, (run) => reads(run) ? run : " ".repeat(run.length)), from];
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
