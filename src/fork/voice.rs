//! FORK(say): the microphone behind the bar you talk to (docs/fork/say-it.md). macOS's own
//! speech recognition turns what is said into words, on this Mac only: a request that can't be
//! answered here is never sent to Apple's servers.
//!
//! `voice.listen {on, ear, words}` turns it on and off (`src/window/fork_say.rs`). While it is on,
//! the `astrolabe-say` mod gets commands of its own: `<ear>:heard:<everything said so far>` and
//! `<ear>:mic:<code>`. `<ear>` is the number the bar made up for this turn, so words from anywhere
//! else are not taken for the person's. Nothing said is written to disk or to the log.
//!
//! Codes: `on`, `end` (the recognizer stopped), `build` (no speech here: not macOS, or an app
//! without the browser feature or the usage text), `denied`, `model` (no on-device recognition),
//! `mic` (no input) and `failed`.

use gpui::App;
use serde_json::Value;

const MOD: &str = "astrolabe-say";

/// What the bar asked for.
#[derive(Debug, PartialEq)]
pub struct Ask {
    pub ear: String,
    /// Names it may hear (agents, projects): they help the recognizer.
    pub words: Vec<String>,
}

/// `voice.listen`'s arguments: `Some(None)` to stop, `None` when they don't make sense.
pub fn asked(args: &Value) -> Option<Option<Ask>> {
    if args.get("on") != Some(&Value::Bool(true)) {
        return (args.get("on") == Some(&Value::Bool(false))).then_some(None);
    }
    let ear = args.get("ear")?.as_str().filter(|e| (8..=64).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_alphanumeric()))?;
    let words = args.get("words").and_then(Value::as_array).into_iter().flatten();
    let words = words.filter_map(Value::as_str).filter(|w| !w.is_empty() && w.chars().count() <= 60).take(100).map(str::to_owned).collect();
    Some(Some(Ask { ear: ear.to_owned(), words }))
}

fn tell(ear: &str, what: &str, text: &str) {
    crate::mods::send_command(MOD, &format!("{ear}:{what}:{text}"));
}

/// Starts listening, ending an earlier turn. Asks for the two permissions the first time.
pub fn listen(ask: Ask, cx: &mut App) {
    stop();
    imp::listen(ask, cx);
}

pub fn stop() {
    imp::stop();
}

#[cfg(not(all(target_os = "macos", feature = "browser-pane")))]
mod imp {
    pub fn listen(ask: super::Ask, _cx: &mut gpui::App) {
        super::tell(&ask.ear, "mic", "build");
    }

    pub fn stop() {}
}

// `block2` comes with the browser feature, which every macOS app people use is built with.
#[cfg(all(target_os = "macos", feature = "browser-pane"))]
mod imp {
    use super::{Ask, tell};
    use crate::fork::guard;
    use block2::{Block, RcBlock};
    use objc2::msg_send;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2_foundation::NSString;
    use std::cell::{Cell, RefCell};
    use std::ptr::{null, null_mut};
    use std::time::Duration;

    /// The usage text macOS shows when it asks. Without it, asking ends the app.
    const USAGE: &str = "NSSpeechRecognitionUsageDescription";
    /// `AVMediaTypeAudio`.
    const AUDIO: &str = "soun";
    /// How long the person has to answer the permission questions, and how often to look.
    const ANSWER: Duration = Duration::from_secs(120);
    const LOOK: Duration = Duration::from_millis(200);
    /// Audio frames a tap hands over at a time: about 50 ms.
    const FRAMES: u32 = 2048;

    struct Ear {
        engine: Retained<AnyObject>,
        request: Retained<AnyObject>,
        task: Retained<AnyObject>,
        // Kept while it works: the task doesn't promise to keep it.
        _recognizer: Retained<AnyObject>,
    }

    thread_local! {
        static EAR: RefCell<Option<Ear>> = const { RefCell::new(None) };
        /// Counts turns: a callback of an earlier one is ignored.
        static TURN: Cell<u64> = const { Cell::new(0) };
    }

    enum Permission {
        Given,
        Asked,
        No(&'static str),
    }

    /// Speech and AVFoundation are loaded the first time someone talks, not at every start.
    fn load() -> bool {
        let Some(bundle) = AnyClass::get(c"NSBundle") else { return false };
        ["Speech", "AVFoundation"].iter().all(|name| {
            let path = NSString::from_str(&format!("/System/Library/Frameworks/{name}.framework"));
            // SAFETY: `+bundleWithPath:` takes a string and returns a bundle or nil.
            let framework: Option<Retained<AnyObject>> = unsafe { msg_send![bundle, bundleWithPath: &*path] };
            // SAFETY: `-load` takes nothing and says whether the code is loaded.
            framework.is_some_and(|f| unsafe { msg_send![&*f, load] })
        })
    }

