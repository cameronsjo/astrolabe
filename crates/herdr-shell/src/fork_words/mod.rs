//! FORK(word-colors): which words of a paragraph are nouns, verbs,
//! adjectives, adverbs and conjunctions, for `TextView`'s `word_color`.
//!
//! The tagger is wink-nlp with its small English model (`wink.js`, MIT; see
//! `SOURCE.md`), the one yaae uses. It is JavaScript, so it runs in a QuickJS
//! runtime of its own, on one worker thread: starting it takes about a third
//! of a second and a long paragraph several milliseconds, too slow for a
//! frame. It gets the paragraph's text and gives back numbers; the runtime has
//! no host functions, no modules to import and no file or network access.
//!
//! [`look_up`] answers at once from what is already tagged and queues
//! what isn't. The paragraph asked for last goes first: gpui-base draws a whole
//! document once to measure it and only what is on screen from then on, so
//! each redraw moves the paragraphs in sight ahead of the rest. The runtime goes away after
//! [`IDLE`] without work, and comes back when there is some.

use std::{
    cell::RefCell,
    collections::HashMap,
    ops::Range,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use gpui::SharedString;

const WINK: &str = include_str!("wink.js");

/// The longest paragraph tagged, in bytes; a longer one stays plain.
const MAX_TEXT: usize = 16 * 1024;
/// How long one paragraph may take before the tagger gives up on it. 16 KB of
/// prose takes about 50 ms, and `entry.js` leaves out what would take seconds.
const MAX_TAGGING: Duration = Duration::from_secs(4);
/// Starting the tagger, on a slow machine with a debug build.
const MAX_STARTING: Duration = Duration::from_secs(30);
/// The runtime's memory cap. It uses about 40 MB.
const MAX_MEMORY: usize = 256 * 1024 * 1024;
/// How long the runtime stays without work.
#[cfg(not(test))]
const IDLE: Duration = Duration::from_secs(300);
/// How many times the tagger may fail to start before it is left alone.
const MAX_FAILURES: u32 = 3;
/// How many bytes a generation of the cache holds; there are two. All that one
/// frame draws has to fit, or it would be tagged again on every frame: a big
/// table is one block with thousands of paragraphs, and every edit measures the
/// whole document. The Doc pane's longest document takes well under this.
const GENERATION: usize = 32 * 1024 * 1024;
/// What an entry takes beside its text and words, roughly.
const ENTRY: usize = 160;

/// A kind of word, in the order `scripts/fork/wink/entry.js` numbers them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Noun,
    Verb,
    Adjective,
    Adverb,
    Conjunction,
}

impl Kind {
    pub(crate) const ALL: [Kind; 5] = [
        Kind::Noun,
        Kind::Verb,
        Kind::Adjective,
        Kind::Adverb,
        Kind::Conjunction,
    ];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::Noun => "noun",
            Kind::Verb => "verb",
            Kind::Adjective => "adjective",
            Kind::Adverb => "adverb",
            Kind::Conjunction => "conjunction",
        }
    }

    pub(crate) fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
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

/// Resolves once one of `waits` is tagged, or never will be.
pub(crate) async fn any_done(waits: Vec<Waiting>) {
    let mut done: Vec<_> = waits
        .into_iter()
        .map(|waiting| Box::pin(async move { waiting.done.recv().await }))
        .collect();
    std::future::poll_fn(|cx| {
        if done
            .iter_mut()
            .any(|done| done.as_mut().poll(cx).is_ready())
        {
            std::task::Poll::Ready(())
        } else {
            std::task::Poll::Pending
        }
    })
    .await;
}

