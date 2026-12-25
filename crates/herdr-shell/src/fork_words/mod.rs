//! FORK(word-colors): which words of a paragraph are nouns, verbs, weak `be`
//! verbs, pronoun contractions, adjectives, adverbs, and conjunctions, for
//! `TextView`'s `word_color`.
//!
//! The tagger is a native pure-Rust 10-tag orthographic `Tok2Vec` `W8A8` model
//! (`prose_pos_10t_i8.bin`, 502,348 bytes; see `SOURCE.md`), with no JavaScript
//! runtime or heap-heavy model initialization.
//!
//! [`look_up`] answers at once from what is already tagged and queues what
//! isn't. The paragraph asked for last goes first: gpui-base draws a whole
//! document once to measure it and only what is on screen from then on, so
//! each redraw moves the paragraphs in sight ahead of the rest.

mod model;
mod orth;
mod symbols;

use std::{
    cell::RefCell,
    collections::HashMap,
    ops::Range,
    sync::{
        Arc, LazyLock, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};
#[cfg(not(test))]
use std::time::Duration;

use gpui::SharedString;

const MODEL_BYTES: &[u8] = include_bytes!("prose_pos_10t_i8.bin");
static MODEL: LazyLock<model::CompactModel10> =
    LazyLock::new(|| model::CompactModel10::from_bytes(MODEL_BYTES));

/// The longest paragraph tagged, in bytes; a longer one stays plain.
const MAX_TEXT: usize = 16 * 1024;
/// How long the worker keeps its scratch buffers warm without work.
#[cfg(not(test))]
const IDLE: Duration = Duration::from_secs(300);
/// How many bytes a generation of the cache holds; there are two. All that one
/// frame draws has to fit, or it would be tagged again on every frame: a big
/// table is one block with thousands of paragraphs, and every edit measures the
/// whole document. The Doc pane's longest document takes well under this.
const GENERATION: usize = 32 * 1024 * 1024;
/// What an entry takes beside its text and words, roughly.
const ENTRY: usize = 160;

/// A kind of word accepted by `TextView.word_color`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Noun,
    Verb,
    WeakVerb,
    ContractedVerb,
    Adjective,
    Adverb,
    Conjunction,
}

impl Kind {
    pub(crate) const ALL: [Kind; 7] = [
        Kind::Noun,
        Kind::Verb,
        Kind::WeakVerb,
        Kind::ContractedVerb,
        Kind::Adjective,
        Kind::Adverb,
        Kind::Conjunction,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::Noun => "noun",
            Kind::Verb => "verb",
            Kind::WeakVerb => "weak_verb",
            Kind::ContractedVerb => "contracted_verb",
            Kind::Adjective => "adjective",
            Kind::Adverb => "adverb",
            Kind::Conjunction => "conjunction",
        }
    }

    pub(crate) fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    fn from_tag10(tag: usize) -> Option<Self> {
        match tag {
            model::TAG_NOUN => Some(Kind::Noun),
            model::TAG_VERB_ACTION | model::TAG_VERB_AUX => Some(Kind::Verb),
            model::TAG_VERB_BE => Some(Kind::WeakVerb),
            model::TAG_VERB_CONTRACTED => Some(Kind::ContractedVerb),
            model::TAG_ADJ => Some(Kind::Adjective),
            model::TAG_ADV => Some(Kind::Adverb),
            model::TAG_CONJ => Some(Kind::Conjunction),
            _ => None,
        }
    }
}

/// The words of one paragraph that have a kind, as byte ranges, in order.
pub(crate) type Tagged = Arc<[(Range<usize>, Kind)]>;

/// A paragraph in the worker's hands.
#[derive(Clone)]
pub(crate) struct Waiting {
    words: Arc<OnceLock<Tagged>>,
    /// When it was last asked for, by [`ASKED`]'s count.
    asked: Arc<AtomicU64>,
    /// Closed, never sent on, once the worker is done with the paragraph.
    done: async_channel::Receiver<()>,
}

impl Waiting {
    /// Whether the paragraph is tagged, or never will be.
    pub(crate) fn is_done(&self) -> bool {
        self.done.is_closed()
    }
}