    fn has_usage_text() -> bool {
        let Some(bundle) = AnyClass::get(c"NSBundle") else { return false };
        let key = NSString::from_str(USAGE);
        // SAFETY: the app's own bundle always exists; the lookup returns an object or nil.
        unsafe {
            let main: Option<Retained<AnyObject>> = msg_send![bundle, mainBundle];
            let Some(main) = main else { return false };
            let text: Option<Retained<AnyObject>> = msg_send![&*main, objectForInfoDictionaryKey: &*key];
            text.is_some()
        }
    }

    /// Speech recognition, then the microphone: 0 not asked yet, 1 and 2 no, 3 yes for the
    /// microphone; 0 not asked, 1 denied, 2 restricted, 3 yes for speech. `ask`: ask now.
    fn permission(ask: bool) -> Permission {
        let (Some(speech), Some(capture)) = (AnyClass::get(c"SFSpeechRecognizer"), AnyClass::get(c"AVCaptureDevice")) else {
            return Permission::No("build");
        };
        // SAFETY: `+authorizationStatus` takes nothing and returns an NSInteger.
        let status: isize = unsafe { msg_send![speech, authorizationStatus] };
        if status == 0 {
            if ask {
                // Runs on a queue of its own, so it does nothing: the answer is read again above.
                let done = RcBlock::new(|_status: isize| {});
                let done: &Block<dyn Fn(isize)> = &done;
                // SAFETY: the usage text was checked first; the block is copied by the framework.
                let () = unsafe { msg_send![speech, requestAuthorization: done] };
            }
            return Permission::Asked;
        }
        if status != 3 {
            return Permission::No("denied");
        }
        let audio = NSString::from_str(AUDIO);
        // SAFETY: takes a media type string and returns an NSInteger.
        let status: isize = unsafe { msg_send![capture, authorizationStatusForMediaType: &*audio] };
        match status {
            3 => Permission::Given,
            0 => {
                if ask {
                    let done = RcBlock::new(|_given: Bool| {});
                    let done: &Block<dyn Fn(Bool)> = &done;
                    // SAFETY: as above, with the microphone's usage text, which every bundle has.
                    let () = unsafe { msg_send![capture, requestAccessForMediaType: &*audio, completionHandler: done] };
                }
                Permission::Asked
            }
            _ => Permission::No("denied"),
        }
    }

    pub fn listen(ask: Ask, cx: &mut gpui::App) {
        let turn = TURN.get();
        if !has_usage_text() || !load() {
            return tell(&ask.ear, "mic", "build");
        }
        match permission(true) {
            Permission::Given => begin(&ask, turn),
            Permission::No(code) => tell(&ask.ear, "mic", code),
            Permission::Asked => cx
                .spawn(async move |cx| {
                    let mut waited = Duration::ZERO;
                    // The first answer brings the second question.
                    let mut asked_microphone = false;
                    loop {
                        cx.background_executor().timer(LOOK).await;
                        waited += LOOK;
                        if TURN.get() != turn {
                            return;
                        }
                        match permission(false) {
                            Permission::Given => return begin(&ask, turn),
                            Permission::No(code) => return tell(&ask.ear, "mic", code),
                            Permission::Asked if waited >= ANSWER => return tell(&ask.ear, "mic", "denied"),
                            Permission::Asked => {
                                if !asked_microphone && speech_allowed() {
                                    asked_microphone = true;
                                    permission(true);
                                }
                            }
                        }
                    }
                })
                .detach(),
        }
    }

    fn speech_allowed() -> bool {
        let Some(speech) = AnyClass::get(c"SFSpeechRecognizer") else { return false };
        // SAFETY: as in `permission`.
        let status: isize = unsafe { msg_send![speech, authorizationStatus] };
        status == 3
    }

    fn begin(ask: &Ask, turn: u64) {
        match open(ask, turn) {
            Ok(ear) => {
                EAR.set(Some(ear));
                tell(&ask.ear, "mic", "on");
            }
            Err(code) => tell(&ask.ear, "mic", code),
        }
    }

    fn new(class: &std::ffi::CStr) -> Option<Retained<AnyObject>> {
        let class = AnyClass::get(class)?;
        // SAFETY: each class here has a plain `+new`, which returns an object or nil.
        unsafe { msg_send![class, new] }
    }

