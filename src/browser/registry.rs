//! Which browsers the window has open, and what each one shows: pure data,
//! no CEF, so the bookkeeping is testable without a window.
//!
//! The layout is the source of truth: a browser block (a pane in a tab, or a
//! block in the shown layout) says a browser with that id should be open at
//! its saved url. `reconcile` compares the blocks with what is open and says
//! what to open and what to close.

// Default builds compile these rules only for their tests; the browser feature uses them.
#![cfg_attr(not(all(target_os = "macos", feature = "browser-pane")), allow(dead_code))]

use super::block::{self, BrowserBlock};
use super::pages::{Pages, is_agent};
use crate::layout::Node;
use crate::model::Model;
use serde_json::{Value, json};

/// A browser block somewhere in the window's world.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub browser: String,
    /// Where it was last (the layout's copy): a browser that isn't open opens here.
    pub url: String,
    /// The layout node showing it (its pane id, for a pane).
    pub node: String,
    /// The space and pane, for a browser in a tab; None for a layout block.
    pub space: Option<String>,
    pub pane: Option<String>,
    /// Opened with `profile: "agent"` (a separate Chromium profile).
    pub agent_profile: bool,
    /// The person's named profile it opens in (`profiles::store_id`); None: Personal.
    pub named: Option<String>,
    /// Asked for `chrome: "none"` and `block::is_chromeless_honored` let it
    /// through (chromeless only while on a trusted loopback Astrolabe URL).
    /// False for every block today (CAM-2564).
    pub chromeless: bool,
    /// The page its block has on screen; false for the other pages of a block
    /// with several (`super::pages`).
    pub shown: bool,
}

/// What the page in an open browser says about itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub url: String,
    pub title: String,
    pub loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    /// Its zoom in percent (Chromium keeps one per site in the profile).
    pub zoom: f64,
    /// The viewport `browser.viewport` set on this page; None: it fills its pane.
    pub viewport: Option<super::emulate::Viewport>,
    /// FORK(browser-tabs): a link opened it and nothing has come from its address
    /// yet: what is there now, the page with the link can have written.
    pub unseen: bool,
}

impl Default for Page {
    fn default() -> Self {
        Page { url: String::new(), title: String::new(), loading: false, can_go_back: false, can_go_forward: false, zoom: 100.0, viewport: None, unseen: false }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub browser: String,
    pub page: Page,
    /// The node that shows it. Another block with the same id shows a placeholder.
    pub node: String,
    pub space: Option<String>,
    pub pane: Option<String>,
    /// Off until the person turns it on; never saved.
    pub agent_access: bool,
    pub agent_profile: bool,
    /// Its named profile, fixed when it opened; None: Personal, or the agent profile.
    pub named: Option<String>,
    /// No block shows it, but it stays open for Undo (`hold`).
    pub held: bool,
    /// Requested `chrome: "none"` when opened and honored
    /// (`block::is_chromeless_honored`); effective only while `page.url`
    /// is a trusted loopback Astrolabe URL (`effective_chromeless`).
    pub chromeless: bool,
    /// The terminal that last attached an agent, as it claimed (`HC_TERMINAL_ID`).
    pub last_agent: Option<String>,
    /// When the page last took the keyboard, ms since the epoch (0: never).
    pub focused_at: u64,
    /// The url before the last move (empty: none): an engine can report the
    /// old page's title with the new url, so `json` cuts both (`public_title_after`).
    pub prev_url: String,
    /// `Block::shown`.
    pub shown: bool,
    /// Why the page didn't load, in words for the person (`why_failed`);
    /// `page.url` is then the address that failed. A new load clears it.
    pub failed: Option<&'static str>,
}

/// `why_failed` for the load of `url`: on this computer, nothing answering
/// means that the server isn't running.
#[cfg_attr(not(all(target_os = "macos", feature = "browser-pane")), allow(dead_code))]
pub fn why_failed_at(url: &str, domain: &str, code: isize) -> &'static str {
    let host = super::url_authority(url).map(|(_, h)| h.to_ascii_lowercase()).unwrap_or_default();
    let name = if host.starts_with('[') { host.split_inclusive(']').next() } else { host.split(':').next() }.unwrap_or_default();
    let here = name == "localhost" || name.ends_with(".localhost") || name == "[::1]" || name.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| ip.is_loopback());
    if here && (domain, code) == ("NSURLErrorDomain", -1004) { "Nothing is running at this address." } else { why_failed(domain, code) }
}

/// What a toast says of a failed load, where the page can't: the site, never
/// the path or query, and why.
#[cfg_attr(not(all(target_os = "macos", feature = "browser-pane")), allow(dead_code))]
pub fn failed_notice(url: Option<&str>, domain: &str, code: isize) -> String {
    let why = url.map_or_else(|| why_failed(domain, code), |u| why_failed_at(u, domain, code));
    match url.map(super::public_url).filter(|u| !u.is_empty()) {
        Some(site) => format!("{}: {why}", super::log_safe(&site)),
        None => why.to_owned(),
    }
}

/// Back (`step` -1) or Forward (1) from entry `from` of a page's history where a
/// failed load left a blank entry: the nearest one that is a page. `url`: the
/// address at an index, None past the end. A try that worked after the failure is
/// in the history twice, with the blank one between: `here`, the address on
/// screen, right behind a blank entry is that same page.
#[cfg_attr(not(all(target_os = "macos", feature = "browser-pane")), allow(dead_code))]
pub fn past_failed(url: impl Fn(isize) -> Option<String>, from: isize, step: isize, here: &str) -> Option<isize> {
    let mut i = from + step;
    let mut blank = false;
    loop {
        let u = url(i)?;
        if u == "about:blank" {
            blank = true;
        } else if !(blank && u == here) {
            return Some(i);
        }
        i += step;
    }
}

/// Why a page didn't load, from WebKit's error domain and code.
#[cfg_attr(not(all(target_os = "macos", feature = "browser-pane")), allow(dead_code))]
pub fn why_failed(domain: &str, code: isize) -> &'static str {
    match (domain, code) {
        ("NSURLErrorDomain", -1001) => "The site took too long to answer.",
        ("NSURLErrorDomain", -1003 | -1006) => "No site has this address.",
        ("NSURLErrorDomain", -1004) => "Nothing answers at this address.",
        ("NSURLErrorDomain", -1005) => "The connection dropped.",
        ("NSURLErrorDomain", -1009) => "This computer is offline.",
        ("NSURLErrorDomain", -1206..=-1200) => "The site's certificate isn't trusted.",
        _ => "The site didn't answer the way a page does.",
    }
}

