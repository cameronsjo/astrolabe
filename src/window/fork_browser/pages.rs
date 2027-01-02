//! FORK(browser-tabs): the window's side of a browser pane's pages
//! (`browser::pages`): the `browser.page_*` commands and what mods see.

use super::*;
use crate::browser::pages::{PageRef, Pages};

/// The pages a pane may hold before a page behind the one on screen can add no more.
const UNSEEN_MAX: usize = 50;

/// How many closed pages the window remembers for `browser.page_reopen`.
const CLOSED_MAX: usize = 20;

/// A page closed this run, whole, so it can come back where it was. In memory
/// only: its url never reaches a mod, the socket or a file.
pub(super) struct ClosedPage {
    pane: String,
    at: usize,
    title: String,
    page: PageRef,
}

/// Whether a command is one of this module's.
pub(super) fn is_page_command(name: &str) -> bool {
    name.starts_with("browser.page_")
}

/// FORK(browser-profiles): the control socket opens no page in one of the
/// person's named profiles, beside another or brought back either.
fn may_open_in(person: bool, profile: Option<&str>) -> Result<(), String> {
    if !person && crate::browser::profiles::block_store(profile).is_some() {
        return Err(PROFILES_SOCKET.to_owned());
    }
    Ok(())
}

impl AppWindow {
    fn pages_of(&self, pane: &str) -> Option<Pages> {
        self.model.tab_of(pane)?.root.find(pane)?.content().and_then(Pages::read)
    }

    /// Saves a pane's pages into the tab document.
    fn save_pages(&mut self, pane: &str, pages: &Pages) {
        if let Some(tab) = self.model.tab_of(pane).map(|t| t.id.clone())
            && let Some(n) = self.model.tab_mut(&tab).and_then(|t| t.root.find_mut(pane))
            && let Kind::Block { content } = &mut n.kind
        {
            pages.write(content);
        }
    }

    /// The pane a page command is about, with its pages: `browser`'s, else
    /// `pane`, else the pane of the page the person is on.
    fn page_target(&self, a: &Value) -> Result<(String, Pages), String> {
        let pane = if let Some(b) = Self::arg(a, "browser") {
            self.browser_pane(b).ok_or_else(|| format!("no browser {b:?} in a pane: see `herdr-app ls`"))?
        } else if let Some(p) = Self::owned(a, "pane") {
            p
        } else {
            self.focused_browser().and_then(|b| self.browser_pane(&b)).ok_or("no browser pane is focused: pass browser or pane")?
        };
        let pages = self.pages_of(&pane).ok_or_else(|| format!("pane {pane:?} is not a browser pane"))?;
        let machine = self.model.space_of(&pane).and_then(|s| s.machine.clone());
        self.require_document(machine.as_deref())?;
        Ok((pane, pages))
    }

