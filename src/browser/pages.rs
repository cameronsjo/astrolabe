//! FORK(browser-tabs): the pages of one browser block. A block's props name
//! the page on screen (`browser`, `url`, `profile`, as ever), and two optional
//! lists hold the rest in strip order: `before` and `after`, each a list of
//! `{ browser, url, profile? }`. A block with one page has neither list, so it
//! is saved exactly as it was before page tabs, and an app without them shows
//! the page on screen and keeps the lists.
//!
//! Pure data: which pages open, close or sleep is `registry`'s.

use super::block;
use crate::layout::Content;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `profile: "agent"`; anything else (absent, `"person"`) is the person's profile.
pub fn is_agent(profile: Option<&str>) -> bool {
    profile == Some("agent")
}

/// One page of a browser block.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PageRef {
    pub browser: String,
    #[serde(default)]
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

/// A browser block's pages in strip order, and which one is on screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Pages {
    list: Vec<PageRef>,
    shown: usize,
}

impl Pages {
    /// A browser block's pages; None for any other content.
    pub fn read(content: &Content) -> Option<Self> {
        let Content::Mod { name, props } = content else { return None };
        let b = block::of_mod(name, props)?;
        // An agent test browser holds one page, whatever a layout file says:
        // agent access is for a page the person sees.
        if is_agent(b.profile.as_deref()) {
            return Some(Pages { list: vec![PageRef { browser: b.browser, url: b.url, profile: b.profile }], shown: 0 });
        }
        let mut list = side(props, "before", &b.browser);
        let shown = list.len();
        list.push(PageRef { browser: b.browser.clone(), url: b.url, profile: b.profile });
        list.extend(side(props, "after", &b.browser));
        Some(Pages { list, shown })
    }

    /// Saves the pages into a browser block. Its other props stay.
    pub fn write(&self, content: &mut Content) {
        let Content::Mod { props: Value::Object(props), .. } = content else { return };
        let page = self.shown();
        let handle = props.get("handle").or_else(|| props.get("browser")).cloned();
        match handle.filter(|h| h.as_str().is_some_and(|h| !h.is_empty() && h != page.browser)) {
            Some(h) => props.insert("handle".into(), h),
            None => props.remove("handle"),
        };
        props.insert("browser".into(), page.browser.clone().into());
        props.insert("url".into(), page.url.clone().into());
        match &page.profile {
            Some(p) => props.insert("profile".into(), p.clone().into()),
            None => props.remove("profile"),
        };
        for (key, pages) in [("before", &self.list[..self.shown]), ("after", &self.list[self.shown + 1..])] {
            if pages.is_empty() {
                props.remove(key);
            } else {
                // Structs of strings always convert.
                props.insert(key.into(), serde_json::to_value(pages).unwrap_or_default());
            }
        }
    }

    pub fn list(&self) -> &[PageRef] {
        &self.list
    }

    pub fn shown(&self) -> &PageRef {
        &self.list[self.shown]
    }

    /// The place of the page on screen.
    pub fn shown_at(&self) -> usize {
        self.shown
    }

    pub fn position(&self, browser: &str) -> Option<usize> {
        self.list.iter().position(|p| p.browser == browser)
    }

    /// Adds a page at place `at`, on screen when `show`.
    pub fn insert(&mut self, page: PageRef, at: usize, show: bool) {
        let at = at.min(self.list.len());
        self.list.insert(at, page);
        if show {
            self.shown = at;
        } else if at <= self.shown {
            self.shown += 1;
        }
    }

    /// Shows a page; false when the block doesn't hold it.
    pub fn show(&mut self, browser: &str) -> bool {
        let Some(at) = self.position(browser) else { return false };
        self.shown = at;
        true
    }

    /// Shows the page `by` places right (left when negative), wrapping.
    pub fn step(&mut self, by: i64) {
        let len = self.list.len() as i64;
        self.shown = (self.shown as i64 + by.rem_euclid(len)).rem_euclid(len) as usize;
    }

    /// Takes a page out, with the place it had. The page to its right shows
    /// next, else the one to its left. None when the block doesn't hold it, or
    /// holds only it (then the pane is what closes).
    pub fn close(&mut self, browser: &str) -> Option<(PageRef, usize)> {
        let at = self.position(browser).filter(|_| self.list.len() > 1)?;
        let page = self.list.remove(at);
        if at < self.shown || self.shown == self.list.len() {
            self.shown -= 1;
        }
        Some((page, at))
    }