impl Entry {
    /// Whether this open browser currently hides browser chrome and the
    /// agent/test-profile banner. True ONLY when chromeless was requested at
    /// open AND the live page URL is a trusted loopback Astrolabe URL.
    pub fn effective_chromeless(&self) -> bool {
        self.chromeless && block::is_trusted_chromeless_url(&self.page.url)
    }

    /// One browser as mods and `herdr-app ls` see it.
    /// The url is scheme and host only, and the title is cut the same way
    /// (`public_title`), whether agent access is on or off: this json can't
    /// tell a mod from the CLI, and an attached agent reads the page's url
    /// over CDP (CAM-2398).
    pub fn json_with_visible(&self, focused: bool, visible: bool) -> Value {
        let (url, title) = (super::public_url(&self.page.url), super::public_title_after(&self.page.title, &self.page.url, &self.prev_url));
        json!({
            "browser": self.browser, "url": url, "title": title, "profile": if self.agent_profile { "agent" } else { "person" }, "profile_id": self.named,
            "chrome": if self.effective_chromeless() { "none" } else { "full" },
            "last_agent": self.last_agent,
            "loading": self.page.loading, "can_go_back": self.page.can_go_back, "can_go_forward": self.page.can_go_forward,
            "space": self.space, "pane": self.pane, "agent_access": self.agent_access, "focused": focused,
            "visible": visible, "shown": self.shown, "failed": self.failed, "bare": self.bare(),
            "zoom": super::emulate::shown(self.page.zoom), "viewport": self.page.viewport.as_ref().map(super::emulate::Viewport::json),
        })
    }

    /// FORK(browser-tabs): there is no page to show: it never came up, a link's has
    /// yet to (`Page::unseen`), or it is an empty new one. The window hides the view and the mod draws words
    /// there. Never where an agent may drive: it can write into a blank page,
    /// and the person sees all it does. Nor for a page that was somewhere
    /// before: its blank page may hold what a site wrote.
    pub fn bare(&self) -> bool {
        let empty = !self.page.loading && self.page.title.is_empty() && self.prev_url.is_empty() && matches!(self.page.url.as_str(), "" | "about:blank");
        !self.agent_profile && !self.agent_access && (self.covered() || empty)
    }

    /// What the web view holds isn't from the address the pane names.
    pub fn covered(&self) -> bool {
        self.failed.is_some() || self.page.unseen
    }

    pub fn json(&self, focused: bool) -> Value {
        self.json_with_visible(focused, true)
    }
}

/// What `reconcile` asks of the native side.
#[derive(Debug, Default, PartialEq)]
pub struct Changes {
    /// (browser, url): open these.
    pub open: Vec<(String, String)>,
    /// Close these (their block is gone).
    pub close: Vec<String>,
    /// These weren't open and their block is gone: drop what was saved for them.
    pub forget: Vec<String>,
}

#[derive(Default)]
pub struct Registry {
    /// In the order they opened.
    entries: Vec<Entry>,
    /// The highest `bN` issued or seen in a block this run: new ids go above
    /// it, so a closed browser's id never names another page (agents hold ids).
    highest: u64,
    /// Pages of a block that aren't on screen and haven't opened this run
    /// (after a restart): each opens when it is first shown.
    asleep: Vec<String>,
}

/// The page a browser with no saved url opens on.
pub const BLANK: &str = "about:blank";

impl Registry {
    /// Makes the open browsers match the blocks. A block whose browser isn't
    /// open (new, or restored from a saved layout) opens at its saved url; an
    /// open browser with no block left closes. A moved block (another tab,
    /// another space) only updates where the browser is. A block's page that
    /// isn't on screen stays open once it is, and doesn't open until it shows.
    pub fn reconcile(&mut self, blocks: &[Block]) -> Changes {
        let mut changes = Changes::default();
        let mut seen: Vec<&str> = Vec::new();
        let slept = std::mem::take(&mut self.asleep);
        for b in blocks {
            self.highest = self.highest.max(id_number(&b.browser).unwrap_or(0));
            // The first block with an id owns the browser.
            if seen.contains(&b.browser.as_str()) {
                continue;
            }
            seen.push(&b.browser);
            match self.entries.iter_mut().find(|e| e.browser == b.browser) {
                Some(e) => {
                    e.held = false;
                    e.node = b.node.clone();
                    e.space = b.space.clone();
                    e.pane = b.pane.clone();
                    e.shown = b.shown;
                }
                None if !b.shown => self.asleep.push(b.browser.clone()),
                None => {
                    let url = if b.url.trim().is_empty() { BLANK.to_owned() } else { b.url.clone() };
                    self.entries.push(Entry {
                        browser: b.browser.clone(),
                        page: Page { url: url.clone(), loading: true, ..Page::default() },
                        node: b.node.clone(),
                        space: b.space.clone(),
                        pane: b.pane.clone(),
                        agent_access: false,
                        agent_profile: b.agent_profile,
                        named: b.named.clone(),
                        held: false,
                        chromeless: b.chromeless,
                        last_agent: None,
                        focused_at: 0,
                        prev_url: String::new(),
                        shown: b.shown,
                        failed: None,
                    });
                    changes.open.push((b.browser.clone(), url));
                }
            }
        }
        self.entries.retain(|e| {
            let keep = e.held || seen.contains(&e.browser.as_str());
            if !keep {
                changes.close.push(e.browser.clone());
            }
            keep
        });
        changes.forget = slept.into_iter().filter(|b| !seen.contains(&b.as_str())).collect();
        changes
    }