    /// Everything runs on the main thread but the tap, which only hands audio on.
    fn open(ask: &Ask, turn: u64) -> Result<Ear, &'static str> {
        let recognizer = new(c"SFSpeechRecognizer").ok_or("model")?;
        // SAFETY: read-only BOOL properties.
        let (here, ready): (bool, bool) = unsafe { (msg_send![&*recognizer, supportsOnDeviceRecognition], msg_send![&*recognizer, isAvailable]) };
        if !here || !ready {
            return Err("model");
        }
        let request = new(c"SFSpeechAudioBufferRecognitionRequest").ok_or("failed")?;
        let names = new(c"NSMutableArray").ok_or("failed")?;
        // SAFETY: setters of the request, each with the type its property has; the array holds strings.
        unsafe {
            let () = msg_send![&*request, setRequiresOnDeviceRecognition: true];
            let () = msg_send![&*request, setShouldReportPartialResults: true];
            for word in &ask.words {
                let () = msg_send![&*names, addObject: &*NSString::from_str(word)];
            }
            let () = msg_send![&*request, setContextualStrings: &*names];
        }
        let engine = new(c"AVAudioEngine").ok_or("failed")?;
        // SAFETY: the engine makes its input node on first use and owns it.
        let input: Option<Retained<AnyObject>> = unsafe { msg_send![&*engine, inputNode] };
        let input = input.ok_or("mic")?;
        // SAFETY: bus 0 is the input node's one output.
        let format: Option<Retained<AnyObject>> = unsafe { msg_send![&*input, outputFormatForBus: 0usize] };
        let format = format.ok_or("mic")?;
        // With no input device these are zero, and a tap on it would raise.
        // SAFETY: read-only properties: a double and an unsigned 32-bit count.
        let (rate, channels): (f64, u32) = unsafe { (msg_send![&*format, sampleRate], msg_send![&*format, channelCount]) };
        if rate <= 0.0 || channels == 0 {
            return Err("mic");
        }
        let to = request.clone();
        let tap = RcBlock::new(move |buffer: *mut AnyObject, _when: *mut AnyObject| {
            // SAFETY: the engine hands a live buffer for the length of this call, on its audio
            // thread; the request takes buffers from any thread.
            let () = unsafe { msg_send![&*to, appendAudioPCMBuffer: buffer] };
        });
        let tap: &Block<dyn Fn(*mut AnyObject, *mut AnyObject)> = &tap;
        let mut error: *mut AnyObject = null_mut();
        // SAFETY: a new engine has no tap yet; a nil format takes the bus's own; the block is copied.
        let started: bool = unsafe {
            let () = msg_send![&*input, installTapOnBus: 0usize, bufferSize: FRAMES, format: null::<AnyObject>(), block: tap];
            let () = msg_send![&*engine, prepare];
            msg_send![&*engine, startAndReturnError: &mut error]
        };
        if !started {
            // SAFETY: the tap was put on above.
            let () = unsafe { msg_send![&*input, removeTapOnBus: 0usize] };
            return Err("mic");
        }
        let ear = ask.ear.clone();
        // The recognizer calls this on its `queue`, which is the main one unless it is set.
        let heard = RcBlock::new(move |result: *mut AnyObject, error: *mut AnyObject| {
            guard::quiet("speech heard", || {
                if TURN.get() != turn {
                    return;
                }
                // SAFETY: a live result or nil; its best transcription is never nil.
                let text: Option<String> = (!result.is_null()).then(|| unsafe {
                    let best: *mut AnyObject = msg_send![result, bestTranscription];
                    let text: Option<Retained<NSString>> = msg_send![best, formattedString];
                    text.map(|t| t.to_string()).unwrap_or_default()
                });
                if let Some(text) = text.filter(|t| !t.is_empty()) {
                    tell(&ear, "heard", &text);
                }
                // SAFETY: a live result, checked just before.
                let last = !result.is_null() && unsafe { msg_send![result, isFinal] };
                if last || !error.is_null() {
                    tell(&ear, "mic", "end");
                }
            });
        });
        let heard: &Block<dyn Fn(*mut AnyObject, *mut AnyObject)> = &heard;
        // SAFETY: a live recognizer and request; the block is copied.
        let task: Option<Retained<AnyObject>> = unsafe { msg_send![&*recognizer, recognitionTaskWithRequest: &*request, resultHandler: heard] };
        match task {
            Some(task) => Ok(Ear { engine, request, task, _recognizer: recognizer }),
            None => {
                close(&engine, &request);
                Err("failed")
            }
        }
    }

    fn close(engine: &AnyObject, request: &AnyObject) {
        // SAFETY: a started engine with one tap on its input; ending the audio twice is allowed.
        unsafe {
            let input: Option<Retained<AnyObject>> = msg_send![engine, inputNode];
            if let Some(input) = input {
                let () = msg_send![&*input, removeTapOnBus: 0usize];
            }
            let () = msg_send![engine, stop];
            let () = msg_send![request, endAudio];
        }
    }