    /// FORK(browser-profiles): takes out every page in the named profile `id`.
    /// False when no other page is left (then the pane is what closes).
    pub fn leave_profile(&mut self, id: &str) -> bool {
        let gone: Vec<String> = self.list.iter().filter(|p| super::profiles::block_store(p.profile.as_deref()).as_deref() == Some(id)).map(|p| p.browser.clone()).collect();
        gone.iter().all(|b| self.close(b).is_some())
    }

    /// Takes a page out of `content` for a block of its own, and saves what is
    /// left. None when it is the block's only page. A handle goes with its page,
    /// so two blocks never share one.
    pub fn take(content: &mut Content, browser: &str) -> Option<PageRef> {
        let mut pages = Pages::read(content)?;
        let (page, _) = pages.close(browser)?;
        pages.write(content);
        if let Content::Mod { props: Value::Object(props), .. } = content
            && props.get("handle").and_then(Value::as_str) == Some(browser)
        {
            props.remove("handle");
        }
        Some(page)
    }

    /// Moves a page to a place in the strip (0 = first). The page on screen stays.
    pub fn move_to(&mut self, browser: &str, to: usize) -> bool {
        let Some(at) = self.position(browser) else { return false };
        let on = self.shown().browser.clone();
        let page = self.list.remove(at);
        self.list.insert(to.min(self.list.len()), page);
        self.show(&on)
    }

    /// Points a page at a new url. False when the block doesn't hold it.
    pub fn set_url(&mut self, browser: &str, url: &str) -> bool {
        let Some(at) = self.position(browser) else { return false };
        self.list[at].url = url.to_owned();
        true
    }

    /// FORK(browser-profiles): puts `page` in `browser`'s place and gives that
    /// one back; None when the block doesn't hold it.
    pub fn replace(&mut self, browser: &str, page: PageRef) -> Option<PageRef> {
        let at = self.position(browser)?;
        Some(std::mem::replace(&mut self.list[at], page))
    }

    /// Cuts every page's url to what the core's copy may hold (`block::mirror_urls`).
    pub fn map_urls(&mut self, cut: impl Fn(&str) -> String) {
        for p in &mut self.list {
            p.url = cut(&p.url);
        }
    }
}

/// Whether a block holds pages beside the one on screen, without reading them.
pub fn has_more(props: &Value) -> bool {
    ["before", "after"].iter().any(|k| props.get(k).and_then(Value::as_array).is_some_and(|l| !l.is_empty()))
}

/// Whether a block holds `browser`, on screen or not.
pub fn holds(content: &Content, browser: &str) -> bool {
    let Some(b) = content_ref(content) else { return false };
    b == browser || matches!(content, Content::Mod { props, .. } if has_more(props)) && Pages::read(content).is_some_and(|p| p.position(browser).is_some())
}

/// Points one of a block's pages at a new url.
pub fn set_url(content: &mut Content, browser: &str, url: &str) {
    if content_ref(content) == Some(browser) {
        block::set_url(content, url);
    } else if let Some(mut pages) = Pages::read(content)
        && pages.set_url(browser, url)
    {
        pages.write(content);
    }
}

fn content_ref(content: &Content) -> Option<&str> {
    block::block_ref(content).map(|b| b.browser)
}

/// The id a browser block's mod copy is made with: the id of the block's first
/// page for as long as the block lives, whichever page is on screen, so showing
/// or closing a page never reloads the copy. `props.handle` keeps it once that
/// page isn't the one on screen.
pub fn handle(content: &Content) -> Option<&str> {
    let Content::Mod { props, .. } = content else { return None };
    let on_screen = content_ref(content)?;
    Some(handle_of(props).unwrap_or(on_screen))
}

/// `props.handle`, where it names one.
pub fn handle_of(props: &Value) -> Option<&str> {
    props.get("handle")?.as_str().filter(|h| !h.is_empty())
}

/// One side of the strip. An entry that can't be read, names a page already in
/// the block, or is on the agent profile is left out: one bad entry never hides the others.
fn side(props: &Value, key: &str, shown: &str) -> Vec<PageRef> {
    let other = if key == "after" { side_ids(props, "before") } else { Vec::new() };
    let mut out: Vec<PageRef> = Vec::new();
    for v in props.get(key).and_then(Value::as_array).into_iter().flatten() {
        // An object only: serde would read a list too, which `profiles::names_a_profile` doesn't.
        let Some(p) = v.as_object().and_then(|_| PageRef::deserialize(v).ok()) else { continue };
        if !p.browser.is_empty() && !is_agent(p.profile.as_deref()) && p.browser != shown && !other.contains(&p.browser.as_str()) && out.iter().all(|q| q.browser != p.browser) {
            out.push(p);
        }
    }
    out
}