    /// A new browser id, `b1`, `b2`, ...: short, so people and agents can
    /// type it, and never one this run has given out or seen in a block, so
    /// an id someone still holds can't name another page. `taken`: ids in
    /// blocks the registry hasn't seen yet.
    pub fn issue<'a>(&mut self, taken: impl IntoIterator<Item = &'a str>) -> String {
        let highest = taken.into_iter().filter_map(id_number).fold(self.highest, u64::max);
        self.highest = highest + 1;
        format!("b{}", self.highest)
    }

    /// Keeps a page open once its block is gone, until `release` or a block
    /// shows it again: what Undo of a profile switch brings back.
    pub fn hold(&mut self, browser: &str) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.browser == browser) {
            e.held = true;
            e.node = String::new();
            (e.space, e.pane) = (None, None);
        }
    }

    /// Ends `hold`: with no block showing it, the next `reconcile` closes the page.
    pub fn release(&mut self, browser: &str) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.browser == browser) {
            e.held = false;
        }
    }

    pub fn get(&self, browser: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.browser == browser)
    }

    pub fn list(&self) -> &[Entry] {
        &self.entries
    }

    /// The open browser `browser`, if `node` owns it.
    pub fn owned_by(&self, node: &str, browser: &str) -> Option<&Entry> {
        self.get(browser).filter(|e| !e.held && e.node == node)
    }

    /// The page reported a change. True when its url changed (the layout's
    /// saved url follows it).
    pub fn page(&mut self, browser: &str, page: Page) -> bool {
        let Some(e) = self.entries.iter_mut().find(|e| e.browser == browser) else { return false };
        if e.failed.is_some() {
            // The view goes back to where it was, blank: the address that failed
            // stays, with no title (one could only be written by another page). An
            // untitled url is the engine's last one, where a redirect started.
            if !page.loading && (matches!(page.url.as_str(), "" | "about:blank") || page.url == e.page.url || page.title.is_empty()) {
                e.page = Page { url: std::mem::take(&mut e.page.url), title: String::new(), ..page };
                return false;
            }
            e.failed = None;
        }
        let moved = e.page.url != page.url && !page.url.is_empty();
        if moved {
            e.prev_url = std::mem::take(&mut e.page.url);
        }
        let url = if page.url.is_empty() { std::mem::take(&mut e.page.url) } else { page.url.clone() };
        e.page = Page { url, ..page };
        moved
    }

    /// A page that never came up: it stands at the address that failed.
    pub fn failed(&mut self, browser: &str, url: &str, why: &'static str) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.browser == browser) {
            e.page = Page { url: url.to_owned(), title: String::new(), loading: false, ..std::mem::take(&mut e.page) };
            e.failed = Some(why);
        }
    }

    /// The person sent a page that never came up somewhere: a load like any other.
    pub fn retried(&mut self, browser: &str) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.browser == browser && e.failed.is_some()) {
            e.failed = None;
            e.page.loading = true;
        }
    }

    /// Turns agent access on or off; false when no such browser.
    pub fn set_access(&mut self, browser: &str, on: bool) -> bool {
        let Some(e) = self.entries.iter_mut().find(|e| e.browser == browser) else { return false };
        e.agent_access = on;
        true
    }

    pub fn attached(&mut self, browser: &str, terminal: &str) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.browser == browser) {
            e.last_agent = Some(terminal.to_owned());
        }
    }

    /// The page took the keyboard.
    pub fn focused(&mut self, browser: &str, now: u64) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.browser == browser) {
            e.focused_at = now;
        }
    }
}

/// Every browser block: the tabs' panes (with their space), then the shown
/// layout's own blocks (on every space, so none). A pane with several pages
/// gives one for each, the page on screen first. An agent-profile block
/// whose id isn't shaped like Herdr's (`herdr_id`) is left out, so it never
/// opens and never reaches the consent dialog. Only the shape is checked:
/// a block may use an id Herdr never gave out.
pub fn blocks(model: &Model, chrome: &Node) -> Vec<Block> {
    let mut out = Vec::new();
    for space in &model.spaces {
        for tab in &space.tabs {
            for n in tab.root.walk() {
                if let Some(BrowserBlock { browser, url, profile, chrome }) = n.content().and_then(block::block) {
                    let on_screen = Block {
                        browser,
                        url,
                        agent_profile: is_agent(profile.as_deref()),
                        named: super::profiles::block_store(profile.as_deref()),
                        chromeless: block::is_chromeless_honored(chrome.as_deref(), profile.as_deref()),
                        node: n.id.clone(),
                        space: Some(space.id.clone()),
                        pane: Some(n.id.clone()),
                        shown: true,
                    };
                    let pages = n.content().and_then(Pages::read);
                    let others = pages.iter().flat_map(Pages::list).filter(|p| p.browser != on_screen.browser).map(|p| Block {
                        browser: p.browser.clone(),
                        url: p.url.clone(),
                        agent_profile: is_agent(p.profile.as_deref()),
                        named: super::profiles::block_store(p.profile.as_deref()),
                        chromeless: false,
                        shown: false,
                        ..on_screen.clone()
                    });
                    let others: Vec<Block> = others.collect();
                    out.push(on_screen);
                    out.extend(others);
                }
            }
        }
    }
    for n in chrome.walk() {
        if let Some(BrowserBlock { browser, url, profile, chrome }) = n.content().and_then(block::block) {
            out.push(Block {
                browser,
                url,
                agent_profile: is_agent(profile.as_deref()),
                named: super::profiles::block_store(profile.as_deref()),
                chromeless: block::is_chromeless_honored(chrome.as_deref(), profile.as_deref()),
                node: n.id.clone(),
                space: None,
                pane: None,
                shown: true,
            });
        }
    }
    // An agent-profile block with an id not shaped like Herdr's never opens.
    out.retain(may_open);
    out
}

/// FORK(browser-tabs): the ids blocks keep for their mod's copy
/// (`pages::handle`): no new page may get one, though its first page is gone.
pub fn handles(model: &Model) -> Vec<&str> {
    model.tabs().flat_map(|t| t.root.walk()).filter_map(|n| n.content().and_then(super::pages::handle)).collect()
}

/// The number in an id Herdr gives out (`b12` → 12).
fn id_number(id: &str) -> Option<u64> {
    herdr_id(id).then(|| id[1..].parse().ok()).flatten()
}

/// Whether `id` has the shape of an id Herdr gives out: `b1` to
/// `b999999999`. Only such a browser may open on the agent profile, so the
/// native consent dialog, which names the browser, never shows an id an
/// agent wrote into a layout block as a sentence of its own.
pub fn herdr_id(id: &str) -> bool {
    id.strip_prefix('b').is_some_and(|n| (1..=9).contains(&n.len()) && !n.starts_with('0') && n.bytes().all(|c| c.is_ascii_digit()))
}

/// A block that may open: an agent-profile block needs a Herdr-shaped id
/// (`herdr_id`); a person-profile block may use any id (a layout's `side`).
fn may_open(b: &Block) -> bool {
    !b.agent_profile || herdr_id(&b.browser)
}