/// What is known about a paragraph now.
pub(crate) enum Lookup {
    Tagged(Tagged),
    /// Queued: draw it plain, and again when this is done.
    Waiting(Waiting),
}

#[derive(Clone)]
enum Entry {
    Tagged(Tagged),
    Waiting(Waiting),
}

/// The tagged paragraphs, by text. Two generations: when the new one is full
/// it becomes the old one, and the old one's unused paragraphs are let go.
#[derive(Default)]
struct Cache {
    new: HashMap<SharedString, Entry>,
    /// What `new` holds, in bytes.
    held: usize,
    old: HashMap<SharedString, Entry>,
}

impl Cache {
    fn get(&mut self, text: &SharedString) -> Option<Entry> {
        if let Some(entry) = self.new.get(text) {
            return Some(entry.clone());
        }
        let (text, entry) = self.old.remove_entry(text)?;
        self.put(text, entry.clone());
        Some(entry)
    }

    fn put(&mut self, text: SharedString, entry: Entry) {
        let bytes = size(&text, &entry);
        if let Some((text, entry)) = self.new.remove_entry(&text) {
            self.held -= size(&text, &entry);
        }
        if self.held + bytes > GENERATION {
            self.old = std::mem::take(&mut self.new);
            self.held = 0;
        }
        self.held += bytes;
        self.new.insert(text, entry);
    }
}

fn size(text: &SharedString, entry: &Entry) -> usize {
    let words = match entry {
        Entry::Tagged(tagged) => size_of_val(&**tagged),
        Entry::Waiting(_) => 0,
    };
    ENTRY + text.len() + words
}

thread_local! {
    /// Drawing is on one thread, and only drawing asks.
    static CACHE: RefCell<Cache> = RefCell::default();
}

/// The words of `text`, or a wait for them.
pub(crate) fn look_up(text: &SharedString) -> Lookup {
    if text.len() > MAX_TEXT || !text.contains(char::is_alphabetic) {
        return Lookup::Tagged(Arc::from([]));
    }
    CACHE.with_borrow_mut(|cache| {
        let entry = cache.get(text).unwrap_or_else(|| {
            let entry = Entry::Waiting(queue(text.to_string()));
            cache.put(text.clone(), entry.clone());
            entry
        });
        let waiting = match entry {
            Entry::Tagged(tagged) => return Lookup::Tagged(tagged),
            Entry::Waiting(waiting) => waiting,
        };
        if !waiting.is_done() {
            waiting
                .asked
                .store(ASKED.fetch_add(1, Ordering::Relaxed), Ordering::Relaxed);
            return Lookup::Waiting(waiting);
        }
        // Closed with no words is a worker that went away: the text stays plain.
        let tagged = waiting
            .words
            .get()
            .cloned()
            .unwrap_or_else(|| Arc::from([]));
        cache.put(text.clone(), Entry::Tagged(tagged.clone()));
        Lookup::Tagged(tagged)
    })
}

/// What drawing knows about `text`: `None` if it never asked, else whether it
/// has its words.
#[cfg(test)]
pub(crate) fn asked(text: &str) -> Option<bool> {
    CACHE.with_borrow_mut(|cache| {
        let entry = cache.get(&SharedString::from(text.to_owned()))?;
        Some(matches!(entry, Entry::Tagged(_)))
    })
}

/// Counts the times a waiting paragraph was asked for.
static ASKED: AtomicU64 = AtomicU64::new(1);

struct Job {
    text: String,
    asked: Arc<AtomicU64>,
    words: Arc<OnceLock<Tagged>>,
    /// Dropped with the job, which closes the paragraph's [`Waiting::done`].
    done: async_channel::Sender<()>,
}

impl Job {
    fn new(text: String) -> (Self, Waiting) {
        let (sender, done) = async_channel::bounded(1);
        let words = Arc::new(OnceLock::new());
        let asked = Arc::<AtomicU64>::default();
        let job = Self {
            text,
            asked: asked.clone(),
            words: words.clone(),
            done: sender,
        };
        (job, Waiting { words, asked, done })
    }