    /// The `browser.page_*` commands. Returns what `fork_dispatch` does: true
    /// when another command took over and already did what follows a dispatch.
    pub(super) fn page_dispatch(&mut self, name: &str, a: &Value, person: bool, reply: &mut Option<std::sync::mpsc::Sender<Value>>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // Never the focused page in place of one a script meant to name.
        let unnamed = match a.get("browser") {
            Some(Value::String(_)) => None,
            None | Some(Value::Null) if name != "browser.page_close" => None,
            None if person => None,
            None => Some("browser.page_close needs browser on the control socket".to_owned()),
            Some(_) => Some(format!("{name}: browser is an id from `herdr-app ls`")),
        };
        if let Some(e) = unnamed {
            self.answer(Err(e));
            return true;
        }
        // A key pressed on a page that can't have others beside it (a layout block's,
        // an agent test browser's) does what it does everywhere else.
        if person && ["browser", "pane", "url"].iter().all(|k| a.get(*k).is_none()) && let Some(b) = self.focused_browser() {
            let alone = match self.browser_pane(&b).and_then(|p| self.pages_of(&p)) {
                None => true,
                Some(pages) => name == "browser.page_new" && self.may_hold_pages(&pages).is_err(),
            };
            let tab = match name {
                "browser.page_new" => "tab.new",
                "browser.page_close" => "tab.close",
                "browser.page_next" if a.get("by").is_some_and(|v| v.as_i64() == Some(-1) || v.as_str() == Some("-1")) => "tab.prev",
                "browser.page_next" => "tab.next",
                _ => "",
            };
            if alone && tab == "tab.new" {
                // Its launch is made on the way to `dispatch`, so it runs whole.
                let r = self.run_as(tab, json!({}), person, window, cx);
                self.answer(match r.get("error").and_then(Value::as_str) {
                    Some(e) => Err(e.to_owned()),
                    None => Ok(r),
                });
                return true;
            }
            if alone && !tab.is_empty() {
                self.dispatch(tab, &json!({}), person, reply, window, cx);
                return true;
            }
        }
        let (pane, mut pages) = match self.page_target(a) {
            Ok(t) => t,
            Err(e) => {
                self.answer(Err(e));
                return true;
            }
        };
        let r = match name {
            "browser.page_new" => self.new_page(&pane, pages, a, person),
            "browser.page_reopen" => self.reopen_page(&pane, pages, a, person, window, cx),
            "browser.page_show" => {
                let b = Self::arg(a, "browser").unwrap_or_default();
                pages.show(b);
                self.save_pages(&pane, &pages);
                Ok(json!({ "browser": b, "pane": pane }))
            }
            "browser.page_move" => match a.get("index").and_then(Value::as_u64) {
                Some(to) => {
                    let b = Self::arg(a, "browser").unwrap_or_default();
                    pages.move_to(b, usize::try_from(to).unwrap_or(usize::MAX));
                    self.save_pages(&pane, &pages);
                    Ok(json!({ "browser": b, "pane": pane, "index": pages.position(b) }))
                }
                None => Err("browser.page_move needs index (0 is the first)".to_owned()),
            },
            // One page: the key does what it does everywhere else.
            "browser.page_next" => {
                // keys.json's `browser.page_next:-1` gives text.
                let by = match a.get("by") {
                    None | Some(Value::Null) => Some(1),
                    Some(v) => v.as_i64().or_else(|| v.as_str()?.parse().ok()),
                };
                let Some(by) = by else {
                    self.answer(Err("browser.page_next by is a whole number: 1 or -1".into()));
                    return true;
                };
                if pages.list().len() == 1 {
                    self.dispatch(if by < 0 { "tab.prev" } else { "tab.next" }, &json!({}), person, reply, window, cx);
                    return true;
                }
                pages.step(by);
                self.save_pages(&pane, &pages);
                Ok(json!({ "browser": pages.shown().browser, "pane": pane }))
            }
            "browser.page_close" => {
                let named = Self::owned(a, "browser");
                if pages.list().len() == 1 {
                    // A named last page takes its pane; the key closes the tab, as it does everywhere else.
                    match named {
                        Some(_) => self.dispatch("pane.close", &json!({ "pane": pane }), person, reply, window, cx),
                        None => self.dispatch("tab.close", &json!({}), person, reply, window, cx),
                    }
                    return true;
                }
                let b = named.unwrap_or_else(|| pages.shown().browser.clone());
                if self.close_page(&pane, pages, &b) && person {
                    self.offer_undo(&pane, window, cx);
                }
                Ok(json!({ "browser": b, "pane": pane }))
            }
            "browser.page_to_tab" => self.page_to_tab(&pane, a),
            other => Err(format!("unknown command {other:?}")),
        };
        self.answer(r);
        false
    }

    /// Opens a page in a pane, right of the one named (else the one on screen).
    /// It takes that page's profile, so a link stays signed in as its page is.
    fn new_page(&mut self, pane: &str, mut pages: Pages, a: &Value, person: bool) -> Result<Value, String> {
        let focus = match a.get("focus") {
            None | Some(Value::Null) => true,
            Some(Value::Bool(b)) => *b,
            Some(_) => return Err("browser.page_new focus is true or false".into()),
        };
        let from = Self::arg(a, "browser").and_then(|b| pages.position(b)).unwrap_or_else(|| pages.shown_at());
        let profile = pages.list()[from].profile.clone();
        may_open_in(person, profile.as_deref())?;
        self.may_hold_pages(&pages)?;
        let (browser, url) = match self.fork.adopting.take() {
            Some(page) => page,
            None => self.fork.browsers.prepare_open_for(Self::arg(a, "url").unwrap_or("about:blank"), false, &self.model, &self.chrome)?,
        };
        pages.insert(PageRef { browser: browser.clone(), url: url.clone(), profile }, from + 1, focus);
        self.save_pages(pane, &pages);
        Ok(json!({ "browser": browser, "pane": pane, "url": crate::browser::public_url(&url) }))
    }

    /// Gives a page that a link opened its place: right of its opener, or a tab of
    /// its own where the opener's pane can hold only one page. It shows only when its
    /// opener was on screen in its pane, so a page behind others can't come forward.
    /// One that stays behind is asleep like any other there: nothing runs, or asks
    /// for anything, from a page no one has seen. It loads when shown.
    pub(super) fn adopt_page(&mut self, browser: &str, opener: &str, url: String, window: &mut Window, cx: &mut Context<Self>) {
        let pane = self.browser_pane(opener);
        let pages = pane.as_ref().and_then(|p| self.pages_of(p));
        let focus = pages.as_ref().is_none_or(|p| p.shown().browser == opener);
        // A script behind the page on screen can open pages with no one looking.
        if !focus && pages.is_some_and(|p| p.list().len() >= UNSEEN_MAX) {
            tracing::warn!("browser {}: opened too many pages from behind another; this one is dropped", crate::browser::log_safe(opener));
            self.fork.browsers.drop_child(browser);
            return self.fork_after_sync(window, cx); // issues the next id
        }
        // Its sign-ins are its opener's, so with no opener there is no saying whose.
        if !self.fork.browsers.knows(opener) {
            self.fork.browsers.drop_child(browser);
            return self.fork_after_sync(window, cx);
        }
        let profile = self.fork.browsers.named_of(opener);
        self.fork.adopting = Some((browser.to_owned(), url));
        let mut r = self.run_as("browser.page_new", json!({ "browser": opener, "focus": focus }), true, window, cx);
        if self.fork.adopting.is_some() {
            r = self.run_as("browser.open", json!({ "url": "about:blank", "place": "tab", "pane": pane, "focus": focus, "profile": profile.as_deref().unwrap_or("person") }), true, window, cx);
        }
        if let Some(e) = r.get("error") {
            tracing::warn!("browser {}: no place for the page a link opened: {e}", crate::browser::log_safe(opener));
        }
        self.fork.adopting = None;
        // Does nothing to a page that is on screen: that one has its place.
        self.fork.browsers.drop_child(browser);
    }