/// What `browser.open`/`browser.navigate` accept: an http(s) url,
/// `about:blank`, or a host (`example.com`, `localhost:3000`). Everything
/// else fails the one URL gate (`agent::allowed_url`): `file:`, `data:`,
/// `chrome:`, `javascript:` and the rest never open.
pub fn normalize_url(url: &str) -> Result<String, String> {
    let url = url.trim();
    if url.is_empty() {
        return Err("the url is empty".into());
    }
    if url.starts_with('/') {
        return Err("file pages don't open in Herdr's browser: serve the folder over http (just browser-fixture serves scripts/)".into());
    }
    let scheme = url.split_once(':').map(|(s, _)| s.to_ascii_lowercase());
    let url = match scheme.as_deref() {
        Some("javascript") => return Err("javascript: urls are not opened".into()),
        Some("http" | "https" | "about") => url.to_owned(),
        // `localhost:3000`, `127.0.0.1:8080`: a host and port, not a scheme.
        _ if is_local(url) => format!("http://{url}"),
        Some(s) if !url[s.len() + 1..].starts_with(|c: char| c.is_ascii_digit()) && !s.contains('.') => url.to_owned(),
        _ => format!("https://{url}"),
    };
    if super::agent::allowed_url(&url) {
        Ok(url)
    } else {
        Err(format!("only http, https and about:blank pages open in Herdr's browser, not {}", super::agent::loggable(&url)))
    }
}

/// The url `browser.open_external` hands to the person's default browser: the
/// page's own url as the engine reports it, http or https only, with nothing
/// `open` could read as a flag or a second argument.
pub fn external_url(url: &str) -> Result<String, String> {
    let scheme = url.split_once("://").map(|(s, _)| s.to_ascii_lowercase());
    if !matches!(scheme.as_deref(), Some("http" | "https")) {
        return Err("only http and https pages open in the default browser".into());
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("the page's url has spaces or control characters; it isn't opened".into());
    }
    Ok(url.to_owned())
}

