//! FORK(browser): a browser pane's whole address, painted by the window into
//! the header bar's `nativeView("address", id)` slot (Linear CAM-2531).
//!
//! `AppWindow::fork_header_address` reads `Browsers::page_url`, asks
//! [`painted_text`] what to show, and paints it after the bar's mod. A mod gets
//! the text in one case: the bar's own mod asks for it ([`for_bar`], `herdr`'s
//! `browserAddress`) when the person opens the address box, to edit or copy it. A `herdr-app shot` is a window image any control
//! client can ask for, so while one is taken [`painted_text`] gives the host
//! only (`public_url`), and [`save_shot`] writes no file unless every address
//! on screen was painted again under that rule.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

thread_local! {
    /// Set while a shot renders: addresses paint as scheme and host.
    static FOR_SHOT: Cell<bool> = const { Cell::new(false) };
    /// Browsers whose address was painted since the last frame ended.
    static PAINTING: RefCell<BTreeSet<String>> = RefCell::default();
    /// Browsers whose address the last finished frame painted: what is on screen.
    static SHOWN: RefCell<BTreeSet<String>> = RefCell::default();
    /// Browsers whose address was painted while [`FOR_SHOT`] was set.
    static FOR_SHOT_PAINTED: RefCell<BTreeSet<String>> = RefCell::default();
    /// The url each browser's header last drew, if a box can hold it.
    static IN_HEADER: RefCell<BTreeMap<String, String>> = RefCell::default();
    /// Browsers whose address box may hold the whole address: the bar was given
    /// it and the painted address isn't back yet.
    static IN_BOX: RefCell<BTreeSet<String>> = RefCell::default();
}

/// The mod that draws the address box.
const BAR_MOD: &str = "sheet-pane";

/// The longest address the box gets, in bytes: a `data:` page's can be megabytes.
const BOX_MAX: usize = 16 * 1024;

/// `browser`'s header draws `url` this frame: what [`for_bar`] answers with.
pub fn in_header(browser: &str, url: &str) {
    IN_HEADER.with_borrow_mut(|m| {
        if url.len() > BOX_MAX {
            m.remove(browser);
        } else if m.get(browser).is_none_or(|had| had != url) {
            m.insert(browser.to_owned(), url.to_owned());
        }
    });
}

/// `browser` closed: nothing of its address stays here.
pub fn forget(browser: &str) {
    IN_HEADER.with_borrow_mut(|m| m.remove(browser));
    IN_BOX.with_borrow_mut(|b| b.remove(browser));
}

/// `herdr`'s `browserAddress(browser)`: the whole address, as the header paints
/// it, for the bar's mod to put in the box the person opened. None for any other
/// mod, a browser no header shows, an address too long for a box, or one that is
/// painted with escapes (Enter would open the escaped spelling); the bar then falls back to the host `browsers()` gives.
pub fn for_bar(caller: &str, browser: &str) -> Option<String> {
    if caller != BAR_MOD {
        return None;
    }
    let text = IN_HEADER.with_borrow(|m| m.get(browser).map(|url| without_userinfo(url)))?;
    if super::log_escaped(&text) != text {
        return None;
    }
    IN_BOX.with_borrow_mut(|b| b.insert(browser.to_owned()));
    Some(text)
}

/// The painted address is back in place of the box.
pub fn box_closed(browser: &str) {
    IN_BOX.with_borrow_mut(|b| b.remove(browser));
}

/// Whether a shot being taken must cover a header that has a box in place of its
/// painted address: some box may show a whole address, which a shot never does.
/// Not by browser: for a moment after a page switch the box still holds the last
/// page's.
pub fn cover_box() -> bool {
    FOR_SHOT.get() && IN_BOX.with_borrow(|b| !b.is_empty())
}

/// What a page's address looks like in the header: the whole url, with
/// userinfo removed (browsers hide it too) and control, line-separator,
/// bidi and invisible format characters escaped (`log_escaped`: `log_safe`'s
/// rule, uncut).
pub fn address_text(url: &str) -> String {
    super::log_escaped(&without_userinfo(url))
}