    /// A link the person ⌘-clicked in `opener`: a page right of it, which stays on
    /// screen. In a tab of its own where the opener is in no pane. Only from the page
    /// on screen, as no one can click in one behind it.
    pub(super) fn open_behind(&mut self, opener: &str, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        // As in `adopt_page`: with no opener there is no saying whose sign-ins to use.
        if !self.fork.browsers.knows(opener) {
            return;
        }
        let r = match self.browser_pane(opener).and_then(|p| self.pages_of(&p)) {
            Some(pages) if pages.shown().browser != opener || pages.list().len() >= UNSEEN_MAX => {
                tracing::warn!("browser {}: a link opened no page: behind another, or too many pages", crate::browser::log_safe(opener));
                return;
            }
            Some(_) => self.run_as("browser.page_new", json!({ "browser": opener, "url": url, "focus": false }), true, window, cx),
            None => {
                let profile = self.fork.browsers.named_of(opener);
                self.run_as("browser.open", json!({ "url": url, "place": "tab", "focus": false, "profile": profile.as_deref().unwrap_or("person") }), true, window, cx)
            }
        };
        if let Some(e) = r.get("error") {
            tracing::warn!("browser {}: no place for the page a link opened: {e}", crate::browser::log_safe(opener));
        }
    }

    /// A page a browser extension asks for: beside the page in use, else a tab of
    /// its own.
    pub(super) fn open_extension_page(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) -> Value {
        let beside = self.focused_browser().filter(|b| self.browser_pane(b).and_then(|p| self.pages_of(&p)).is_some_and(|p| self.may_hold_pages(&p).is_ok()));
        match beside {
            Some(b) => self.run_as("browser.page_new", json!({ "browser": b, "url": url }), true, window, cx),
            None => {
                // FORK(browser-profiles): in the profile of the page the person is on.
                let profile = self.focused_browser().and_then(|b| self.fork.browsers.named_of(&b));
                self.run_as("browser.open", json!({ "url": url, "place": "tab", "profile": profile.as_deref().unwrap_or("person") }), true, window, cx)
            }
        }
    }