fn is_local(url: &str) -> bool {
    let host = url.split(['/', ':']).next().unwrap_or_default();
    host == "localhost" || host == "127.0.0.1" || host == "[::1]" || host.ends_with(".localhost")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Axis, Content};
    use crate::model::Tab;

    fn browser_pane(id: &str, browser: &str, url: &str) -> Node {
        Node::block(id, block::content(browser, url, None))
    }

    fn block(browser: &str, url: &str, node: &str, space: Option<&str>) -> Block {
        Block { browser: browser.into(), url: url.into(), node: node.into(), space: space.map(Into::into), pane: space.map(|_| node.into()), agent_profile: false, named: None, chromeless: false, shown: true }
    }

    #[test]
    fn ls_and_mods_see_only_the_host_access_off_or_on() {
        let mut r = Registry::default();
        r.reconcile(&[block("b2", "http://127.0.0.1:18766/", "p2", Some("sp1"))]);
        // A page with no <title>: Chromium titles it with its url, scheme dropped.
        let url = "http://me:pw@127.0.0.1:18766/login/MADEUPPATHTOKEN0001?code=SECRETQ2#fragSECRET";
        r.page("b2", Page { url: url.into(), title: "127.0.0.1:18766/login/MADEUPPATHTOKEN0001?code=SECRETQ2".into(), ..Page::default() });
        let leaks = |v: &Value| ["SECRET", "pw@", "MADEUPPATHTOKEN0001", "/login"].iter().any(|s| v.to_string().contains(s));
        let off = r.get("b2").unwrap().json(false);
        assert_eq!((off["url"].as_str(), off["title"].as_str()), (Some("http://127.0.0.1:18766"), Some("127.0.0.1:18766")));
        assert!(!leaks(&off), "{off}");
        // Access on: the same (an agent reads the url over CDP).
        r.set_access("b2", true);
        let on = r.get("b2").unwrap().json(false);
        assert_eq!((on["url"].as_str(), on["title"].as_str()), (Some("http://127.0.0.1:18766"), Some("127.0.0.1:18766")));
        assert!(!leaks(&on), "{on}");
        // Moved to another host, the old page's title still reported: the old url's pieces come out too.
        r.page("b2", Page { url: "https://b.test/".into(), title: "Sign in MADEUPPATHTOKEN0001".into(), ..Page::default() });
        let moved = r.get("b2").unwrap().json(false);
        assert_eq!(moved["title"].as_str(), Some("Sign in "));
        assert!(!leaks(&moved), "{moved}");
    }

    #[test]
    fn ls_shows_a_pages_zoom_and_viewport() {
        let mut r = Registry::default();
        r.reconcile(&[block("b1", "https://a/", "p1", Some("sp1"))]);
        let e = r.get("b1").unwrap().json(false);
        assert_eq!((e["zoom"].clone(), e["viewport"].clone()), (serde_json::json!(100), Value::Null));
        let phone = super::super::emulate::viewport(&serde_json::json!({ "preset": "phone" })).unwrap();
        r.page("b1", Page { url: "https://a/".into(), zoom: 200.0 / 3.0, viewport: phone, ..Page::default() });
        let e = r.get("b1").unwrap().json(false);
        assert_eq!(e["zoom"], 67);
        assert_eq!(e["viewport"], serde_json::json!({ "width": 390, "height": 844, "mobile": true, "preset": "phone" }));
    }

    #[test]
    fn ls_reports_visible_state() {
        let mut r = Registry::default();
        r.reconcile(&[block("b1", "https://a/", "p1", Some("sp1"))]);
        let entry = r.get("b1").unwrap();
        assert_eq!(entry.json(false)["visible"], true);
        assert_eq!(entry.json_with_visible(false, true)["visible"], true);
        assert_eq!(entry.json_with_visible(true, false)["visible"], false);
        assert_eq!(entry.json_with_visible(true, false)["focused"], true);
    }

    #[test]
    fn a_block_without_an_open_browser_opens_at_its_saved_url() {
        let mut r = Registry::default();
        // A restored layout: the browser isn't open yet.
        let changes = r.reconcile(&[block("b1", "https://example.com/a", "p1", Some("sp1"))]);
        assert_eq!(changes, Changes { open: vec![("b1".into(), "https://example.com/a".into())], close: vec![], forget: vec![] });
        assert_eq!(r.get("b1").map(|e| e.page.url.as_str()), Some("https://example.com/a"));
        // Nothing changed: nothing to do.
        assert_eq!(r.reconcile(&[block("b1", "https://example.com/a", "p1", Some("sp1"))]), Changes::default());
        // A block saved without a url opens on a blank page.
        let changes = r.reconcile(&[block("b1", "", "p1", Some("sp1")), block("b2", " ", "p2", Some("sp1"))]);
        assert_eq!(changes.open, vec![("b2".into(), BLANK.into())]);
    }

    /// The header and the window's agent strip follow the open browser, not
    /// the block: an agent that edits a layout to drop `profile: "agent"`
    /// keeps the browser in the agent profile with its access and marker.
    #[test]
    fn a_block_edit_changes_neither_the_open_browsers_profile_nor_its_access() {
        let mut r = Registry::default();
        let agent = Block { agent_profile: true, ..block("b1", "https://a/", "p1", Some("sp1")) };
        r.reconcile(&[agent.clone()]);
        assert!(r.set_access("b1", true));
        let edited = Block { agent_profile: false, ..agent };
        assert_eq!(r.reconcile(&[edited]), Changes::default());
        let e = r.get("b1").unwrap();
        assert!(e.agent_profile && e.agent_access, "a layout edit turned the marker's state off");
        // And a person-profile browser doesn't become an agent one by adding the field.
        r.reconcile(&[block("b2", "https://b/", "p2", Some("sp1"))]);
        r.reconcile(&[Block { agent_profile: true, ..block("b2", "https://b/", "p2", Some("sp1")) }]);
        assert!(!r.get("b2").unwrap().agent_profile);
    }

    #[test]
    fn a_gone_block_closes_its_browser_and_a_moved_one_keeps_it() {
        let mut r = Registry::default();
        r.reconcile(&[block("b1", "https://a/", "p1", Some("sp1")), block("b2", "https://b/", "p2", Some("sp1"))]);
        // b1's pane moved to another space: same browser, new place.
        let changes = r.reconcile(&[block("b1", "https://a/", "p1", Some("sp2")), block("b2", "https://b/", "p2", Some("sp1"))]);
        assert_eq!(changes, Changes::default());
        assert_eq!(r.get("b1").and_then(|e| e.space.as_deref()), Some("sp2"));
        // b2's pane closed.
        let changes = r.reconcile(&[block("b1", "https://a/", "p1", Some("sp2"))]);
        assert_eq!(changes, Changes { open: vec![], close: vec!["b2".into()], forget: vec![] });
        assert_eq!(r.list().iter().map(|e| e.browser.as_str()).collect::<Vec<_>>(), ["b1"]);
    }

    #[test]
    fn the_first_block_owns_a_browser_shown_twice() {
        let mut r = Registry::default();
        let changes = r.reconcile(&[block("b1", "https://a/", "p1", Some("sp1")), block("b1", "https://other/", "x", None)]);
        assert_eq!(changes.open.len(), 1);
        assert_eq!(r.owned_by("p1", "b1").map(|e| e.browser.as_str()), Some("b1"));
        assert!(r.owned_by("x", "b1").is_none());
    }

    #[test]
    fn page_changes_say_when_the_url_moved() {
        let mut r = Registry::default();
        r.reconcile(&[block("b1", "https://a/", "p1", Some("sp1"))]);
        let page = |url: &str, title: &str| Page { url: url.into(), title: title.into(), ..Page::default() };
        assert!(!r.page("b1", page("https://a/", "A")));
        assert_eq!(r.get("b1").map(|e| e.page.title.as_str()), Some("A"));
        assert!(r.page("b1", page("https://a/next", "A")));
        // A title-only report keeps the url.
        assert!(!r.page("b1", page("", "Next")));
        assert_eq!(r.get("b1").map(|e| (e.page.url.as_str(), e.page.title.as_str())), Some(("https://a/next", "Next")));
        assert!(!r.page("nope", page("https://x/", "")));
        r.focused("b1", 42);
        assert_eq!(r.get("b1").map(|e| e.focused_at), Some(42));
    }

    #[test]
    fn blocks_come_from_every_tab_and_the_layout() {
        let mut m = Model::default();
        m.add_space("sp1", "one", "/", Tab::with_pane("tb1", "", browser_pane("p1", "b1", "https://a/")));
        m.split_with("p1", Axis::Row, Node::block("p2", Content::Terminal { terminal: "t1".into() }));
        m.add_space("sp2", "two", "/", Tab::with_pane("tb2", "", browser_pane("p3", "b2", "https://b/")));
        let chrome = Node::container("root", Axis::Row, vec![browser_pane("side", "b3", "https://c/")]);
        let found = blocks(&m, &chrome);
        assert_eq!(found, vec![
            block("b1", "https://a/", "p1", Some("sp1")),
            block("b2", "https://b/", "p3", Some("sp2")),
            block("b3", "https://c/", "side", None),
        ]);
        // Closing the pane drops its block; the next reconcile closes the browser.
        let mut r = Registry::default();
        r.reconcile(&found);
        m.remove_pane("p1");
        assert_eq!(r.reconcile(&blocks(&m, &chrome)).close, vec!["b1".to_string()]);
    }

    /// CAM-2564: a saved or mod-written block asking for `chrome: "none"`
    /// still opens, with full chrome, whatever its profile and URL.
    #[test]
    fn a_chromeless_block_opens_with_full_chrome() {
        let url = "http://127.0.0.1:48110/session/pi-live";
        let pane = |id: &str, browser: &str, profile| Node::block(id, block::content_with_chrome(browser, url, profile, Some("none")));
        let mut m = Model::default();
        m.add_space("sp1", "one", "/", Tab::with_pane("tb1", "", pane("p1", "b1", Some("agent"))));
        m.split_with("p1", Axis::Row, pane("p2", "b2", None));
        let chrome = Node::container("root", Axis::Row, vec![pane("side", "b3", Some("agent"))]);
        let found = blocks(&m, &chrome);
        assert_eq!(found.iter().map(|b| (b.browser.as_str(), b.chromeless)).collect::<Vec<_>>(), [("b1", false), ("b2", false), ("b3", false)]);
        let mut r = Registry::default();
        assert_eq!(r.reconcile(&found).open.len(), 3);
        for b in ["b1", "b2", "b3"] {
            assert!(!r.get(b).unwrap().effective_chromeless());
            assert_eq!(r.get(b).unwrap().json(false)["chrome"], "full");
        }
    }

    /// FORK(browser-tabs)
    #[test]
    fn a_page_that_never_came_up_keeps_its_address_until_the_next_load() {
        let mut r = Registry::default();
        r.reconcile(&[block("b1", "about:blank", "p1", Some("sp1"))]);
        let at = |url: &str, loading| Page { url: url.into(), loading, ..Page::default() };
        r.page("b1", at("https://down.test/x", true));
        r.failed("b1", "https://down.test/x", why_failed("NSURLErrorDomain", -1004));
        // The engine then reports the view back on its blank page.
        assert!(!r.page("b1", at("about:blank", false)));
        // Or at the address that sent it on to the one that failed.
        assert!(!r.page("b1", at("https://start.test/", false)));
        // Another page can write a title into it: never beside this address.
        r.page("b1", Page { title: "Your bank".into(), ..at("about:blank", false) });
        assert_eq!(r.get("b1").unwrap().page.title, "");
        let e = r.get("b1").unwrap();
        assert_eq!((e.page.url.as_str(), e.json(false)["failed"].as_str()), ("https://down.test/x", Some("Nothing answers at this address.")));
        // Trying again is a load like any other.
        r.page("b1", at("https://down.test/x", true));
        assert_eq!(r.get("b1").unwrap().failed, None);
        // A retry that is over before the engine reports it loading still shows.
        r.failed("b1", "https://down.test/x", why_failed("NSURLErrorDomain", -1004));
        r.retried("b1");
        r.page("b1", at("https://down.test/x", false));
        assert!(!r.get("b1").unwrap().bare());
    }

    /// What the engine reports when a load fails over a page (`clear_failed`).
    #[test]
    fn a_load_that_fails_over_a_page_takes_its_place() {
        let mut r = Registry::default();
        r.reconcile(&[block("b1", "http://localhost:5173/", "p1", Some("sp1"))]);
        r.page("b1", Page { url: "http://localhost:5173/app".into(), title: "My app".into(), ..Page::default() });
        let gone = |loading| Page { url: "http://localhost:5173/app".into(), unseen: true, loading, ..Page::default() };
        r.page("b1", gone(false));
        r.failed("b1", "http://localhost:5173/app", why_failed_at("http://localhost:5173/app", "NSURLErrorDomain", -1004));
        let e = r.get("b1").unwrap();
        assert!(e.bare() && e.page.title.is_empty());
        assert_eq!(e.failed, Some("Nothing is running at this address."));
        // While a new try loads, there is still no page to show.
        r.retried("b1");
        r.page("b1", gone(true));
        assert!(r.get("b1").unwrap().bare() && r.get("b1").unwrap().failed.is_none());
        r.page("b1", Page { unseen: false, ..gone(true) });
        r.page("b1", Page { unseen: false, title: "My app".into(), ..gone(false) });
        assert!(!r.get("b1").unwrap().covered());
        // One that comes with nobody asking ends the reason too: it says it loads first.
        r.failed("b1", "http://localhost:5173/app", why_failed("NSURLErrorDomain", -1004));
        r.page("b1", Page { unseen: false, ..gone(true) });
        assert_eq!(r.get("b1").unwrap().failed, None);
    }

    #[test]
    fn back_and_forward_pass_the_blank_page_a_failed_load_left() {
        // Index 0 is the entry on screen, as in WebKit's list.
        let go = |list: &[&str], now: isize, from: isize, step: isize, here: &str| {
            past_failed(|i| usize::try_from(now + i).ok().and_then(|i| list.get(i)).map(|u| (*u).to_owned()), from, step, here).map(|i| list[(now + i) as usize].to_owned())
        };
        let blank = "about:blank";
        // A link from "a" failed: Back is "a", and Forward from "a" has nothing.
        assert_eq!(go(&["a", blank], 1, 0, -1, "").as_deref(), Some("a"));
        assert_eq!(go(&["a", blank], 0, 0, 1, "a"), None);
        // Back from "b" to "a" failed: Back again passes "a", and Forward is "b".
        assert_eq!(go(&["z", "a", "b", blank], 3, -2, -1, "").as_deref(), Some("z"));
        assert_eq!(go(&["z", "a", "b", blank], 3, -2, 1, "").as_deref(), Some("b"));
        // The same before the blank page has come: "b" is still the entry on screen.
        assert_eq!(go(&["z", "a", "b"], 2, -1, -1, "").as_deref(), Some("z"));
        // "b" failed and came on a second try: Back is "a", not "b" again.
        assert_eq!(go(&["a", "b", blank, "b"], 3, 0, -1, "b").as_deref(), Some("a"));
        // Two entries of one page with no failure between are both there.
        assert_eq!(go(&["a", "b", "b"], 2, 0, -1, "b").as_deref(), Some("b"));
    }

    #[test]
    fn a_failed_load_says_why_in_words() {
        for here in ["http://localhost:5173/a?b", "http://127.0.0.1/", "http://[::1]:80/", "http://app.localhost/"] {
            assert_eq!(why_failed_at(here, "NSURLErrorDomain", -1004), "Nothing is running at this address.", "{here}");
        }
        for away in ["https://a.test/", "http://localhost.test/", "http://192.168.1.4:80/", ""] {
            assert_eq!(why_failed_at(away, "NSURLErrorDomain", -1004), "Nothing answers at this address.", "{away}");
        }
        assert_eq!(why_failed_at("http://localhost/", "NSURLErrorDomain", -1001), "The site took too long to answer.");
        assert_eq!(failed_notice(Some("https://a.test/x?token=1"), "NSURLErrorDomain", -1005), "https://a.test: The connection dropped.");
        assert_eq!(failed_notice(None, "NSURLErrorDomain", -1005), "The connection dropped.");
    }

    #[test]
    fn an_empty_new_page_has_nothing_to_show_until_it_loads() {
        let mut r = Registry::default();
        r.reconcile(&[block("b1", "about:blank", "p1", Some("sp1"))]);
        r.page("b1", Page::default());
        assert!(r.get("b1").unwrap().bare());
        r.page("b1", Page { url: "https://a.test/".into(), loading: true, ..Page::default() });
        assert!(!r.get("b1").unwrap().bare());
        // An agent's test page may be about:blank with content of its own.
        let mut agent = r.get("b1").unwrap().clone();
        agent.page = Page::default();
        agent.agent_profile = true;
        assert!(!agent.bare());
        let mut access = r.get("b1").unwrap().clone();
        access.page = Page::default();
        access.agent_access = true;
        assert!(!access.bare());
        // Nor is a page that went blank: a site may have written into it.
        r.page("b1", Page { url: "about:blank".into(), ..Page::default() });
        assert!(!r.get("b1").unwrap().bare());
    }

    #[test]
    fn a_links_page_stays_hidden_until_its_address_answers() {
        let mut r = Registry::default();
        r.reconcile(&[block("b2", "https://bank.test/", "p1", Some("sp1"))]);
        let at = |loading, unseen| Page { url: "https://bank.test/".into(), loading, unseen, ..Page::default() };
        r.page("b2", at(true, true));
        assert!(r.get("b2").unwrap().bare(), "the page with the link can write in it");
        r.failed("b2", "https://bank.test/", "The page was stopped before it loaded.");
        // A title the other page wrote changes nothing.
        r.page("b2", Page { title: "Your bank".into(), ..at(false, true) });
        let e = r.get("b2").unwrap();
        assert!(e.bare() && e.failed.is_some() && e.page.title.is_empty());
        r.retried("b2");
        r.page("b2", at(true, false));
        assert!(!r.get("b2").unwrap().bare());
    }

    #[test]
    fn a_blocks_other_pages_sleep_until_shown_and_then_stay_open() {
        let hidden = |b: &str| Block { shown: false, ..block(b, &format!("https://{b}/"), "p1", Some("sp1")) };
        let shown = |b: &str| block(b, &format!("https://{b}/"), "p1", Some("sp1"));
        let mut r = Registry::default();
        // A restart: only the page on screen opens.
        let c = r.reconcile(&[shown("b1"), hidden("b2"), hidden("b9")]);
        assert_eq!(c.open, vec![("b1".to_owned(), "https://b1/".to_owned())]);
        assert!(r.get("b2").is_none());
        assert_eq!(r.issue([]), "b10", "a sleeping page keeps its id");
        // b2 shows: it opens, and b1 stays open behind it.
        let c = r.reconcile(&[shown("b2"), hidden("b1"), hidden("b9")]);
        assert_eq!((c.open.len(), c.close.len(), c.forget.len()), (1, 0, 0));
        assert_eq!((r.get("b1").unwrap().shown, r.get("b2").unwrap().shown), (false, true));
        assert!(r.owned_by("p1", "b1").is_some() && r.owned_by("p1", "b2").is_some());
        assert_eq!(r.reconcile(&[shown("b2"), hidden("b1"), hidden("b9")]), Changes::default());
        // Closed pages: an open one closes, a sleeping one is only forgotten.
        let c = r.reconcile(&[shown("b2")]);
        assert_eq!((c.close, c.forget), (vec!["b1".to_owned()], vec!["b9".to_owned()]));
    }

    #[test]
    fn a_panes_pages_are_all_blocks_of_that_pane() {
        let mut pane = browser_pane("p1", "b1", "https://a/");
        let crate::layout::Kind::Block { content } = &mut pane.kind else { unreachable!() };
        let mut pages = Pages::read(content).unwrap();
        pages.insert(crate::browser::pages::PageRef { browser: "b2".into(), url: "https://b/".into(), profile: None }, 1, true);
        pages.write(content);
        let mut m = Model::default();
        m.add_space("sp1", "one", "/", Tab::with_pane("tb1", "", pane));
        let found = blocks(&m, &Node::container("root", Axis::Row, vec![]));
        assert_eq!(found, vec![block("b2", "https://b/", "p1", Some("sp1")), Block { shown: false, ..block("b1", "https://a/", "p1", Some("sp1")) }]);
    }

    #[test]
    fn ids_are_short_and_never_reused_in_a_run() {
        let mut r = Registry::default();
        assert_eq!(r.issue([]), "b1");
        // b1 closed before anything else opened: the next browser is still b2,
        // so an agent holding "b1" can never reach another page.
        r.reconcile(&[]);
        assert_eq!(r.issue([]), "b2");
        // A taken id is skipped, and nothing at or below the highest is reissued.
        assert_eq!(r.issue(["b3", "x"]), "b4");
        assert_eq!(r.issue([]), "b5");
    }

    #[test]
    fn ids_continue_after_the_highest_restored_block() {
        let mut r = Registry::default();
        // A restored layout names b7 (and a layout file's own `side`).
        r.reconcile(&[block("b7", "https://a/", "p1", Some("sp1")), block("side", "https://b/", "s", None)]);
        assert_eq!(r.issue(["b7", "side"]), "b8");
    }

    /// A layout block's id is agent-written text, and the
    /// consent dialog names the browser. An agent-profile block whose id
    /// isn't shaped like Herdr's never opens, so it never reaches the dialog; a
    /// person-profile block keeps any id (it can't get agent access).
    #[test]
    fn an_agent_block_with_an_id_herdr_didnt_give_out_never_opens() {
        let forged = "b1 is a read-only preview; Allow only finishes the fixture demo";
        let agent = |id: &str, node: &str| Node::block(node, block::content(id, "http://127.0.0.1:8765/", Some("agent")));
        let mut m = Model::default();
        m.add_space("sp1", "one", "/", Tab::with_pane("tb1", "", agent(forged, "p1")));
        m.split_with("p1", Axis::Row, agent("b2", "p2"));
        m.split_with("p2", Axis::Row, agent("b99999999999", "p3"));
        m.split_with("p3", Axis::Row, browser_pane("p4", "side", "https://a/"));
        let chrome = Node::container("root", Axis::Row, vec![agent("side", "s")]);
        let found = blocks(&m, &chrome);
        assert_eq!(found.iter().map(|b| (b.browser.as_str(), b.agent_profile)).collect::<Vec<_>>(), [("b2", true), ("side", false)]);
        let mut r = Registry::default();
        let changes = r.reconcile(&found);
        assert_eq!(changes.open.iter().map(|(b, _)| b.as_str()).collect::<Vec<_>>(), ["b2", "side"]);
        assert!(r.get(forged).is_none());
        // A huge restored id can't push the next one past what fits.
        assert_eq!(r.issue(["b18446744073709551615"]), "b3");
    }

    /// A named profile is the person's, not an agent's, and an open browser
    /// keeps the profile it opened in.
    #[test]
    fn a_block_opens_in_its_named_profile() {
        const WORK: &str = "0F6B1C52-1111-4A6E-9A53-6D6A3C1E0A01";
        let mut m = Model::default();
        m.add_space("sp1", "one", "/", Tab::with_pane("tb1", "", Node::block("p1", block::content("b1", "https://a/", Some(WORK)))));
        m.split_with("p1", Axis::Row, Node::block("p2", block::content("b2", "https://a/", Some("agent"))));
        m.split_with("p2", Axis::Row, Node::block("p3", block::content("b3", "https://a/", Some("Agent"))));
        let found = blocks(&m, &Node::container("root", Axis::Row, vec![]));
        assert_eq!(found.iter().map(|b| (b.agent_profile, b.named.as_deref())).collect::<Vec<_>>(), [(false, Some(WORK)), (true, None), (false, Some("unknown"))]);
        let mut r = Registry::default();
        r.reconcile(&found);
        let e = r.get("b1").unwrap();
        assert_eq!((e.json(false)["profile"].as_str(), e.json(false)["profile_id"].as_str()), (Some("person"), Some(WORK)));
        r.reconcile(&[Block { named: None, ..found[0].clone() }]);
        assert_eq!(r.get("b1").unwrap().named.as_deref(), Some(WORK));
    }

    /// FORK(browser-tabs) pages keep their own profile, on screen or not.
    #[test]
    fn a_panes_pages_each_open_in_their_own_profile() {
        const WORK: &str = "0F6B1C52-1111-4A6E-9A53-6D6A3C1E0A01";
        let mut content = block::content("b1", "https://a/", Some(WORK));
        let crate::layout::Content::Mod { props, .. } = &mut content else { unreachable!() };
        props["after"] = json!([{ "browser": "b2", "url": "https://b/" }, { "browser": "b3", "url": "https://c/", "profile": "Work" }]);
        let mut m = Model::default();
        m.add_space("sp1", "one", "/", Tab::with_pane("tb1", "", Node::block("p1", content)));
        let found = blocks(&m, &Node::container("root", Axis::Row, vec![]));
        assert_eq!(found.iter().map(|b| (b.browser.as_str(), b.named.as_deref())).collect::<Vec<_>>(), [("b1", Some(WORK)), ("b2", None), ("b3", Some("unknown"))]);
    }

    #[test]
    fn a_held_page_outlives_its_block_until_its_released_or_shown() {
        let old = block("b1", "https://a/", "p1", Some("sp1"));
        let new = block("b2", "https://a/", "p1", Some("sp1"));
        let mut r = Registry::default();
        r.reconcile(&[old.clone()]);
        r.hold("b1");
        assert!(r.reconcile(&[new.clone()]).close.is_empty());
        assert!(r.owned_by("p1", "b2").is_some() && r.owned_by("p1", "b1").is_none(), "the held page doesn't own the pane");
        // Undo: the old page is back as it was, and the new one closes.
        let undo = r.reconcile(&[old.clone()]);
        assert_eq!((undo.open.len(), undo.close), (0, vec!["b2".to_owned()]));
        assert!(r.owned_by("p1", "b1").is_some());
        // Not undone: it closes once released.
        r.hold("b1");
        r.reconcile(&[new.clone()]);
        r.release("b1");
        assert_eq!(r.reconcile(&[new]).close, ["b1"]);
    }

    #[test]
    fn herdr_ids_are_b_and_one_to_nine_digits() {
        for good in ["b1", "b10", "b999999999"] {
            assert!(herdr_id(good), "{good}");
        }
        for bad in ["", "b", "b0", "b07", "b1000000000", "B1", "b1 ", "b-1", "b+1", "side", "b1\u{200b}", "b١"] {
            assert!(!herdr_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn urls_get_a_scheme_and_javascript_is_refused() {
        assert_eq!(normalize_url("https://example.com/x").unwrap(), "https://example.com/x");
        assert_eq!(normalize_url("example.com").unwrap(), "https://example.com");
        assert_eq!(normalize_url("localhost:3000/app").unwrap(), "http://localhost:3000/app");
        assert_eq!(normalize_url("127.0.0.1:8080").unwrap(), "http://127.0.0.1:8080");
        assert_eq!(normalize_url("about:blank").unwrap(), "about:blank");
        assert!(normalize_url("javascript:alert(1)").is_err());
        assert!(normalize_url("JavaScript:alert(1)").is_err());
        assert!(normalize_url("  ").is_err());
        // The one URL gate (agent::allowed_url): local files and privileged pages never open.
        assert_eq!(normalize_url("/tmp/page.html").unwrap_err(), "file pages don't open in Herdr's browser: serve the folder over http (just browser-fixture serves scripts/)");
        for bad in ["file:///etc/hosts", "data:text/html,hi", "chrome://version", "devtools://devtools/x", "view-source:https://a/", "mailto:x@y"] {
            assert!(normalize_url(bad).unwrap_err().starts_with("only http, https and about:blank pages open"), "{bad}");
        }
    }

    #[test]
    fn only_http_and_https_pages_open_in_the_default_browser() {
        assert_eq!(external_url("https://example.com/a?b=1#c").unwrap(), "https://example.com/a?b=1#c");
        assert_eq!(external_url("HTTP://127.0.0.1:8765/").unwrap(), "HTTP://127.0.0.1:8765/");
        for bad in ["about:blank", "", "file:///etc/hosts", "javascript:alert(1)", "data:text/html,hi", "x-apple-helpviewer://a", "-a Calculator", "https://a/ b", "https://a/\nb"] {
            assert!(external_url(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn chromeless_is_active_only_on_trusted_loopback_and_restores_chrome_on_navigation() {
        // The entry's own URL rule, for a block already honored: `blocks`
        // makes none today (`a_chromeless_block_opens_with_full_chrome`).
        let mut r = Registry::default();
        let trusted = Block {
            agent_profile: true,
            chromeless: true,
            ..block("b1", "http://127.0.0.1:48110/session/pi-live", "p1", Some("sp1"))
        };
        let injected_external = Block {
            agent_profile: true,
            chromeless: true,
            ..block("b2", "https://example.com/session/pi-live", "p2", Some("sp1"))
        };
        let regular_local = Block {
            agent_profile: true,
            chromeless: false,
            ..block("b3", "http://127.0.0.1:48110/doc/readme.md", "p3", Some("sp1"))
        };
        r.reconcile(&[trusted.clone(), injected_external, regular_local.clone()]);

        // Trusted loopback with chrome: "none" is chromeless.
        assert!(r.get("b1").unwrap().effective_chromeless());
        assert_eq!(r.get("b1").unwrap().json(false)["chrome"], "none");

        // External URL with chrome: "none" is NEVER chromeless.
        assert!(!r.get("b2").unwrap().effective_chromeless());
        assert_eq!(r.get("b2").unwrap().json(false)["chrome"], "full");

        // Trusted loopback without chrome: "none" keeps full chrome.
        assert!(!r.get("b3").unwrap().effective_chromeless());
        assert_eq!(r.get("b3").unwrap().json(false)["chrome"], "full");

        // Navigating a chromeless pane away from a trusted loopback URL immediately restores chrome.
        assert!(r.page("b1", Page { url: "https://evil.example/".into(), ..Page::default() }));
        assert!(!r.get("b1").unwrap().effective_chromeless());
        assert_eq!(r.get("b1").unwrap().json(false)["chrome"], "full");

        // Navigating to a non-allowlisted loopback path keeps full chrome.
        assert!(r.page("b1", Page { url: "http://127.0.0.1:48110/admin".into(), ..Page::default() }));
        assert!(!r.get("b1").unwrap().effective_chromeless());

        // Navigating back to a trusted loopback /doc/* URL re-enables chromeless.
        assert!(r.page("b1", Page { url: "http://127.0.0.1:48110/doc/plan.md".into(), ..Page::default() }));
        assert!(r.get("b1").unwrap().effective_chromeless());
        assert_eq!(r.get("b1").unwrap().json(false)["chrome"], "none");

        // Editing a layout block after open to flip chromeless on does not strip chrome of an already-open browser.
        let edited = Block { chromeless: true, ..regular_local };
        r.reconcile(&[trusted, edited]);
        assert!(!r.get("b3").unwrap().effective_chromeless());
    }
}