fn side_ids<'a>(props: &'a Value, key: &str) -> Vec<&'a str> {
    props.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(|p| p.get("browser")?.as_str()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn page(b: &str) -> PageRef {
        PageRef { browser: b.into(), url: format!("https://{b}.test/"), profile: None }
    }

    fn block_of(ids: &[&str], shown: usize) -> Content {
        let mut c = block::content(ids[0], "", None);
        Pages { list: ids.iter().map(|b| page(b)).collect(), shown }.write(&mut c);
        c
    }

    fn ids(p: &Pages) -> (Vec<&str>, &str) {
        (p.list.iter().map(|p| p.browser.as_str()).collect(), &p.shown().browser)
    }

    #[test]
    fn one_page_is_saved_as_it_always_was() {
        let mut c = block::content("b1", "https://a.test/", Some("agent"));
        let before = c.clone();
        Pages::read(&c).unwrap().write(&mut c);
        assert_eq!(c, before);
    }

    #[test]
    fn pages_round_trip_around_the_one_on_screen() {
        let c = block_of(&["b1", "b2", "b3"], 1);
        let Content::Mod { props, .. } = &c else { unreachable!() };
        assert_eq!(props["browser"], "b2");
        assert_eq!(props["before"], json!([{ "browser": "b1", "url": "https://b1.test/" }]));
        assert_eq!(props["after"], json!([{ "browser": "b3", "url": "https://b3.test/" }]));
        assert_eq!(ids(&Pages::read(&c).unwrap()), (vec!["b1", "b2", "b3"], "b2"));
        assert!(has_more(props));
        assert_eq!(block::block(&c).map(|b| b.browser), Some("b2".into()));
    }

    #[test]
    fn a_page_keeps_its_own_profile_when_another_shows() {
        let mut p = Pages { list: vec![page("b1"), PageRef { profile: Some("work".into()), ..page("b2") }], shown: 1 };
        let mut c = block::content("b1", "", None);
        p.write(&mut c);
        assert_eq!(block::block(&c).unwrap().profile.as_deref(), Some("work"));
        assert!(p.show("b1"));
        p.write(&mut c);
        assert_eq!(block::block(&c).unwrap().profile, None);
        assert_eq!(Pages::read(&c).unwrap().list()[1].profile.as_deref(), Some("work"));
    }

    #[test]
    fn broken_and_repeated_entries_are_left_out() {
        let c = Content::Mod {
            name: block::BROWSER_MOD.into(),
            props: json!({ "browser": "b2", "url": "", "before": [7, { "url": "x" }, { "browser": "" }, { "browser": "b1" }, { "browser": "b1" }, { "browser": "b2" }], "after": [{ "browser": "b1" }, { "browser": "b3" }] }),
        };
        assert_eq!(ids(&Pages::read(&c).unwrap()), (vec!["b1", "b2", "b3"], "b2"));
        let odd = Content::Mod { name: block::BROWSER_MOD.into(), props: json!({ "browser": "b2", "before": "x", "after": {} }) };
        assert_eq!(ids(&Pages::read(&odd).unwrap()), (vec!["b2"], "b2"));
        assert!(Pages::read(&Content::Mod { name: "notes".into(), props: json!({ "browser": "b1" }) }).is_none());
    }

    #[test]
    fn an_agent_page_never_sits_with_others() {
        let of = |props| Pages::read(&Content::Mod { name: block::BROWSER_MOD.into(), props }).unwrap();
        let p = of(json!({ "browser": "b1", "profile": "agent", "after": [{ "browser": "b2" }] }));
        assert_eq!(ids(&p), (vec!["b1"], "b1"));
        let p = of(json!({ "browser": "b1", "before": [{ "browser": "b2", "profile": "agent" }], "after": [{ "browser": "b3" }] }));
        assert_eq!(ids(&p), (vec!["b1", "b3"], "b1"));
    }

    #[test]
    fn a_page_goes_in_at_its_place_and_shows_only_when_asked() {
        let mut p = Pages::read(&block_of(&["b1", "b2"], 0)).unwrap();
        p.insert(page("b3"), 1, true);
        assert_eq!(ids(&p), (vec!["b1", "b3", "b2"], "b3"));
        p.insert(page("b4"), 99, false);
        assert_eq!(ids(&p), (vec!["b1", "b3", "b2", "b4"], "b3"));
        p.insert(page("b5"), 0, false);
        assert_eq!(ids(&p), (vec!["b5", "b1", "b3", "b2", "b4"], "b3"), "a page added before keeps the same one on screen");
    }

    #[test]
    fn closing_shows_the_next_page_then_the_last() {
        let mut p = Pages::read(&block_of(&["b1", "b2", "b3"], 1)).unwrap();
        assert_eq!(p.close("b2").map(|(p, at)| (p.browser, at)), Some(("b2".into(), 1)));
        assert_eq!(ids(&p), (vec!["b1", "b3"], "b3"));
        assert!(p.close("b3").is_some());
        assert_eq!(ids(&p), (vec!["b1"], "b1"));
        assert!(p.close("b1").is_none(), "the last page goes with its pane");
        // Closing another page leaves the one on screen alone.
        let mut p = Pages::read(&block_of(&["b1", "b2", "b3"], 1)).unwrap();
        p.close("b1");
        assert_eq!(ids(&p), (vec!["b2", "b3"], "b2"));
        p.close("b3");
        assert_eq!(ids(&p), (vec!["b2"], "b2"));
        assert!(p.close("nope").is_none());
    }

    #[test]
    fn stepping_wraps_and_moving_keeps_the_page_on_screen() {
        let mut p = Pages::read(&block_of(&["b1", "b2", "b3"], 2)).unwrap();
        p.step(1);
        assert_eq!(p.shown().browser, "b1");
        p.step(-1);
        assert_eq!(p.shown().browser, "b3");
        p.step(i64::MAX); // 1 mod 3
        assert_eq!(p.shown().browser, "b1");
        p.step(-1);
        assert!(p.move_to("b3", 0));
        assert_eq!(ids(&p), (vec!["b3", "b1", "b2"], "b3"));
        assert!(p.move_to("b1", 99));
        assert_eq!(ids(&p), (vec!["b3", "b2", "b1"], "b3"));
        assert!(!p.move_to("nope", 0));
    }

    /// The mod copy's props are its identity: they must not change as pages come and go.
    #[test]
    fn the_mods_copy_stays_the_same_as_pages_change() {
        let mut c = block::content("b1", "https://a.test/", None);
        let seen = |c: &Content| {
            let Content::Mod { name, props } = c else { unreachable!() };
            block::mod_props(name, props)
        };
        let first = seen(&c);
        let mut change = |f: &dyn Fn(&mut Pages)| {
            let mut p = Pages::read(&c).unwrap();
            f(&mut p);
            p.write(&mut c);
            assert_eq!((seen(&c), handle(&c)), (first.clone(), Some("b1")));
        };
        change(&|p| p.insert(PageRef { profile: Some("work".into()), ..page("b2") }, 1, true));
        change(&|p| p.insert(page("b3"), 2, false));
        // The first page closes, then all but one.
        change(&|p| assert!(p.close("b1").is_some()));
        change(&|p| assert!(p.close("b2").is_some()));
        assert_eq!(block::block(&c).unwrap().browser, "b3");
    }

    #[test]
    fn a_page_taken_out_takes_its_handle() {
        let mut c = block_of(&["b1", "b2", "b3"], 1);
        assert_eq!(handle(&c), Some("b1"));
        assert_eq!(Pages::take(&mut c, "b1").map(|p| p.browser), Some("b1".into()));
        assert_eq!((handle(&c), ids(&Pages::read(&c).unwrap()).0), (Some("b2"), vec!["b2", "b3"]));
        assert!(Pages::take(&mut c, "b9").is_none());
        Pages::take(&mut c, "b2");
        assert!(Pages::take(&mut c, "b3").is_none(), "the last page stays");
        assert_eq!(handle(&c), Some("b3"));
    }

    #[test]
    fn a_page_off_screen_is_found_and_follows_its_url() {
        let mut c = block_of(&["b1", "b2"], 0);
        assert!(holds(&c, "b1") && holds(&c, "b2") && !holds(&c, "b3"));
        set_url(&mut c, "b2", "https://new.test/x");
        set_url(&mut c, "b1", "https://one.test/");
        let p = Pages::read(&c).unwrap();
        assert_eq!((p.list()[0].url.as_str(), p.list()[1].url.as_str()), ("https://one.test/", "https://new.test/x"));
        // The core's copy loses the query; the tab document keeps it.
        set_url(&mut c, "b2", "https://new.test/x?code=7#t");
        let mut copy = crate::layout::Node::block("p1", c.clone());
        block::mirror_urls(&mut copy);
        assert_eq!(Pages::read(copy.content().unwrap()).unwrap().list()[1].url, "https://new.test/x");
        assert_eq!(Pages::read(&c).unwrap().list()[1].url, "https://new.test/x?code=7#t");
    }
}
