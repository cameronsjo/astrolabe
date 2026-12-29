//! FORK(web-links): web links macOS hands the app. The everyday build's
//! `Info.plist` names http and https (`fork-mac-build.yml`), so a person can
//! pick Astrolabe as the Mac's web browser, or open one link with it.
//!
//! A link always opens as a tab here (`browser.open`), never by the link rules
//! (`browser.open_link`): a rule that says "the default web browser" would hand
//! it back to macOS, and so to this app, for ever.

use std::sync::LazyLock;

use async_channel::{Receiver, Sender};

/// Links kept until the window opens them. Any app can send some, so more than this are dropped.
const MOST: usize = 20;
/// A longer address is no link a person followed.
const LONGEST: usize = 64 * 1024;

static LINKS: LazyLock<(Sender<String>, Receiver<String>)> = LazyLock::new(|| async_channel::bounded(MOST));

/// `app`, taking the links macOS sends. Before `run`: a link that starts the app comes before its window.
pub fn listening(app: gpui::Application) -> gpui::Application {
    #[cfg(all(target_os = "macos", feature = "browser-pane"))]
    app.on_open_urls(|urls| keep(&LINKS.0, urls));
    app
}

/// The links, oldest first, for the window (`AppWindow::fork_open_web_links`).
pub fn arrivals() -> Receiver<String> {
    LINKS.1.clone()
}

/// Sends `url` as if macOS had.
#[cfg(test)]
pub fn send(url: &str) {
    LINKS.0.try_send(url.to_owned()).unwrap();
}

/// Keeps the web links among `urls`. The log never holds an address.
#[cfg_attr(not(all(target_os = "macos", feature = "browser-pane")), allow(dead_code))]
fn keep(to: &Sender<String>, urls: Vec<String>) {
    let all = urls.len();
    let kept = urls.into_iter().filter(|url| is_web(url) && url.len() <= LONGEST).filter(|url| to.try_send(url.clone()).is_ok()).count();
    if kept < all {
        tracing::warn!("web links: {} of {all} from macOS not opened (not a web address, or too many at once)", all - kept);
    }
}

/// Whether `url` is an http(s) address with something after `://`.
pub fn is_web(url: &str) -> bool {
    url.split_once("://").is_some_and(|(scheme, rest)| !rest.is_empty() && (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(most: usize, urls: &[&str]) -> Vec<String> {
        let (to, from) = async_channel::bounded(most);
        keep(&to, urls.iter().map(|u| (*u).to_owned()).collect());
        std::iter::from_fn(|| from.try_recv().ok()).collect()
    }

    #[test]
    fn only_web_addresses_are_kept_in_order() {
        let urls = ["https://a.test/x?y=1#z", "file:///etc/hosts", "javascript:alert(1)", "HTTP://b.test", "https://", "a.test"];
        assert_eq!(kept(9, &urls), ["https://a.test/x?y=1#z", "HTTP://b.test"]);
        assert!(kept(9, &[&format!("https://a.test/{}", "x".repeat(LONGEST))]).is_empty());
    }

    #[test]
    fn a_flood_keeps_the_first_ones() {
        assert_eq!(kept(2, &["https://a.test", "https://b.test", "https://c.test"]), ["https://a.test", "https://b.test"]);
    }
}