/// `url` without a `user:pass@` before its host.
fn without_userinfo(url: &str) -> String {
    let Some((scheme, host)) = super::url_authority(url) else { return url.to_owned() };
    let Some(after) = url.get(scheme.len()..).and_then(|r| r.strip_prefix("://")) else { return url.to_owned() };
    // `host` is a slice of `after`, so its offset finds it; a text search could
    // match inside userinfo that repeats the host (`http://x:y@x/`).
    let at = (host.as_ptr() as usize).wrapping_sub(after.as_ptr() as usize);
    match after.get(..at) {
        Some(userinfo) if userinfo.ends_with('@') => format!("{scheme}://{}", &after[at..]),
        _ => url.to_owned(),
    }
}

/// The accessibility label of the header's address slot (CAM-2562): the
/// host alone, lowercased, as written (an IDN shows as the url carries it),
/// with no userinfo, port, path, query or fragment, so an Accessibility
/// client (VoiceOver and any other reader of the tree) never gets the whole
/// address the screen shows. A url that is not `http`/`https` with a host
/// gets its scheme's name (`about`, `file`, `data`, ...), never the rest; a
/// url with no scheme gets `address`.
pub fn a11y_host_label(url: &str) -> String {
    let Some(scheme) = url.split_once(':').map(|(s, _)| s).filter(|s| {
        let mut chars = s.chars();
        chars.next().is_some_and(|c| c.is_ascii_alphabetic()) && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
    }) else {
        return "address".to_owned();
    };
    let scheme = scheme.to_ascii_lowercase();
    let host = match super::url_authority(url) {
        Some((_, authority)) if scheme == "http" || scheme == "https" => {
            // An IPv6 literal keeps its brackets; a port after either goes.
            match authority.strip_prefix('[') {
                Some(v6) => v6.split_once(']').map(|(ip, _)| format!("[{ip}]")).unwrap_or_default(),
                None => authority.split(':').next().unwrap_or_default().to_owned(),
            }
        }
        _ => String::new(),
    };
    if host.is_empty() { super::log_escaped(&scheme) } else { super::log_escaped(&host.to_lowercase()) }
}

/// The text the header paints for `url` now: the host while a shot renders,
/// else [`address_text`]. The paint closure calls only this.
pub fn painted_text(url: &str) -> String {
    if FOR_SHOT.get() { super::public_url(url) } else { address_text(url) }
}

/// The header painted `browser`'s address this frame.
pub fn painted(browser: &str) {
    PAINTING.with_borrow_mut(|p| p.insert(browser.to_owned()));
    if FOR_SHOT.get() {
        FOR_SHOT_PAINTED.with_borrow_mut(|p| p.insert(browser.to_owned()));
    }
}

/// After a frame: what it painted is what is on screen.
#[cfg_attr(not(all(target_os = "macos", feature = "browser-pane")), allow(dead_code))] // called from native.rs; a build without pages paints no address
pub fn end_frame() {
    let painted = PAINTING.with_borrow_mut(std::mem::take);
    SHOWN.with_borrow_mut(|s| *s = painted);
}

/// Sets [`FOR_SHOT`] for its life, and clears it on drop, errors and panics
/// included.
struct ForShot;

impl ForShot {
    fn set() -> Self {
        FOR_SHOT_PAINTED.with_borrow_mut(BTreeSet::clear);
        FOR_SHOT.set(true);
        ForShot
    }
}

impl Drop for ForShot {
    fn drop(&mut self) {
        FOR_SHOT.set(false);
    }
}

/// Whether a shot may be written: every address on screen before it
/// (`shown`) was painted again for it (`repainted`).
fn shot_allowed(shown: &BTreeSet<String>, repainted: &BTreeSet<String>) -> Result<(), &'static str> {
    if shown.is_subset(repainted) { Ok(()) } else { Err("the page address was not redrawn for the shot; no screenshot was written") }
}

/// One step of a shot: draw the window, or capture and write it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Render,
    Write,
}