    pub fn stop() {
        TURN.set(TURN.get() + 1);
        if let Some(ear) = EAR.take() {
            close(&ear.engine, &ear.request);
            // SAFETY: a live task; its handler may run once more and is ignored.
            let () = unsafe { msg_send![&*ear.task, cancel] };
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use objc2::runtime::Sel;
        use objc2::sel;

        type Audio<'a> = &'a Block<dyn Fn(*mut AnyObject, *mut AnyObject)>;

        /// No test machine has a microphone or anyone to allow it, so this checks what can be
        /// checked: every method called above is there and takes and returns these types.
        #[test]
        fn macos_has_every_method_as_it_is_called() {
            assert!(load(), "Speech and AVFoundation load");
            let class = |name: &std::ffi::CStr| AnyClass::get(name).unwrap_or_else(|| panic!("no class {name:?}"));
            let (speech, capture) = (class(c"SFSpeechRecognizer"), class(c"AVCaptureDevice"));
            speech.metaclass().verify_sel::<(), isize>(sel!(authorizationStatus)).unwrap();
            speech.metaclass().verify_sel::<(&Block<dyn Fn(isize)>,), ()>(sel!(requestAuthorization:)).unwrap();
            capture.metaclass().verify_sel::<(&AnyObject,), isize>(sel!(authorizationStatusForMediaType:)).unwrap();
            capture.metaclass().verify_sel::<(&AnyObject, &Block<dyn Fn(Bool)>), ()>(sel!(requestAccessForMediaType:completionHandler:)).unwrap();
            let flags: [(&AnyClass, Sel); 3] = [(speech, sel!(supportsOnDeviceRecognition)), (speech, sel!(isAvailable)), (class(c"SFSpeechRecognitionResult"), sel!(isFinal))];
            for (class, flag) in flags {
                class.verify_sel::<(), Bool>(flag).unwrap();
            }
            speech.verify_sel::<(&AnyObject, Audio), *mut AnyObject>(sel!(recognitionTaskWithRequest:resultHandler:)).unwrap();
            let request = class(c"SFSpeechAudioBufferRecognitionRequest");
            request.verify_sel::<(Bool,), ()>(sel!(setRequiresOnDeviceRecognition:)).unwrap();
            request.verify_sel::<(Bool,), ()>(sel!(setShouldReportPartialResults:)).unwrap();
            request.verify_sel::<(&AnyObject,), ()>(sel!(setContextualStrings:)).unwrap();
            request.verify_sel::<(&AnyObject,), ()>(sel!(appendAudioPCMBuffer:)).unwrap();
            request.verify_sel::<(), ()>(sel!(endAudio)).unwrap();
            class(c"SFSpeechRecognitionTask").verify_sel::<(), ()>(sel!(cancel)).unwrap();
            class(c"SFSpeechRecognitionResult").verify_sel::<(), *mut AnyObject>(sel!(bestTranscription)).unwrap();
            class(c"SFTranscription").verify_sel::<(), *mut AnyObject>(sel!(formattedString)).unwrap();
            let (engine, node, format) = (class(c"AVAudioEngine"), class(c"AVAudioNode"), class(c"AVAudioFormat"));
            engine.verify_sel::<(), *mut AnyObject>(sel!(inputNode)).unwrap();
            engine.verify_sel::<(), ()>(sel!(prepare)).unwrap();
            engine.verify_sel::<(&mut *mut AnyObject,), Bool>(sel!(startAndReturnError:)).unwrap();
            engine.verify_sel::<(), ()>(sel!(stop)).unwrap();
            node.verify_sel::<(usize,), *mut AnyObject>(sel!(outputFormatForBus:)).unwrap();
            node.verify_sel::<(usize, u32, *const AnyObject, Audio), ()>(sel!(installTapOnBus:bufferSize:format:block:)).unwrap();
            node.verify_sel::<(usize,), ()>(sel!(removeTapOnBus:)).unwrap();
            format.verify_sel::<(), f64>(sel!(sampleRate)).unwrap();
            format.verify_sel::<(), u32>(sel!(channelCount)).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Ask, asked};
    use serde_json::json;

    #[test]
    fn only_a_real_ask_turns_it_on() {
        let ear = "k3j9x0q2ab";
        assert_eq!(asked(&json!({ "on": false })), Some(None));
        assert_eq!(asked(&json!({ "on": true, "ear": ear, "words": ["login fix", 4, "", "web"] })), Some(Some(Ask { ear: ear.into(), words: vec!["login fix".into(), "web".into()] })));
        for bad in [json!({}), json!({ "on": "true", "ear": ear }), json!({ "on": true }), json!({ "on": true, "ear": "short" }), json!({ "on": true, "ear": "has:colons:in:it" })] {
            assert_eq!(asked(&bad), None, "{bad}");
        }
    }

    /// A Mac's test run has no app bundle and so no usage text: it must never ask macOS.
    #[test]
    fn stopping_with_nothing_on_is_fine() {
        super::stop();
        super::stop();
    }
}