    /// `tab.close` from its key or the Close Tab menu item, with a browser pane of several pages focused,
    /// closes the page: the keyboard may be in the address row, and the key must
    /// not take every page of the pane there.
    pub(in crate::window) fn page_key<'a>(&self, name: &'a str, args: &Value) -> &'a str {
        if let Some(close) = self.home_key(name, args) {
            return close; // FORK(astrolabe-home): Home covers the tab
        }
        if let Some(fold) = self.fold_key(name, args) {
            return fold; // FORK(sidebar-strip): the sidebar key folds as its button does
        }
        let page = crate::keys::current(name) == "tab.close"
            && Self::arg(args, "id").is_none()
            && self.focused_browser().and_then(|b| self.browser_pane(&b)).is_some_and(|p| self.holds_several(&p));
        if page { "browser.page_close" } else { name }
    }

    /// An agent test browser keeps one page: agent access is given to a page
    /// the person sees, never to ones behind it.
    fn may_hold_pages(&self, pages: &Pages) -> Result<(), String> {
        let agent = |p: &PageRef| p.profile.as_deref() == Some("agent") || self.fork.browsers.agent_state(&p.browser).is_some();
        if pages.list().iter().any(agent) {
            return Err("an agent test browser holds one page: use browser.open for another".into());
        }
        Ok(())
    }

    /// Closes one of a pane's several pages, keeping it for `browser.page_reopen`.
    /// True when it can come back: an empty page has nothing to bring back.
    fn close_page(&mut self, pane: &str, mut pages: Pages, browser: &str) -> bool {
        let title = self.page_title(browser, &pages);
        let Some((page, at)) = pages.close(browser) else { return false };
        self.save_pages(pane, &pages);
        if matches!(page.url.as_str(), "" | "about:blank") {
            return false;
        }
        let model = &self.model;
        self.fork.closed_pages.retain(|c| model.tab_of(&c.pane).is_some());
        self.fork.closed_pages.push(ClosedPage { pane: pane.to_owned(), at, title, page });
        if self.fork.closed_pages.len() > CLOSED_MAX {
            self.fork.closed_pages.remove(0);
        }
        true
    }

    /// Takes away a page that a link opened and that was only a download, and shows
    /// its opener again. Not one to bring back: that would download it again.
    pub(super) fn drop_download_page(&mut self, browser: &str, opener: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some((pane, mut pages)) = self.browser_pane(browser).and_then(|p| Some((p.clone(), self.pages_of(&p)?))) else { return };
        let shown = pages.shown().browser == browser;
        if pages.close(browser).is_none() {
            self.run_as("pane.close", json!({ "pane": pane }), false, window, cx);
            return;
        }
        if shown {
            pages.show(opener);
        }
        self.save_pages(&pane, &pages);
        self.sync(window, cx);
    }

    /// FORK(browser-profiles): the pane's pages without those in the named
    /// profile `id`; None when that is all of them.
    pub(super) fn pages_outside(&self, pane: &str, id: &str) -> Option<Pages> {
        self.pages_of(pane).and_then(|mut p| p.leave_profile(id).then_some(p))
    }

    /// FORK(browser-profiles): the profile `id` is going: panes keep only the
    /// `pages_outside` it, and none of its closed pages comes back.
    pub(super) fn leave_profile(&mut self, id: &str, stay: &[(String, Pages)]) {
        for (pane, pages) in stay {
            self.save_pages(pane, pages);
        }
        self.fork.closed_pages.retain(|c| crate::browser::profiles::block_store(c.page.profile.as_deref()).as_deref() != Some(id));
    }

    /// FORK(browser-profiles): `url` as a page right of `browser`'s, in one of the
    /// person's profiles (None: Personal), and shows it. The whole url reaches
    /// neither the caller nor an error's words (CAM-2531).
    pub(super) fn add_page_in(&mut self, pane: &str, browser: &str, url: &str, profile: Option<String>) -> Result<Value, String> {
        let mut pages = self.pages_of(pane).ok_or("this browser pane holds no pages")?;
        let at = pages.position(browser).ok_or("that page is closed")?;
        self.may_hold_pages(&pages)?;
        let (new, url) = self.fork.browsers.prepare_open_for(url, false, &self.model, &self.chrome).map_err(|_| "this page's address can't open in another page")?;
        pages.insert(PageRef { browser: new.clone(), url, profile }, at + 1, true);
        self.save_pages(pane, &pages);
        Ok(json!({ "browser": new, "pane": pane }))
    }

    /// Brings back the page last closed in a pane, under a new id: an id is
    /// never given out twice, so one someone still holds can't name another page.
    /// `closed`, its old id, picks another than the last (the toast's).
    fn reopen_page(&mut self, pane: &str, mut pages: Pages, a: &Value, person: bool, window: &mut Window, cx: &mut Context<Self>) -> Result<Value, String> {
        let old = match a.get("closed") {
            None | Some(Value::Null) => None,
            Some(Value::String(b)) => Some(b.as_str()),
            Some(_) => return Err("browser.page_reopen closed is a closed page's id".into()),
        };
        let last = self.fork.closed_pages.iter().rposition(|c| c.pane == pane && old.is_none_or(|b| c.page.browser == b)).ok_or("no closed page to bring back in this pane")?;
        self.may_hold_pages(&pages)?;
        let c = &self.fork.closed_pages[last];
        may_open_in(person, c.page.profile.as_deref())?;
        let (browser, url) = self.fork.browsers.prepare_open_for(&c.page.url, false, &self.model, &self.chrome)?;
        let c = self.fork.closed_pages.remove(last);
        if self.fork.closed_toast.as_ref().is_some_and(|(_, b)| *b == c.page.browser) && let Some((toast, _)) = self.fork.closed_toast.take() {
            self.close_overlay(&toast, window, cx);
        }
        // An empty new page is where the person picked the closed one from: it takes its place.
        let blank = pages.shown().clone();
        pages.insert(PageRef { browser: browser.clone(), url, profile: c.page.profile }, c.at, true);
        if person && blank.url == "about:blank" && self.fork.browsers.is_bare(&blank.browser) {
            pages.close(&blank.browser);
        }
        self.save_pages(pane, &pages);
        Ok(json!({ "browser": browser, "pane": pane }))
    }

    /// Moves a page into an Astrolabe tab of its own, beside its pane's. The page
    /// keeps running.
    fn page_to_tab(&mut self, pane: &str, a: &Value) -> Result<Value, String> {
        let browser = Self::arg(a, "browser").unwrap_or_default();
        let focus = match a.get("focus") {
            None | Some(Value::Null) => None,
            Some(Value::Bool(b)) => Some(*b),
            Some(_) => return Err("browser.page_to_tab focus is true or false".into()),
        };
        let space = self.model.space_of(pane).map(|s| (s.id.clone(), s.machine.clone())).ok_or("this pane is in no space")?;
        let from = self.model.tab_of(pane).map(|t| t.id.clone()).unwrap_or_default();
        let taken = match self.model.tab_mut(&from).and_then(|t| t.root.find_mut(pane)).map(|n| &mut n.kind) {
            Some(Kind::Block { content }) => Pages::take(content, browser),
            _ => None,
        };
        let page = taken.ok_or("this pane has no other page: move its tab instead")?;
        let (tab, new) = (self.model.fresh_id_on("tb", space.1.as_deref()), self.model.fresh_id_on("p", space.1.as_deref()));
        let content = block::content_with_chrome(&page.browser, &page.url, page.profile.as_deref(), None);
        // As `browser.open`: a script never pulls the person out of another space unasked.
        let focus = focus.unwrap_or_else(|| self.caller_pane.is_none() || self.model.active.as_deref() == Some(space.0.as_str()));
        self.add_new_tab(&space.0, Tab::with_pane(&tab, "", Node::block(&new, content)), focus);
        Ok(json!({ "browser": page.browser, "pane": new, "tab": tab }))
    }

    /// Says which page just closed, with a way back for 8 s. One at a time. Where notices go to the system,
    /// none is posted; the pane's new page still offers it.
    fn offer_undo(&mut self, pane: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((old, _)) = self.fork.closed_toast.take() {
            self.close_overlay(&old, window, cx);
        }
        let Some(c) = self.fork.closed_pages.last() else { return };
        let closed = c.page.browser.clone();
        if self.person.notifications == settings::NotificationDelivery::System {
            return;
        }
        let spec = json!({ "kind": "toast", "notification": { "title": format!("Closed {}", c.title), "body": "Click to bring it back", "verb": "Undo",
            "level": "info", "timeout": 8000, "action": { "name": "browser.page_reopen", "args": { "pane": pane, "closed": closed } } } });
        let id = mods::new_overlay_id();
        self.fork.closed_toast = Some((id.clone(), closed));
        self.open_overlay(id, spec, window, cx);
    }

    /// A page's name: its title, else its host.
    fn page_title(&self, browser: &str, pages: &Pages) -> String {
        let info = self.fork.browsers.info(browser, false);
        let of = |k: &str| info.as_ref().and_then(|i| i.get(k)).and_then(Value::as_str).map(crate::browser::title_name).filter(|v| !v.is_empty());
        let title = of("title")
            .or_else(|| if info.is_none() { self.fork.browsers.saved_title(browser) } else { None })
            .or_else(|| of("url"))
            .unwrap_or_else(|| pages.position(browser).map(|i| crate::browser::public_url(&pages.list()[i].url)).unwrap_or_default());
        crate::browser::title_name(&title)
    }

    /// A browser pane's pages for mods, in strip order. Addresses are scheme
    /// and host, as in `browsers()`.
    pub(super) fn pages_json(&self, pane: &Node) -> Value {
        let Some(pages) = pane.content().and_then(Pages::read) else { return json!([]) };
        let shown = pages.shown().browser.as_str();
        pages
            .list()
            .iter()
            .map(|p| {
                let info = self.fork.browsers.info(&p.browser, false);
                let url = info.as_ref().and_then(|i| i["url"].as_str()).map_or_else(|| crate::browser::public_url(&p.url), str::to_owned);
                // FORK(browser-profiles): an open page keeps the store it was made in, whatever the layout says since.
                let profile_id = info.as_ref().map_or_else(|| json!(crate::browser::profiles::block_store(p.profile.as_deref())), |i| i["profile_id"].clone());
                json!({ "browser": p.browser, "title": self.page_title(&p.browser, &pages), "url": url, "profile_id": profile_id,
                    "loading": info.as_ref().is_some_and(|i| i["loading"] == true),
                    "failed": info.as_ref().map(|i| i["failed"].clone()),
                    "asleep": info.is_none() && p.browser != shown, "shown": p.browser == shown })
            })
            .collect()
    }

    /// The names of the pages closed in a pane, last closed first.
    pub(super) fn closed_pages_json(&self, pane: &str) -> Value {
        self.fork.closed_pages.iter().rev().filter(|c| c.pane == pane).map(|c| json!(c.title)).collect()
    }

    /// The pane holding a page, on screen in it or not.
    pub(super) fn browser_pane(&self, browser: &str) -> Option<String> {
        self.model.tabs().flat_map(|t| t.root.walk()).find(|n| n.content().is_some_and(|c| crate::browser::pages::holds(c, browser))).map(|n| n.id.clone())
    }

    /// Whether a browser pane holds more than one page.
    pub(super) fn holds_several(&self, pane: &str) -> bool {
        self.pages_of(pane).is_some_and(|p| p.list().len() > 1)
    }
}