/// A shot under [`FOR_SHOT`]: `step(Render)` draws the window, then every
/// address that was on screen must have painted again (as its host), and
/// only then `step(Write)` captures and writes the file, still under the
/// flag, so a refused shot writes nothing and a written one shows hosts.
fn shot_with(mut step: impl FnMut(Step) -> anyhow::Result<()>) -> anyhow::Result<()> {
    let _flag = ForShot::set();
    let shown = SHOWN.with_borrow(Clone::clone);
    step(Step::Render)?;
    let repainted = FOR_SHOT_PAINTED.with_borrow(Clone::clone);
    shot_allowed(&shown, &repainted).map_err(anyhow::Error::msg)?;
    step(Step::Write)
}

/// `herdr-app shot`: the window image with every browser address painted as
/// its host (Q1: a shot goes to any control client). The whole window is
/// marked dirty and drawn under the flag; if an address on screen was not
/// repainted, no file is written. Otherwise `control::save_shot` captures and
/// writes it while the flag is still set: it draws again only if something
/// is dirty, and any such draw paints hosts too. Then the window repaints
/// the whole addresses.
// debt: the live window shows host-only addresses for the capture's frames; upgrade when gpui-pre can render a frame for capture only.
pub fn save_shot<C: gpui::AppContext>(window: gpui::AnyWindowHandle, cx: &mut C, path: &std::path::Path) -> anyhow::Result<()> {
    window.update(cx, |_, window, _| window.refresh())?;
    let result = shot_with(|step| match step {
        Step::Render => window.render_current_to_image(cx).map(drop),
        Step::Write => crate::control::save_shot(window, cx, path),
    });
    let _ = window.update(cx, |_, window, _| window.refresh());
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reset() {
        IN_HEADER.with_borrow_mut(BTreeMap::clear);
        IN_BOX.with_borrow_mut(BTreeSet::clear);
        PAINTING.with_borrow_mut(BTreeSet::clear);
        SHOWN.with_borrow_mut(BTreeSet::clear);
        FOR_SHOT_PAINTED.with_borrow_mut(BTreeSet::clear);
        FOR_SHOT.set(false);
    }

    /// A shot whose render paints `ids` and whose write creates `path`.
    fn shot(ids: &[&str], path: &std::path::Path) -> anyhow::Result<()> {
        shot_with(|step| {
            match step {
                Step::Render => ids.iter().for_each(|id| painted(id)),
                Step::Write => std::fs::write(path, b"png")?,
            }
            Ok(())
        })
    }

    fn shot_path(name: &str) -> std::path::PathBuf {
        let dir = crate::test_tmp().join(format!("herdr-address-shot-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("shot.png")
    }

    #[test]
    fn address_text_is_the_whole_url_escaped_without_userinfo() {
        let url = "https://a.test/dl/MADEUPPATHTOKEN0001?code=MADEUPQUERYVALUE01#frag";
        assert_eq!(address_text(url), url, "the whole address");
        assert_eq!(address_text("https://me:MADEUPPASS@a.test/x?y=1"), "https://a.test/x?y=1");
        assert_eq!(address_text("http://me@127.0.0.1:8765/x"), "http://127.0.0.1:8765/x");
        // Userinfo that repeats the host's text still goes.
        assert_eq!(address_text("http://x:y@x/"), "http://x/");
        assert_eq!(address_text("https://a.test@a.test/p"), "https://a.test/p");
        assert_eq!(address_text("http://localhost:pw@localhost/"), "http://localhost/");
        // An `@` in the path is not userinfo.
        assert_eq!(address_text("https://a.test/p@q"), "https://a.test/p@q");
        // A forged line, a bidi flip and an invisible character are shown escaped.
        let escaped = address_text("https://a.test/a\nb\u{202e}c\u{200b}d");
        assert!(!escaped.contains('\n') && !escaped.contains('\u{202e}') && !escaped.contains('\u{200b}'), "{escaped}");
        assert!(escaped.starts_with("https://a.test/a"), "{escaped}");
        // Not cut, as a log line would be.
        let long = format!("https://a.test/{}", "x".repeat(400));
        assert_eq!(address_text(&long), long);
        assert_eq!(address_text("about:blank"), "about:blank");
    }

    #[test]
    fn a_shot_paints_the_host() {
        reset();
        let url = "https://a.test/dl/MADEUPPATHTOKEN0001?code=MADEUPQUERYVALUE01";
        assert_eq!(painted_text(url), url);
        let flag = ForShot::set();
        assert_eq!(painted_text(url), "https://a.test");
        drop(flag);
        assert_eq!(painted_text(url), url, "the whole address again after the shot");
    }

    #[test]
    fn the_shot_flag_clears_on_error() {
        reset();
        let path = shot_path("error");
        let r = shot_with(|step| if step == Step::Render { anyhow::bail!("no window frame has been rendered yet") } else { std::fs::write(&path, b"png").map_err(Into::into) });
        assert!(r.is_err());
        assert!(!FOR_SHOT.get(), "the flag outlived a failed render");
        assert!(!path.exists());
        let r = std::panic::catch_unwind(|| shot_with(|_| panic!("render panicked")));
        assert!(r.is_err());
        assert!(!FOR_SHOT.get(), "the flag outlived a panic");
    }

    /// CAM-2562: the address slot's accessibility label is the host only.
    #[test]
    fn a11y_label_is_the_host_only() {
        assert_eq!(a11y_host_label("https://example.test/a/b?q=1#f"), "example.test");
        assert_eq!(a11y_host_label("HTTPS://Example.TEST/X"), "example.test");
        assert_eq!(a11y_host_label("http://me:MADEUPPASS@a.test:8443/x"), "a.test");
        assert_eq!(a11y_host_label("http://127.0.0.1:8765/x.html"), "127.0.0.1");
        assert_eq!(a11y_host_label("http://[::1]:8080/MADEUPPATHTOKEN0001"), "[::1]");
        assert_eq!(a11y_host_label("https://xn--bcher-kva.test/p"), "xn--bcher-kva.test");
        assert_eq!(a11y_host_label("https://Bücher.test/p"), "bücher.test");
        // Not http(s): the scheme's name, never what follows.
        assert_eq!(a11y_host_label("about:blank"), "about");
        assert_eq!(a11y_host_label("file:///Users/me/MADEUPPATHTOKEN0001.html"), "file");
        assert_eq!(a11y_host_label("data:text/plain,MADEUPPATHTOKEN0001"), "data");
        assert_eq!(a11y_host_label("blob:https://a.test/MADEUP"), "blob");
        assert_eq!(a11y_host_label("ftp://me:pw@a.test:21/x"), "ftp");
        assert_eq!(a11y_host_label("http:///MADEUPPATHTOKEN0001"), "http");
        assert_eq!(a11y_host_label("a.test/MADEUPPATHTOKEN0001"), "address");
        assert_eq!(a11y_host_label(""), "address");
    }

    /// CAM-2562: whatever the url, the label carries no path, query,
    /// fragment, userinfo or port.
    #[test]
    fn a11y_label_never_carries_more_than_the_host() {
        let urls = [
            "https://MADEUPUSER:MADEUPPASS@a.test:4433/MADEUPPATH?MADEUPQUERY=1#MADEUPFRAG",
            "http://MADEUPUSER@a.test/MADEUPPATH",
            "https://a.test/MADEUPPATH@b.test?MADEUPQUERY#MADEUPFRAG",
            "https://a.test?MADEUPQUERY=x",
            "https://a.test#MADEUPFRAG",
            r"https://a.test\MADEUPPATH@b.test",
            "https://b.test#@MADEUPFRAG.test",
            "http://[::1]:4433/MADEUPPATH?MADEUPQUERY",
            "http://MADEUPUSER:MADEUPPASS@[::1]:4433/",
            "file:///MADEUPPATH?MADEUPQUERY#MADEUPFRAG",
            "data:text/html,MADEUPPATH?MADEUPQUERY#MADEUPFRAG",
            "about:blank?MADEUPQUERY#MADEUPFRAG",
            "javascript:MADEUPPATH",
            "mailto:MADEUPUSER@a.test?MADEUPQUERY",
        ];
        for url in urls {
            let label = a11y_host_label(url);
            for secret in ["MADEUP", "4433", "/", "?", "#", "@", "\\"] {
                assert!(!label.contains(secret), "{url} -> {label} carries {secret}");
            }
            assert!(!label.trim_end_matches(']').contains("]:"), "{url} -> {label} carries a port");
        }
    }

    #[test]
    fn the_box_gets_the_whole_address_and_no_other_mod_does() {
        reset();
        let url = "https://me:secret@site.test/settings/new?scopes=repo#top";
        assert_eq!(for_bar("sheet-pane", "b1"), None, "no header shows it");
        in_header("b1", url);
        assert_eq!(for_bar("sheet-pane", "b1").as_deref(), Some("https://site.test/settings/new?scopes=repo#top"), "whole, without the password");
        for other in ["frame-palette", "browser-prototype", "astrolabe-agents", ""] {
            assert_eq!(for_bar(other, "b1"), None, "{other}");
        }
        // The page moved on: the next opening gets the new one.
        in_header("b1", "https://site.test/next");
        assert_eq!(for_bar("sheet-pane", "b1").as_deref(), Some("https://site.test/next"));
        in_header("b1", &format!("data:text/html,{}", "x".repeat(BOX_MAX)));
        assert_eq!(for_bar("sheet-pane", "b1"), None, "too long for a box");
        in_header("b1", "https://site.test/\u{202e}x");
        assert_eq!(for_bar("sheet-pane", "b1"), None, "painted with escapes");
        forget("b1");
        assert_eq!(for_bar("sheet-pane", "b1"), None);
    }

    #[test]
    fn a_shot_covers_an_open_box() {
        reset();
        in_header("b1", "https://site.test/x?token=1");
        for_bar("sheet-pane", "b1");
        assert!(!cover_box(), "the person sees their own box");
        let flag = ForShot::set();
        assert!(cover_box());
        box_closed("b1");
        assert!(!cover_box(), "the painted address is back, as its host");
        drop(flag);
    }

    /// T0 correction 3: every address on screen must repaint for the shot.
    #[test]
    fn a_shot_needs_every_address_spot_repainted() {
        reset();
        let set = |ids: &[&str]| ids.iter().map(|s| (*s).to_owned()).collect::<BTreeSet<_>>();
        assert!(shot_allowed(&set(&[]), &set(&[])).is_ok());
        assert!(shot_allowed(&set(&["b1", "b2"]), &set(&["b1", "b2"])).is_ok());
        assert!(shot_allowed(&set(&["b1", "b2"]), &set(&["b1"])).is_err(), "one of two repainted");
        assert!(shot_allowed(&set(&["b1"]), &set(&[])).is_err());
        // Through the frame bookkeeping: b1 and b2 on screen, the shot's render repaints only b1.
        painted("b1");
        painted("b2");
        end_frame();
        let path = shot_path("one-of-two");
        let r = shot(&["b1"], &path);
        assert!(r.is_err(), "a shot with b2 unrepainted was written");
        let r = shot(&["b1", "b2"], &path);
        assert!(r.is_ok(), "{r:?}");
        assert!(path.exists());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// The check runs before anything is written: a refused shot leaves no
    /// file, temporary or final.
    #[test]
    fn a_refused_shot_writes_no_file() {
        reset();
        painted("b1");
        end_frame();
        let path = shot_path("refused");
        let r = shot(&[], &path);
        assert!(r.is_err());
        let left: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().flatten().map(|e| e.file_name()).collect();
        assert!(left.is_empty(), "a refused shot left {left:?}");
        // The write runs under the flag: a frame it draws paints hosts.
        let r = shot_with(|step| {
            if step == Step::Write {
                assert!(FOR_SHOT.get(), "the write ran without the flag");
            }
            painted("b1");
            Ok(())
        });
        assert!(r.is_ok(), "{r:?}");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    /// Named in the plan: the header not redrawn under the flag refuses the shot.
    #[test]
    fn save_shot_refuses_when_the_header_was_not_redrawn() {
        reset();
        painted("b1");
        end_frame();
        // Painted again, but before the flag was set: it doesn't count.
        painted("b1");
        let path = shot_path("not-redrawn");
        assert!(shot(&[], &path).is_err());
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
