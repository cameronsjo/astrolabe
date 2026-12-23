// FORK(word-colors): what the app's word tagger loads. scripts/fork/vendor-wink bundles this with
// wink-nlp and its English model into crates/herdr-shell/src/fork_words/wink.js.
import winkNLP from "wink-nlp";
import model from "wink-eng-lite-web-model";

// The order of Kind in fork_words.rs. Helper verbs ("is", "could") count as verbs, as in yaae.
const KINDS = { NOUN: 0, PROPN: 0, VERB: 1, AUX: 1, ADJ: 2, ADV: 3, CCONJ: 4, SCONJ: 4 };
const nlp = winkNLP(model, ["sbd", "pos"]);

// The colored words of `text` as [start, end, kind, start, end, kind, ...], in UTF-16 units.
export function tag(text) {
  const its = nlp.its, out = [];
  let at = 0;
  nlp.readDoc(text).tokens().each((token) => {
    const word = token.out(its.value);
    let start = at + token.out(its.precedingSpaces).length;
    // wink rewrites a few characters (ligatures), so its lengths can drift from the text's: find
    // the word again, and skip one that isn't there.
    if (!text.startsWith(word, start)) start = text.indexOf(word, at);
    if (start < 0) return;
    at = start + word.length;
    const kind = KINDS[token.out(its.pos)];
    if (kind !== undefined) out.push(start, at, kind);
  });
  return out;
}