#[cfg(test)]
mod tests {
    use super::{AppWindow, Pages, json};
    use crate::browser::block;
    use crate::layout::{Axis, Kind, Node};
    use crate::window::fork_mods::tests::running_alone;

    #[test]
    fn a_panes_pages_show_move_and_close() {
        crate::window::fork_mods::tests::in_own_process("window::fork_browser::pages::tests", "window_pages_show_move_and_close");
    }

    /// Everything but opening a page, which needs a browser engine.
    #[gpui::test]
    fn window_pages_show_move_and_close(cx: &mut gpui::TestAppContext) {
        if !running_alone("window_pages_show_move_and_close") {
            return;
        }
        let (view, cx) = crate::window::tests::open_window(cx, "unused", "", json!({ "id": "root", "type": "block", "content": { "tab": "active" } }));
        let mut content = block::content("b1", "https://one.test/a?code=1", None);
        if let crate::layout::Content::Mod { props, .. } = &mut content {
            props["after"] = json!([{ "browser": "b2", "url": "https://two.test/b?code=2" }, { "browser": "b3", "url": "https://three.test/" }]);
        }
        let mut tab = crate::model::Tab::with_pane("tb1", "", Node::block("p1", content));
        tab.root.split("p1", Axis::Row, Node::block("p2", block::content("b9", "https://nine.test/", None)), "row".into());
        view.update_in(cx, |this, window, cx| {
            this.model.add_space("sp1", "", "/tmp", tab);
            this.documents.entry(String::new()).or_default().available = true;
            this.model.focus_pane("p1");
            this.sync(window, cx);
        });
        let strip = |this: &AppWindow| {
            let p = this.pages_of("p1").unwrap();
            (p.list().iter().map(|p| p.browser.clone()).collect::<Vec<_>>().join(" "), p.shown().browser.clone())
        };
        let is = |ids: &str, shown: &str| (ids.to_owned(), shown.to_owned());
        view.update_in(cx, |this, window, cx| {
            let mut run = |this: &mut AppWindow, name: &str, args: serde_json::Value| this.run_as(name, args, false, window, cx);
            let node = |this: &AppWindow| this.model.tab_of("p1").unwrap().root.find("p1").unwrap().clone();
            let seen = this.fork_pane_json(&node(this), "tb1", true, false).unwrap();
            assert_eq!(seen["pages"].as_array().map(Vec::len), Some(3));
            assert_eq!(seen["pages"][1], json!({ "browser": "b2", "title": "https://two.test", "url": "https://two.test", "profile_id": null, "loading": false, "failed": null, "asleep": true, "shown": false }));
            assert!(!seen.to_string().contains("code"), "no page's whole address reaches a mod: {seen}");

            run(this, "browser.page_show", json!({ "browser": "b3" }));
            assert_eq!(strip(this), is("b1 b2 b3", "b3"));
            run(this, "browser.page_next", json!({}));
            assert_eq!(strip(this), is("b1 b2 b3", "b1"));
            run(this, "browser.page_next:-1", json!({}));
            assert_eq!(strip(this), is("b1 b2 b3", "b3"));
            let moved = run(this, "browser.page_move", json!({ "browser": "b3", "index": 0 }));
            assert_eq!((moved["index"].as_u64(), strip(this)), (Some(0), is("b3 b1 b2", "b3")));

            // browser.close and the key close one page while others are left.
            run(this, "browser.close", json!({ "browser": "b2" }));
            assert_eq!(strip(this), is("b3 b1", "b3"));
            for args in [json!({}), json!({ "browser": null }), json!({ "browser": 3 })] {
                assert!(run(this, "browser.page_close", args).get("error").is_some(), "a script names the page it closes");
            }
            assert_eq!(strip(this), is("b3 b1", "b3"));
            run(this, "browser.page_close", json!({ "browser": "b3" }));
            assert_eq!(strip(this), is("b1", "b1"));
            let left = this.fork_pane_json(&node(this), "tb1", true, false).unwrap();
            assert_eq!(left["closed_pages"], json!(["https://three.test", "https://two.test"]));
            assert_eq!(left["handle"], "b1");
            // The last page's props are what a one-page block always had.
            let Kind::Block { content: crate::layout::Content::Mod { props, .. } } = &node(this).kind else { unreachable!() };
            assert_eq!(props, &json!({ "browser": "b1", "url": "https://one.test/a?code=1" }));

            // Without an engine nothing comes back, and nothing is lost.
            if !crate::browser::AVAILABLE {
                assert!(run(this, "browser.page_reopen", json!({})).get("error").is_some());
                assert_eq!(this.fork.closed_pages.len(), 2);
            }
            assert!(run(this, "browser.page_reopen", json!({ "pane": "p2" }))["error"].as_str().is_some_and(|e| e.contains("no closed page")));
            for (name, args) in [("browser.page_show", json!({ "browser": "nope" })), ("browser.page_new", json!({ "pane": "nope" })), ("browser.page_move", json!({ "browser": "b1", "index": -1 }))] {
                assert!(run(this, name, args).get("error").is_some(), "{name}");
            }
            // FORK(browser-profiles): the socket opens no page in a named profile.
            if let Some(n) = this.model.tab_mut("tb1").and_then(|t| t.root.find_mut("p2"))
                && let Kind::Block { content } = &mut n.kind
            {
                *content = block::content("b9", "https://nine.test/", Some("0F6B1C52-1111-4A6E-9A53-6D6A3C1E0A01"));
                if let crate::layout::Content::Mod { props, .. } = content {
                    props["after"] = json!([{ "browser": "b10", "url": "https://ten.test/", "profile": "0F6B1C52-1111-4A6E-9A53-6D6A3C1E0A01" }]);
                }
            }
            let p2 = this.model.tab_of("p2").unwrap().root.find("p2").unwrap().clone();
            let profiled = this.fork_pane_json(&p2, "tb1", true, false).unwrap();
            assert_eq!(profiled["pages"][1]["profile_id"], "0F6B1C52-1111-4A6E-9A53-6D6A3C1E0A01", "a page's tab can say whose it is");
            let refused = |r: serde_json::Value| r["error"].as_str().is_some_and(|e| e.contains("browser profiles are refused"));
            assert!(refused(run(this, "browser.page_new", json!({ "pane": "p2", "url": "https://x.test/" }))));
            run(this, "browser.page_close", json!({ "browser": "b10" }));
            assert!(refused(run(this, "browser.page_reopen", json!({ "pane": "p2" }))));
            // A page moved to its own tab leaves the pane, whole.
            run(this, "browser.page_show", json!({ "browser": "b1" }));
            assert!(run(this, "browser.page_to_tab", json!({ "browser": "b1" })).get("error").is_some(), "the only page has nowhere to come from");
            if let Kind::Block { content } = &mut this.model.tab_mut("tb1").unwrap().root.find_mut("p1").unwrap().kind {
                let mut pages = Pages::read(content).unwrap();
                pages.insert(super::PageRef { browser: "b4".into(), url: "https://four.test/x?code=4".into(), profile: Some("0F6B1C52-1111-4A6E-9A53-6D6A3C1E0A01".into()) }, 1, true);
                pages.write(content);
            }
            let moved = run(this, "browser.page_to_tab", json!({ "browser": "b4" }));
            let new = moved["pane"].as_str().unwrap().to_owned();
            assert_eq!((strip(this), this.pages_of(&new).unwrap().shown().url.as_str()), (is("b1", "b1"), "https://four.test/x?code=4"));
            assert_ne!(this.model.tab_of(&new).unwrap().id, "tb1");
            assert_eq!(this.pages_of(&new).unwrap().shown().profile.as_deref(), Some("0F6B1C52-1111-4A6E-9A53-6D6A3C1E0A01"), "in the profile it was in");
            // A page a link opened takes its place beside its opener, as it is.
            this.adopt_page("b7", "b1", "https://seven.test/?t=7".into(), window, cx);
            assert_eq!(strip(this), is("b1 b7", "b7"));
            assert_eq!(this.pages_of("p1").unwrap().shown().url, "https://seven.test/?t=7");
            // Behind the page on screen, it stays behind.
            this.adopt_page("b8", "b1", "https://eight.test/".into(), window, cx);
            assert_eq!((strip(this), this.fork.adopting.is_none()), (is("b1 b8 b7", "b7"), true));
            // A ⌘-clicked link opens behind the page it is in, and never from a page behind others.
            this.open_behind("b1", "https://no.test/", window, cx);
            assert_eq!(strip(this), is("b1 b8 b7", "b7"));
            this.open_behind("b7", "https://yes.test/", window, cx);
            let pages = this.pages_of("p1").unwrap();
            assert_eq!((pages.list().len(), pages.shown().browser.as_str()), (3 + usize::from(crate::browser::AVAILABLE), "b7"));
            if let Some(behind) = pages.list().get(3).map(|p| p.browser.clone()) {
                this.run_as("browser.page_close", json!({ "browser": behind }), false, window, cx);
            }
            assert_eq!(strip(this), is("b1 b8 b7", "b7"));
            // A page behind can't fill the strip.
            for n in 0..super::UNSEEN_MAX + 5 {
                this.adopt_page(&format!("b{}", 1000 + n), "b1", "https://many.test/".into(), window, cx);
            }
            let ids: Vec<String> = this.pages_of("p1").unwrap().list().iter().map(|p| p.browser.clone()).filter(|b| b.len() == 5).collect();
            assert_eq!(ids.len(), super::UNSEEN_MAX - 3);
            for b in ids {
                this.run_as("browser.page_close", json!({ "browser": b }), false, window, cx);
            }
            assert_eq!(strip(this), is("b1 b8 b7", "b7"));
            // An opener in no pane (a layout block's page): a tab of its own. One that is
            // gone, which only an engine can tell: none, as whose sign-ins it has is unknown.
            let tabs = this.model.tabs().count();
            this.adopt_page("b10", "nope", "https://ten.test/".into(), window, cx);
            let opened = !crate::browser::AVAILABLE;
            assert_eq!((this.model.tabs().count(), this.browser_pane("b10").is_some()), (tabs + usize::from(opened), opened));
            // One that was only a download goes, and its opener shows again.
            this.drop_download_page("b7", "b1", window, cx);
            assert_eq!((strip(this), this.fork.closed_pages.iter().any(|c| c.page.browser == "b7")), (is("b1 b8", "b1"), false));
            // An empty page leaves nothing to bring back.
            this.adopt_page("b11", "b1", "about:blank".into(), window, cx);
            this.run_as("browser.page_close", json!({ "browser": "b11" }), false, window, cx);
            assert!(!this.fork.closed_pages.iter().any(|c| c.page.browser == "b11"));
            // An extension's page: beside the page in use only where that pane can hold it.
            this.model.focus_pane("p1");
            let beside = this.open_extension_page("https://ext.test/", window, cx);
            if crate::browser::AVAILABLE {
                assert_eq!(beside["pane"], "p1");
                this.run_as("browser.page_close", json!({ "browser": beside["browser"] }), false, window, cx);
            } else {
                assert!(beside.get("error").is_some());
            }
            // The tab's key closes one page of a pane that has several.
            this.model.focus_pane("p1");
            assert_eq!(this.page_key("tab.close", &json!({})), "browser.page_close");
            assert_eq!(this.page_key("tab.close", &json!({ "id": "tb1" })), "tab.close");
            for b in ["b8"] {
                this.run_as("browser.page_close", json!({ "browser": b }), false, window, cx);
            }
            assert_eq!(this.page_key("tab.close", &json!({})), "tab.close");
            let mut run = |this: &mut AppWindow, name: &str, args: serde_json::Value| this.run_as(name, args, false, window, cx);
            // A named last page takes its pane.
            run(this, "browser.page_close", json!({ "browser": "b1" }));
            assert!(this.model.tab_of("p1").is_none() && this.model.tab_of("p2").is_some());
        });
    }