/// What is known about a paragraph now.
pub(crate) enum Lookup {
    Tagged(Tagged),
    /// Queued: draw it plain, and again when this resolves.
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
        if !waiting.done.is_closed() {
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
    use std::sync::{LazyLock, mpsc};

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

/// The JavaScript runtime with wink loaded, started when first needed.
#[derive(Default)]
struct Tagger {
    engine: Option<Engine>,
    failures: u32,
}

impl Tagger {
    fn tag(&mut self, text: &str) -> Tagged {
        if self.engine.is_none() {
            if self.failures >= MAX_FAILURES {
                return Arc::from([]);
            }
            match Engine::start() {
                Ok(engine) => self.engine = Some(engine),
                Err(error) => {
                    self.failures += 1;
                    tracing::warn!(%error, "word colors: the tagger did not start");
                    return Arc::from([]);
                }
            }
        }
        let tagged = self.engine.as_ref().map(|engine| engine.tag(text));
        match tagged {
            Some(Ok(units)) => spans(text, &units).into(),
            Some(Err(error)) => {
                // What it left behind is unknown: the next text gets a fresh one.
                self.engine = None;
                tracing::warn!(%error, bytes = text.len(), "word colors: a paragraph was not tagged");
                Arc::from([])
            }
            None => Arc::from([]),
        }
    }

    /// Lets the runtime go until there is work again.
    #[cfg(not(test))]
    fn rest(&mut self) {
        self.engine = None;
    }
}

struct Engine {
    tag: rquickjs::Persistent<rquickjs::Function<'static>>,
    context: rquickjs::Context,
    deadline: std::rc::Rc<std::cell::Cell<Instant>>,
    // Last: the runtime outlives what lives in it.
    _runtime: rquickjs::Runtime,
}

impl Engine {
    fn start() -> Result<Self, String> {
        let runtime = rquickjs::Runtime::new().map_err(|error| error.to_string())?;
        runtime.set_memory_limit(MAX_MEMORY);
        runtime.set_max_stack_size(1024 * 1024);
        let deadline = std::rc::Rc::new(std::cell::Cell::new(Instant::now() + MAX_STARTING));
        let stop = deadline.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || Instant::now() > stop.get())));
        let context = rquickjs::Context::full(&runtime).map_err(|error| error.to_string())?;
        let tag = context.with(|ctx| {
            let load = || {
                let (module, loaded) =
                    rquickjs::Module::declare(ctx.clone(), "wink", WINK)?.eval()?;
                loaded.finish::<()>()?;
                let tag: rquickjs::Function = module.get("tag")?;
                Ok(rquickjs::Persistent::save(&ctx, tag))
            };
            caught(&ctx, load())
        })?;
        Ok(Self {
            tag,
            context,
            deadline,
            _runtime: runtime,
        })
    }

    /// `[start, end, kind, ...]` in UTF-16 units.
    fn tag(&self, text: &str) -> Result<Vec<u32>, String> {
        self.deadline.set(Instant::now() + MAX_TAGGING);
        self.context.with(|ctx| {
            let run = || self.tag.clone().restore(&ctx)?.call((text,));
            caught(&ctx, run())
        })
    }
}

/// The exception behind an error, as text.
fn caught<T>(ctx: &rquickjs::Ctx<'_>, result: rquickjs::Result<T>) -> Result<T, String> {
    use rquickjs::CatchResultExt as _;
    result.catch(ctx).map_err(|error| error.to_string())
}

/// `units`, UTF-16 triples from the tagger, as byte ranges of `text`. Triples
/// that are out of order, off the text or of no known kind are dropped.
fn spans(text: &str, units: &[u32]) -> Vec<(Range<usize>, Kind)> {
    let mut chars = text.char_indices().peekable();
    let mut at = 0;
    let mut byte_at = |unit: usize| {
        while at < unit {
            at += chars.next()?.1.len_utf16();
        }
        let byte = chars.peek().map_or(text.len(), |(byte, _)| *byte);
        (at == unit).then_some(byte)
    };
    units
        .as_chunks::<3>()
        .0
        .iter()
        .filter_map(|&[start, end, kind]| {
            let start = byte_at(start as usize)?;
            let end = byte_at(end as usize)?;
            (start < end).then_some((start..end, *Kind::ALL.get(kind as usize)?))
        })
        .collect()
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
            ("fox", Noun),
            ("quietly", Adverb),
            ("jumps", Verb),
            ("and", Conjunction),
            ("is", Verb),
            ("happy", Adjective),
        ];
        let words = words("The quick fox quietly jumps, and it is happy.");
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
    fn odd_triples_are_dropped() {
        // "é" is 2 bytes and 1 unit; "😀" is 4 bytes and 2 units.
        let text = "é😀 ab";
        assert_eq!(
            spans(text, &[0, 1, 0, 4, 6, 4]),
            [(0..2, Kind::Noun), (7..9, Kind::Conjunction)]
        );
        assert_eq!(spans(text, &[0, 2, 0]), [], "ends inside the emoji");
        assert_eq!(spans(text, &[4, 99, 0]), [], "past the end");
        assert_eq!(spans(text, &[4, 6, 9]), [], "no such kind");
        assert_eq!(spans(text, &[4, 4, 0]), [], "empty");
        assert_eq!(spans(text, &[4, 6]), [], "not a triple");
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
        let sha = format!("{:x}", Sha256::digest(WINK.as_bytes()));
        assert!(
            include_str!("SOURCE.md").contains(&sha),
            "wink.js hashes to {sha}"
        );
    }
}