    /// The job to do next, out of `jobs`: the one asked for last. Jobs whose
    /// paragraph has left the cache are let go.
    fn next(jobs: &mut Vec<Job>) -> Option<Job> {
        jobs.retain(|job| job.done.receiver_count() > 0);
        let (at, _) = jobs
            .iter()
            .enumerate()
            .max_by_key(|(_, job)| job.asked.load(Ordering::Relaxed))?;
        Some(jobs.swap_remove(at))
    }

    fn run(self, tagger: &mut Tagger) {
        let _ = self.words.set(tagger.tag(&self.text));
    }
}

/// Hands `text` to the worker, which starts on first use.
#[cfg(not(test))]
fn queue(text: String) -> Waiting {
    use std::sync::mpsc;

    static WORKER: LazyLock<Option<mpsc::Sender<Job>>> = LazyLock::new(|| {
        let (jobs, inbox) = mpsc::channel::<Job>();
        std::thread::Builder::new()
            .name("word-colors".into())
            .spawn(move || work(&inbox))
            .inspect_err(|error| tracing::warn!(%error, "word colors: no thread for the tagger"))
            .ok()
            .map(|_| jobs)
    });

    fn work(inbox: &mpsc::Receiver<Job>) {
        let mut tagger = Tagger::default();
        let mut jobs: Vec<Job> = Vec::new();
        loop {
            if jobs.is_empty() {
                match inbox.recv_timeout(IDLE) {
                    Ok(job) => jobs.push(job),
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        tagger.rest();
                        match inbox.recv() {
                            Ok(job) => jobs.push(job),
                            Err(_) => return,
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
            jobs.extend(inbox.try_iter());
            if let Some(job) = Job::next(&mut jobs) {
                job.run(&mut tagger);
            }
        }
    }

    let (job, waiting) = Job::new(text);
    if let Some(worker) = &*WORKER {
        let _ = worker.send(job);
    }
    waiting
}

#[cfg(test)]
thread_local! {
    static TAGGER: RefCell<Tagger> = RefCell::default();
    /// The jobs a test holds back, once it called [`hold`].
    static HELD: RefCell<Option<Vec<Job>>> = const { RefCell::new(None) };
}

/// GPUI's test scheduler fails a test that another thread wakes, so tests tag
/// in place, or when they say so.
#[cfg(test)]
fn queue(text: String) -> Waiting {
    let (job, waiting) = Job::new(text);
    HELD.with_borrow_mut(|held| match held {
        Some(held) => held.push(job),
        None => TAGGER.with_borrow_mut(|tagger| job.run(tagger)),
    });
    waiting
}

/// Leaves paragraphs waiting until [`release`].
#[cfg(test)]
pub(crate) fn hold() {
    HELD.set(Some(Vec::new()));
}

/// Tags the paragraphs held back, and the next ones in place again.
#[cfg(test)]
pub(crate) fn release() {
    for job in HELD.take().into_iter().flatten() {
        TAGGER.with_borrow_mut(|tagger| job.run(tagger));
    }
}

/// Native pure-Rust tagger reusing its scratch buffers across paragraphs.
struct Tagger {
    scratch: model::Scratch10,
    ids: Vec<usize>,
}

impl Default for Tagger {
    fn default() -> Self {
        Self {
            scratch: model::Scratch10::new(64),
            ids: Vec::with_capacity(64),
        }
    }
}

impl Tagger {
    fn tag(&mut self, text: &str) -> Tagged {
        let (clean, bmap) = orth::readable(text);
        let ranges = orth::split_sentences_ranges(&clean);
        if ranges.is_empty() {
            return Arc::from([]);
        }
        let mut out = Vec::new();
        for seg_range in ranges {
            let seg = &clean[seg_range.clone()];
            let words = orth::split_orth_words(seg);
            if words.is_empty() {
                continue;
            }
            let pairs: Vec<(&str, &str)> = words
                .iter()
                .map(|w| (w.text.as_str(), w.norm.as_str()))
                .collect();
            MODEL.tag_into(&pairs, &mut self.scratch, &mut self.ids);
            for (word, &tag10) in words.iter().zip(self.ids.iter()) {
                if orth::is_code_like_word(&word.text) {
                    continue;
                }
                let Some(kind) = Kind::from_tag10(tag10) else {
                    continue;
                };
                let start = bmap[seg_range.start + word.start_b];
                let end = bmap[seg_range.start + word.end_b];
                if start < end && text.is_char_boundary(start) && text.is_char_boundary(end) {
                    out.push((start..end, kind));
                }
            }
        }
        out.into()
    }

    /// Shrinks scratch buffers back down when idle.
    #[cfg(not(test))]
    fn rest(&mut self) {
        self.scratch = model::Scratch10::new(64);
        self.ids = Vec::with_capacity(64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_asked_for_last_goes_first_and_what_nobody_wants_goes_away() {
        let (mut jobs, waits): (Vec<_>, Vec<_>) = ["first", "seen", "gone", "last"]
            .map(|text| Job::new(text.to_owned()))
            .into_iter()
            .unzip();
        for (order, wait) in waits.iter().enumerate() {
            wait.asked.store(order as u64 + 1, Ordering::Relaxed);
        }
        waits[1].asked.store(9, Ordering::Relaxed);
        let mut waits = waits;
        waits.remove(2);
        let order: Vec<_> = std::iter::from_fn(|| Job::next(&mut jobs))
            .map(|job| job.text)
            .collect();
        assert_eq!(order, ["seen", "last", "first"]);
    }

    fn words(text: &str) -> Vec<(String, Kind)> {
        let Lookup::Tagged(tagged) = look_up(&SharedString::from(text.to_owned())) else {
            panic!("tests tag in place");
        };
        tagged
            .iter()
            .map(|(range, kind)| (text[range.clone()].to_owned(), *kind))
            .collect()
    }

    #[test]
    fn words_get_their_kind() {
        use Kind::*;
        let expect = [
            ("quick", Adjective),
            ("dog", Noun),
            ("quietly", Adverb),
            ("jumps", Verb),
            ("and", Conjunction),
            ("is", WeakVerb),
            ("happy", Adjective),
        ];
        let words = words("The quick dog quietly jumps, and it is happy.");
        for (word, kind) in expect {
            assert!(
                words.contains(&(word.to_owned(), kind)),
                "{word} is not {kind:?}: {words:?}"
            );
        }
        for plain in ["The", "it", ",", "."] {
            assert!(
                !words.iter().any(|(word, _)| word == plain),
                "{plain}: {words:?}"
            );
        }
    }

    #[test]
    fn contractions_colloquial_gerunds_and_title_case_stay_whole() {
        use Kind::*;
        let bel = words("Don't Stop Believin'");
        assert!(bel.contains(&("Don't".to_owned(), Verb)), "{bel:?}");
        assert!(bel.contains(&("Stop".to_owned(), Verb)), "{bel:?}");
        assert!(bel.contains(&("Believin'".to_owned(), Verb)), "{bel:?}");

        let ain = words("You Ain't Got Nuthin");
        assert!(ain.contains(&("Ain't".to_owned(), WeakVerb)), "{ain:?}");
        assert!(ain.contains(&("Got".to_owned(), Verb)), "{ain:?}");

        let mix = words("I'm sure she's ready and let's visit the dog's house.");
        assert!(mix.contains(&("I'm".to_owned(), ContractedVerb)), "{mix:?}");
        assert!(mix.contains(&("she's".to_owned(), ContractedVerb)), "{mix:?}");
        assert!(mix.contains(&("let's".to_owned(), Verb)), "{mix:?}");
        assert!(mix.contains(&("dog's".to_owned(), Noun)), "{mix:?}");

        let title = words("Beautiful Disaster");
        assert!(title.contains(&("Beautiful".to_owned(), Adjective)), "{title:?}");
        assert!(title.contains(&("Disaster".to_owned(), Noun)), "{title:?}");

        let its = words("The tree lost its leaves.");
        assert!(!its.iter().any(|(w, _)| w == "its"), "{its:?}");
    }

    #[test]
    fn offsets_survive_emoji_accents_ligatures_and_odd_spaces() {
        let text = "😀 café  owners\u{a0}write the ﬁnal oﬃce plan\n\tslowly";
        let words = words(text);
        for word in ["owners", "write", "ﬁnal", "oﬃce", "plan", "slowly"] {
            assert!(
                words.iter().any(|(got, _)| got == word),
                "{word}: {words:?}"
            );
        }
        assert!(
            words
                .iter()
                .all(|(word, _)| !word.contains(char::is_whitespace)),
            "{words:?}"
        );
    }

    #[test]
    fn ids_and_long_unbroken_runs_are_left_out() {
        let blob = "aB3/".repeat(3000);
        let words = words(&format!(
            "The key {blob} opens a1b2c3d the \"door\" %s CAM_12."
        ));
        let words: Vec<_> = words.iter().map(|(word, _)| word.as_str()).collect();
        assert_eq!(words, ["key", "opens", "door"]);
    }

    #[test]
    fn only_so_many_odd_words_are_read() {
        assert_eq!(words(&"(cats ".repeat(2000)).len(), 600);
        assert_eq!(words(&"cats ".repeat(2000)).len(), 2000);
        let after = |runs: &str| words(&(runs.repeat(700) + "(cats")).len();
        assert_eq!(after("7 "), 1, "a bare number is quick to read");
        assert_eq!(after("7. "), 0, "a number with a mark is not");
    }

    #[test]
    fn a_hidden_hyphen_does_not_cut_a_word() {
        assert_eq!(
            words("They care\u{ad}fully under\u{ad}stand it."),
            [
                ("care\u{ad}fully".to_owned(), Kind::Adverb),
                ("under\u{ad}stand".to_owned(), Kind::Verb),
            ]
        );
    }

    #[test]
    fn text_with_no_words_and_very_long_text_are_not_tagged() {
        assert!(words("12 + 30 = 42").is_empty());
        assert!(words("").is_empty());
        assert!(words(&"word ".repeat(MAX_TEXT / 5 + 1)).is_empty());
    }

    #[test]
    fn a_paragraph_named_like_an_object_property_is_text() {
        for text in [
            "constructor",
            "__proto__ toString hasOwnProperty",
            "\u{0} \u{feff}x",
        ] {
            words(text);
        }
        assert!(!words("the constructor works").is_empty());
    }

    #[test]
    fn a_full_cache_keeps_what_is_still_drawn() {
        let mut cache = Cache::default();
        let text = |n: usize| SharedString::from(format!("p{n}"));
        let entry = || Entry::Tagged(Arc::from([]));
        cache.put(text(0), entry());
        let words: Tagged = vec![(0..1, Kind::Noun); 4000].into();
        for n in 1..1500 {
            cache.put(text(n), Entry::Waiting(Job::new(String::new()).1));
            cache.put(text(n), Entry::Tagged(words.clone()));
            assert!(
                cache.get(&text(0)).is_some(),
                "drawn every frame: kept at {n}"
            );
        }
        assert!(cache.get(&text(1)).is_none());
        for part in [&cache.new, &cache.old] {
            let held: usize = part.iter().map(|(text, entry)| size(text, entry)).sum();
            assert!(held > 0 && held <= GENERATION, "{held}");
        }
        let held: usize = cache
            .new
            .iter()
            .map(|(text, entry)| size(text, entry))
            .sum();
        assert_eq!(cache.held, held);
    }

    #[test]
    fn a_frame_of_very_many_paragraphs_stays_known() {
        let mut cache = Cache::default();
        let text = |n: usize| SharedString::from(format!("p{n}"));
        for n in 0..20_000 {
            cache.put(text(n), Entry::Tagged(Arc::from([(0..1, Kind::Noun)])));
        }
        assert!((0..20_000).all(|n| cache.get(&text(n)).is_some()));
    }

    #[test]
    fn the_bundle_is_the_one_its_source_file_names() {
        use sha2::{Digest as _, Sha256};
        let sha = format!("{:x}", Sha256::digest(MODEL_BYTES));
        assert!(
            include_str!("SOURCE.md").contains(&sha),
            "prose_pos_10t_i8.bin hashes to {sha}"
        );
    }
}