    #[test]
    fn an_agent_test_browser_holds_one_page() {
        crate::window::fork_mods::tests::in_own_process("window::fork_browser::pages::tests", "window_an_agent_test_browser_holds_one_page");
    }

    #[gpui::test]
    fn window_an_agent_test_browser_holds_one_page(cx: &mut gpui::TestAppContext) {
        if !running_alone("window_an_agent_test_browser_holds_one_page") {
            return;
        }
        let (view, cx) = crate::window::tests::open_window(cx, "unused", "", json!({ "id": "root", "type": "block", "content": { "tab": "active" } }));
        view.update_in(cx, |this, window, cx| {
            this.model.add_space("sp1", "", "/tmp", crate::model::Tab::with_pane("tb1", "", Node::block("p1", block::content("b1", "https://one.test/", Some("agent")))));
            this.documents.entry(String::new()).or_default().available = true;
            this.sync(window, cx);
            let r = this.run_as("browser.page_new", json!({ "pane": "p1", "url": "https://two.test/" }), true, window, cx);
            assert!(r["error"].as_str().is_some_and(|e| e.contains("holds one page")), "{r}");
            assert_eq!(this.pages_of("p1").map(|p: Pages| p.list().len()), Some(1));

            // "Allow agent" that is refused says why, like the dialog's Allow.
            let toasts = |this: &AppWindow| this.overlays.iter().filter(|o| o.kind == crate::window::OverlayKind::Toast).count();
            let before = toasts(this);
            this.allow_agent("nope", window, cx);
            assert_eq!(toasts(this), before + 1);

            // FORK(browser-profiles): the profile menu's New tab, a page right of this one in the chosen profile.
            const WORK: &str = "0F6B1C52-1111-4A6E-9A53-6D6A3C1E0A01";
            let secret = "https://one.test/a?code=1";
            assert!(this.add_page_in("p1", "b1", secret, Some(WORK.into())).is_err_and(|e| e.contains("holds one page")));
            let Kind::Block { content } = &mut this.model.tab_mut("tb1").unwrap().root.find_mut("p1").unwrap().kind else { unreachable!() };
            *content = block::content("b5", secret, None); // a new id: an open page keeps its profile
            if let crate::layout::Content::Mod { props, .. } = content {
                props["after"] = json!([{ "browser": "b2", "url": "https://two.test/" }]);
            }
            let r = this.add_page_in("p1", "b5", secret, Some(WORK.into()));
            assert!(!format!("{r:?}").contains("code"), "the address stays out of the answer: {r:?}");
            let pages = this.pages_of("p1").unwrap();
            if crate::browser::AVAILABLE {
                let new = &pages.list()[1];
                assert_eq!((pages.list().len(), new.url.as_str(), new.profile.as_deref()), (3, secret, Some(WORK)));
                assert_eq!((pages.shown().browser.as_str(), r.unwrap()["browser"].as_str()), (new.browser.as_str(), Some(new.browser.as_str())));
            } else {
                assert!(r.is_err() && pages.list().len() == 2);
            }
        });
    }
}
