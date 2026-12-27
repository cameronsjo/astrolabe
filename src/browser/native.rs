//! Browser panes on macOS with the `browser` feature: the registry decides
//! what is open, runtime.rs drives CEF, view.rs places the native views.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId, ParentElement, Pixels,
    Style, Styled, Window, canvas, div, relative,
};
use serde_json::{Value, json};

use super::agent::{self, Caller, Candidate};
use super::registry::{self, Page, Registry};
use super::{Hand, Look, Responder, Source, Update, emulate, engine, proxy, view};
use crate::layout::Node;
use crate::model::Model;

/// What CEF reports about one browser (main thread, from the pump).
pub enum Event {
    Page { browser: String, page: Page },
    /// CEF says the page got focus: a click into it, or CEF on its own.
    Focused(String),
    CloseAsked(String),
    /// FORK(browser-tabs): a load failed, and there is no page to show.
    Failed { browser: String, url: String, why: &'static str },
    /// FORK(browser-tabs): a link in `opener` opened a new page, already loading
    /// as `browser`, that needs a place.
    Child { browser: String, opener: String, url: String },
    /// FORK(browser-tabs): a page a link opened turned out to be a download, which
    /// goes on in `opener`.
    ChildDownloaded { browser: String, opener: String },
    /// A mouse press on Herdr (outside every page) while a page had the keyboard.
    ClickedHerdr,
    /// A user-visible notification (e.g., download complete or failed).
    Notice { browser: String, title: String, body: String, error: bool },
    /// A WebExtension requested opening a new person-profile browser tab.
    OpenTab { url: String },
    /// FORK(browser-tabs): the person ⌘-clicked a link to `url` in this page.
    OpenBehind { browser: String, url: String },
    /// Loaded person-profile WebExtensions changed; refresh browser pane toolbars.
    ExtensionsChanged,
    /// `browser.markdown`'s converter answered (`markdown.rs`).
    Markdown { browser: String, answer: Result<serde_json::Value, String> },
}

/// How long a `browser.markdown` answer may take before another request may start.
const MARKDOWN_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

pub struct Browsers {
    registry: Registry,
    events: Option<async_channel::Receiver<Event>>,
    /// For the log: who the window last decided has the keyboard (inner
    /// None: Herdr), and who last really had it.
    wanted: Option<Option<String>>,
    holder: Option<Responder>,
    /// Why CEF can't run, shown in every browser block.
    error: Option<String>,
    /// The browser a native agent-access dialog is open for.
    asking: Option<String>,
    /// Where each browser's running `browser.markdown` goes (the answer comes later).
    /// One at a time per browser; an entry older than `MARKDOWN_WAIT` is a lost answer.
    /// With `to: "agent"`, the projects command that starts the agent; then
    /// the caller's `quiet` (no success toast, CAM-3202), optional explicit
    /// output path, and optional control-socket reply waiting for completion.
    markdown_to: std::collections::HashMap<String, MarkdownJob>,
    /// FORK(browser): `<app_home>/browser/` directory for session persistence and provider epoch.
    browser_dir: std::path::PathBuf,
    /// FORK(browser): debounced persisted browser session state (`url`, `zoom`, `profile`).
    session_state: super::persist::SessionState,
    session_saver: super::persist::SessionSaver,
    /// FORK(browser-tabs): titles saved per page since its address last changed (`persist::record`).
    title_saves: std::collections::HashMap<String, u8>,
    /// FORK(browser): restored URLs waiting for `fork_after_sync` to mirror into the tab document.
    restored_urls: Vec<(String, String)>,
    /// FORK(browser): restored zoom levels waiting for engine view readiness.
    pending_zoom: std::collections::HashMap<String, f64>,
    /// FORK(browser): previous process epoch if `provider-epoch.json` predates this run.
    previous_epoch: Option<super::persist::ProviderEpoch>,
    /// FORK(browser-profiles): switched pages still open for Undo.
    switched: Vec<Switched>,
    /// Switches so far, to number them.
    switches: u64,
}

/// FORK(browser-profiles): a page a profile switch replaced.
struct Switched {
    number: u64,
    old: super::pages::PageRef,
    /// The browser that took its place.
    new: String,
}

/// FORK(browser): in-flight `browser.markdown` request state.
struct MarkdownJob {
    scope: super::markdown::Scope,
    to: super::markdown::Target,
    start: Option<String>,
    quiet: bool,
    custom_path: Option<std::path::PathBuf>,
    pending_reply: Option<std::sync::mpsc::Sender<Value>>,
    at: std::time::Instant,
}

impl Browsers {
    /// Like `command("browser.markdown", ...)`, but when `reply` is `Some`
    /// (control socket), validates synchronously and holds `reply` until
    /// `Event::Markdown` finishes so the caller gets `path`, `words`, and `truncated`.
    pub fn markdown_with_reply(
        &mut self,
        browser: &str,
        args: &Value,
        reply: &mut Option<std::sync::mpsc::Sender<Value>>,
    ) -> Result<Value, String> {
        if browser.is_empty() {
            return Err("browser.markdown needs browser (an id from `herdr-app ls`), or a focused browser pane".to_owned());
        }
        if self.registry.get(browser).is_none_or(|e| e.held) {
            return Err(format!("no open browser {browser:?}: see `herdr-app ls`"));
        }
        // What is there now isn't from the address the note would name.
        if self.registry.get(browser).is_some_and(|e| e.covered()) {
            return Err("this page hasn't loaded yet".to_owned());
        }
        let scope = super::markdown::Scope::from_args(args)?;
        let to = super::markdown::Target::from_args(args)?;
        let start = if to == super::markdown::Target::Agent {
            Some(super::markdown::agent_command(args)?)
        } else {
            None
        };
        let quiet = super::quiet_arg("browser.markdown", args)?;
        let raw_path = match args.get("path") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.as_str()),
            Some(_) => return Err("browser.markdown: path must be a string".to_owned()),
        };
        let custom_path = match raw_path {
            None => None,
            Some(p) => {
                if !matches!(to, super::markdown::Target::File | super::markdown::Target::Doc) {
                    return Err(format!("browser.markdown: path is only allowed with to \"file\" or \"doc\", not \"{}\"", to.name()));
                }
                let home = crate::fork::astrolabe::account_home()?;
                super::markdown::resolve_output_path(Some(p), to, &home)?
            }
        };
        // A second request before the first answers would take the first one's page.
        if self.markdown_to.get(browser).is_some_and(|job| job.at.elapsed() < MARKDOWN_WAIT) {
            return Err(format!("browser {browser} is still converting its page to markdown"));
        }
        if let Some(stale) = self.markdown_to.remove(browser)
            && let Some(tx) = stale.pending_reply
        {
            let _ = tx.send(json!({ "error": "browser markdown timed out" }));
        }
        engine::markdown(browser, scope)?;
        let pending_reply = reply.take();
        self.markdown_to.insert(
            browser.to_owned(),
            MarkdownJob { scope, to, start, quiet, custom_path, pending_reply, at: std::time::Instant::now() },
        );
        Ok(json!({ "browser": browser, "scope": scope.name(), "to": to.name(), "started": true }))
    }
}

impl Drop for Browsers {
    fn drop(&mut self) {
        self.flush_session_if_due(true);
    }
}

/// Validates a URL passed to `browser.open` or `browser.navigate`.
/// Keeps `registry::normalize_url` and `agent::allowed_url` unchanged while
/// allowing a single verified local PDF file ONLY on person-profile WebKit panes.
fn normalize_open_url(url: &str, agent_profile: bool) -> Result<String, String> {
    let trimmed = url.trim();
    if trimmed.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("file:")) {
        if agent_profile {
            return Err("local PDF files are disabled on the agent profile".to_owned());
        }
        #[cfg(feature = "browser-webkit")]
        {
            return if super::pdf::allow_local_pdf_open(trimmed, false).is_some() {
                Ok(trimmed.to_owned())
            } else {
                Err("local file URLs are only allowed for a single valid regular .pdf file on the person profile".to_owned())
            };
        }
        #[cfg(not(feature = "browser-webkit"))]
        {
            return Err("local PDF files are only supported on the WebKit engine".to_owned());
        }
    }
    registry::normalize_url(url)
}

fn parse_epoch_u32(raw: &Value, field: &str) -> Result<u32, String> {
    let v = raw
        .as_u64()
        .ok_or_else(|| format!("invalid provider epoch {field}: expected non-negative integer"))?;
    u32::try_from(v).map_err(|_| format!("invalid provider epoch {field}: integer out of range"))
}

fn parse_epoch_u64(raw: &Value, field: &str) -> Result<u64, String> {
    raw.as_u64()
        .ok_or_else(|| format!("invalid provider epoch {field}: expected non-negative integer"))
}

fn parse_attach_epoch_fields(req: &Value) -> Result<(Option<u32>, Option<u64>), String> {
    let epoch_obj = match req.get("epoch").or_else(|| req.get("providerEpoch")) {
        None | Some(Value::Null) => None,
        Some(v) if v.is_object() => Some(v),
        Some(_) => return Err("invalid provider epoch: expected object".to_owned()),
    };
    let pid_val = match epoch_obj.and_then(|e| e.get("pid")).or_else(|| req.get("provider_pid")) {
        Some(v) => Some(parse_epoch_u32(v, "pid")?),
        None => None,
    };
    let ts_val = match epoch_obj
        .and_then(|e| e.get("started_at_ms"))
        .or_else(|| req.get("provider_started_at_ms"))
    {
        Some(v) => Some(parse_epoch_u64(v, "started_at_ms")?),
        None => None,
    };
    Ok((pid_val, ts_val))
}

impl Browsers {
    pub fn new() -> Self {
        let (tx, rx) = async_channel::unbounded();
        engine::set_events(tx);
        let browser_dir = crate::mods::app_dir().join("browser");
        let session_state = super::persist::load_session_state(&browser_dir);
        let previous_epoch = super::persist::load_provider_epoch(&browser_dir)
            .filter(|e| !super::persist::epoch_matches(e, std::process::id(), super::persist::process_started_at_ms()));
        Browsers {
            registry: Registry::default(),
            events: Some(rx),
            wanted: None,
            holder: None,
            error: None,
            asking: None,
            markdown_to: Default::default(),
            browser_dir,
            session_state,
            session_saver: super::persist::SessionSaver::default(),
            title_saves: Default::default(),
            restored_urls: Vec::new(),
            pending_zoom: Default::default(),
            previous_epoch,
            switched: Vec::new(),
            switches: 0,
        }
    }

    fn record_session_entry(&mut self, browser: &str, url: &str, zoom: f64) {
        let Some(entry) = self.registry.get(browser) else { return };
        // A page waiting for Undo is recorded again if it comes back.
        if entry.held {
            return;
        }
        let profile = super::persist::profile_key(entry.agent_profile, entry.named.as_deref());
        // A page still loading reports the old page's title: none until it's done.
        let title = if entry.page.loading { String::new() } else { super::public_title_after(&entry.page.title, url, &entry.prev_url) };
        let candidate = super::persist::SavedBrowser {
            url: url.to_owned(),
            zoom,
            profile: profile.to_owned(),
            title,
        };
        let Some(clean) = super::persist::sanitize_entry(&candidate) else { return };
        if super::persist::record(&mut self.session_state, &mut self.title_saves, browser, clean) {
            self.session_saver.mark_dirty();
        }
    }

    pub fn flush_session_if_due(&mut self, force: bool) {
        let now = std::time::Instant::now();
        let should = if force {
            self.session_saver.is_dirty()
        } else {
            self.session_saver.should_flush(now)
        };
        if !should {
            return;
        }
        if let Err(e) = self.session_saver.flush(&self.browser_dir, &self.session_state, now) {
            tracing::warn!("browser: could not persist session-state.json: {e}");
        }
    }

    pub fn needs_session_flush(&self) -> bool {
        self.session_saver.is_dirty()
    }

    pub fn take_restored_urls(&mut self) -> Vec<(String, String)> {
        std::mem::take(&mut self.restored_urls)
    }

    fn record_epoch(&self) {
        let epoch = super::persist::current_epoch(proxy::active_agent_browsers());
        if let Err(e) = super::persist::save_provider_epoch(&self.browser_dir, &epoch) {
            tracing::warn!("browser: could not persist provider-epoch.json: {e}");
        }
    }

    pub fn check_attach_epoch(&self, req: &Value, wanted: Option<&str>) -> Result<(), String> {
        let (expected_pid, expected_started_at_ms) = parse_attach_epoch_fields(req)?;
        proxy::check_provider_epoch(wanted, expected_pid, expected_started_at_ms)
    }

    pub fn events(&mut self) -> Option<async_channel::Receiver<Event>> {
        self.events.take()
    }

    pub fn apply(&mut self, event: Event) -> Update {
        match event {
            Event::Page { browser, page } => {
                let url = page.url.clone();
                let zoom = page.zoom;
                let moved = self.registry.page(&browser, page);
                if let Some(&restore_zoom) = self.pending_zoom.get(&browser) {
                    if (zoom - restore_zoom).abs() <= 0.5 || engine::set_zoom(&browser, restore_zoom).is_ok() {
                        self.pending_zoom.remove(&browser);
                    }
                }
                if !self.pending_zoom.contains_key(&browser)
                    && let Some(entry) = self.registry.get(&browser)
                {
                    let live_url = entry.page.url.clone();
                    let live_zoom = entry.page.zoom;
                    self.record_session_entry(&browser, &live_url, live_zoom);
                }
                self.flush_session_if_due(false);
                Update { url: moved.then_some(url), browser, ..Update::default() }
            }
            // Only a press in the page makes it the person's choice; CEF also
            // focuses a page it just created, which must not move Herdr's focus
            // (sync_browser_keys then puts the keyboard back where it belongs).
            Event::Focused(browser) if view::clicked(&browser) => {
                tracing::debug!("browser: the person clicked into {browser}", browser = super::log_safe(&browser));
                self.registry.focused(&browser, crate::model::now_ms());
                Update { browser, focused: true, ..Update::default() }
            }
            Event::Focused(browser) => {
                if self.wanted.as_ref().is_some_and(|w| w.as_deref() == Some(browser.as_str())) {
                    tracing::debug!("browser: {browser} got focus (Herdr gave it the keyboard)", browser = super::log_safe(&browser));
                } else {
                    tracing::debug!("browser: {browser} took focus on its own (not a click)", browser = super::log_safe(&browser));
                }
                Update { browser, ..Update::default() }
            }
            Event::CloseAsked(browser) => Update { browser, close: true, ..Update::default() },
            // Where an agent may drive, the page keeps its view, so a toast says it.
            Event::Failed { browser, why, .. } if self.registry.get(&browser).is_some_and(|e| e.agent_access) => {
                Update { browser, notice: Some(("Page failed to load".into(), why.into(), true)), ..Update::default() }
            }
            Event::Failed { browser, url, why } => {
                self.registry.failed(&browser, &url, why);
                let zoom = self.registry.get(&browser).map_or(100.0, |e| e.page.zoom);
                self.record_session_entry(&browser, &url, zoom);
                self.flush_session_if_due(false);
                Update { url: Some(url), browser, ..Update::default() }
            }
            Event::Child { browser, opener, url } => Update { browser, child: Some((opener, url)), ..Update::default() },
            Event::ChildDownloaded { browser, opener } => Update { browser, downloaded_for: Some(opener), ..Update::default() },
            Event::ClickedHerdr => Update { clicked_herdr: true, ..Update::default() },
            Event::Notice { browser, title, body, error } => Update { browser, notice: Some((title, body, error)), ..Update::default() },
            Event::OpenBehind { browser, url } => Update { browser, open_behind: Some(url), ..Update::default() },
            Event::OpenTab { url } => Update { open_tab: Some(url), ..Update::default() },
            Event::ExtensionsChanged => Update::default(),
            // The address in the front matter is Herdr's record of the page.
            Event::Markdown { browser, answer } => {
                use super::markdown::{self, Scope, Target};
                let (scope, to, start, quiet, custom_path, pending_reply) = self
                    .markdown_to
                    .remove(&browser)
                    .map_or((Scope::Main, Target::Copy, None, false, None, None), |j| {
                        (j.scope, j.to, j.start, j.quiet, j.custom_path, j.pending_reply)
                    });
                let url = self.registry.get(&browser).map(|e| e.page.url.clone()).unwrap_or_default();
                let done = markdown::document(answer, &url).and_then(|c| match to {
                    Target::Copy => Ok((c, None)),
                    Target::File | Target::Doc | Target::Agent => {
                        let path = if let Some(explicit) = custom_path {
                            markdown::save_at(&explicit, &c.text)?
                        } else {
                            let home = crate::fork::astrolabe::account_home()?;
                            let dir = markdown::clips_folder(super::prefs::get().clips_folder.as_deref(), &home)?;
                            markdown::save(&dir, &c.title, &c.text)?
                        };
                        Ok((c, Some(path)))
                    }
                });
                let mut u = match done {
                    Ok((c, None)) => {
                        tracing::info!("browser: {} copied as markdown ({} words)", super::log_safe(&browser), c.words);
                        if let Some(tx) = pending_reply {
                            let _ = tx.send(json!({ "browser": browser, "scope": scope.name(), "to": "copy", "words": c.words, "truncated": c.truncated }));
                        }
                        let note = markdown::copied_note(&c);
                        Update { browser, notice: Some(("Copied as markdown".to_owned(), note, false)), copy: Some(c.text), ..Update::default() }
                    }
                    // The projects mod says what it started, or why it couldn't.
                    Ok((c, Some(path))) if start.is_some() => {
                        tracing::info!("browser: {} saved as markdown for a new agent ({} words)", super::log_safe(&browser), c.words);
                        let path = path.to_string_lossy().into_owned();
                        if let Some(tx) = pending_reply {
                            let _ = tx.send(json!({ "browser": browser, "scope": scope.name(), "to": to.name(), "path": path, "words": c.words, "truncated": c.truncated }));
                        }
                        let start = format!("{}:{}", start.unwrap_or_default(), markdown::path_check(&path));
                        Update { browser, agent: Some((start, path)), ..Update::default() }
                    }
                    Ok((c, Some(path))) => {
                        tracing::info!("browser: {} saved as markdown ({} words)", super::log_safe(&browser), c.words);
                        let path_str = path.to_string_lossy().into_owned();
                        if let Some(tx) = pending_reply {
                            let _ = tx.send(json!({ "browser": browser, "scope": scope.name(), "to": to.name(), "path": path_str, "words": c.words, "truncated": c.truncated }));
                        }
                        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        let note = format!("{name} · {}", markdown::copied_note(&c));
                        let open_doc = (to == Target::Doc).then_some(path_str);
                        Update { browser, notice: Some(("Saved to clips".to_owned(), note, false)), open_doc, ..Update::default() }
                    }
                    Err(e) => {
                        tracing::warn!("browser: {} markdown failed: {}", super::log_safe(&browser), super::log_escaped(&e));
                        if let Some(tx) = pending_reply {
                            let _ = tx.send(json!({ "error": e }));
                        }
                        let title = if to == Target::Copy { "Couldn't copy as markdown" } else { "Couldn't save as markdown" };
                        Update { browser, notice: Some((title.to_owned(), e, true)), ..Update::default() }
                    }
                };
                u.notice = super::announced(quiet, u.notice.take());
                u
            }
        }
    }

    /// A new browser's id and its normalized url.
    #[allow(dead_code)]
    pub fn prepare_open(&mut self, url: &str, model: &Model, chrome: &Node) -> Result<(String, String), String> {
        self.prepare_open_for(url, false, model, chrome)
    }

    /// A new browser's id and its normalized url for the requested profile.
    pub fn prepare_open_for(&mut self, url: &str, agent_profile: bool, model: &Model, chrome: &Node) -> Result<(String, String), String> {
        let url = normalize_open_url(url, agent_profile)?;
        let blocks = registry::blocks(model, chrome);
        let handles = registry::handles(model);
        Ok((self.registry.issue(blocks.iter().map(|b| b.browser.as_str()).chain(handles)), url))
    }

    /// FORK(browser-tabs): closes a page a link opened that isn't open in a pane.
    pub fn drop_child(&mut self, browser: &str) {
        if self.registry.get(browser).is_none() {
            engine::drop_child(browser);
        }
    }

    /// Opens browsers for new blocks (and blocks restored from a saved
    /// layout), closes those whose block is gone.
    pub fn reconcile(&mut self, model: &Model, chrome: &Node, window: &mut Window, cx: &mut App) {
        let blocks = registry::blocks(model, chrome);
        // A switched page has nothing to undo into once the page that replaced it is gone.
        let shown = |id: &str| blocks.iter().any(|b| b.browser == id);
        for s in self.switched.extract_if(.., |s| shown(&s.old.browser) || !shown(&s.new)) {
            // A layout from another screen can show the old page again.
            if shown(&s.old.browser) {
                engine::set_held(&s.old.browser, false);
            }
            self.registry.release(&s.old.browser);
        }
        let changes = self.registry.reconcile(&blocks);
        let taken: Vec<&str> = blocks.iter().map(|b| b.browser.as_str()).chain(registry::handles(model)).collect();
        while engine::needs_child_id(&taken) {
            engine::set_child_id(self.registry.issue(taken.iter().copied()));
        }
        let changed_epoch = !changes.close.is_empty() || !changes.open.is_empty();
        for id in &changes.close {
            // Access on with no agent yet is logged off too.
            if proxy::close(id) {
                tracing::info!("{}", super::access_line(false, id, Source::Close));
            }
            engine::close(id);
            super::address::forget(id);
            view::set_keep_drawing(id, false);
            view::remove(id);
            super::element::forget(id);
            self.pending_zoom.remove(id);
            if let Some(job) = self.markdown_to.remove(id)
                && let Some(tx) = job.pending_reply
            {
                let _ = tx.send(json!({ "error": "browser closed before markdown finished" }));
            }
        }
        for id in changes.close.iter().chain(&changes.forget) {
            self.title_saves.remove(id);
            if self.session_state.browsers.remove(id).is_some() {
                self.session_saver.mark_dirty();
            }
        }
        if changes.open.is_empty() {
            if changed_epoch {
                self.record_epoch();
            }
            self.flush_session_if_due(false);
            return;
        }
        if let Err(e) = engine::start(cx) {
            tracing::error!("browser: {e:#}");
            self.error = Some(format!("{e:#}"));
            return;
        }
        let auto_access = super::prefs::get().agent_access == super::prefs::AgentAccessMode::Auto;
        for (id, url) in changes.open {
            let (agent_profile, named) = self.registry.get(&id).map_or((false, None), |e| (e.agent_profile, e.named.clone()));
            let want = super::persist::profile_key(agent_profile, named.as_deref());
            let (restore_url, restore_zoom) = super::persist::resolve_restore(&self.session_state, &id, &url, want);
            if restore_url != url {
                self.registry.page(&id, Page { url: restore_url.clone(), loading: true, ..Page::default() });
                self.restored_urls.push((id.clone(), restore_url.clone()));
            }
            if let Some(z) = restore_zoom {
                self.pending_zoom.insert(id.clone(), z);
            }
            match view::container(&id, window, cx) {
                Ok(parent) => {
                    engine::open(&id, parent, restore_url.clone(), agent_profile, named.as_deref());
                    // Before the first frame, not when its event comes.
                    if engine::unseen(&id) {
                        self.registry.page(&id, Page { url: restore_url, loading: true, unseen: true, ..Page::default() });
                    }
                    if let Some(z) = restore_zoom
                        && engine::set_zoom(&id, z).is_ok()
                    {
                        self.pending_zoom.remove(&id);
                    }
                    if agent_profile && auto_access && !engine::has_local_pdf(&id) {
                        let _ = self.set_agent_access(&id, true, Source::AutoOpen);
                    }
                }
                Err(e) => tracing::error!("browser: no view for {id}: {e:#}", id = super::log_safe(&id)),
            }
        }
        self.record_epoch();
        self.flush_session_if_due(false);
        view::install_monitor();
    }

    /// navigate / back / forward / reload / open_external / devtools / zoom / viewport.
    pub fn command(&mut self, name: &str, browser: &str, args: &Value) -> Result<Value, String> {
        if browser.is_empty() {
            return Err(format!("{name} needs browser (an id from `herdr-app ls`), or a focused browser pane"));
        }
        if self.registry.get(browser).is_none_or(|e| e.held) {
            return Err(format!("no open browser {browser:?}: see `herdr-app ls`"));
        }
        match name {
            "browser.navigate" => {
                let url = args.get("url").and_then(Value::as_str).unwrap_or_default();
                let url = normalize_open_url(url, self.agent_profile(browser))?;
                engine::navigate(browser, &url)?;
                self.registry.retried(browser);
                Ok(json!({ "browser": browser, "url": url }))
            }
            "browser.back" | "browser.forward" => {
                engine::history(browser, if name == "browser.back" { -1 } else { 1 })?;
                self.registry.retried(browser);
                Ok(json!({ "browser": browser }))
            }
            // A page that never came up has nothing to reload: load its address again.
            "browser.reload" if self.registry.get(browser).is_some_and(|e| e.failed.is_some()) => {
                let url = self.registry.get(browser).map(|e| e.page.url.clone()).unwrap_or_default();
                engine::navigate(browser, &url)?;
                self.registry.retried(browser);
                Ok(json!({ "browser": browser }))
            }
            "browser.reload" => engine::reload(browser).map(|()| json!({ "browser": browser })),
            // Herdr's own record of the page's url (the engine's), never one a caller passes.
            "browser.open_external" => {
                let url = self.registry.get(browser).map(|e| e.page.url.clone()).unwrap_or_default();
                let url = registry::external_url(&url)?;
                crate::links::open(&crate::links::Target::Url(url));
                tracing::info!("browser: {} opened in the default browser", super::log_safe(browser));
                Ok(json!({ "browser": browser }))
            }
            "browser.devtools" => {
                let open = args.get("open").and_then(Value::as_bool);
                // `note`: where the engine's inspector opens, if not in a window
                // of its own (WebKit's is Safari's); the window shows it as a toast.
                engine::devtools(browser, open).map(|open| match engine::DEVTOOLS_NOTE.filter(|_| open) {
                    Some(note) => json!({ "browser": browser, "devtools": open, "note": note }),
                    None => json!({ "browser": browser, "devtools": open }),
                })
            }
            "browser.zoom" => {
                let percent = emulate::zoom_target(args, engine::zoom(browser)?)?;
                let now = engine::set_zoom(browser, percent)?;
                if let Some(live_url) = self.registry.get(browser).map(|e| e.page.url.clone()) {
                    self.record_session_entry(browser, &live_url, now);
                    self.flush_session_if_due(false);
                }
                Ok(json!({ "browser": browser, "zoom": emulate::shown(now) }))
            }
            "browser.viewport" => {
                // The reply, like `ls`, says what the engine applies.
                let viewport = emulate::viewport(args)?.map(|v| if engine::VIEWPORT_SIZE_ONLY { emulate::size_only(v) } else { v });
                let shown = viewport.as_ref().map(emulate::Viewport::json);
                engine::set_viewport(browser, viewport)?;
                Ok(json!({ "browser": browser, "viewport": shown }))
            }
            "browser.find" | "browser.print" if self.registry.get(browser).is_some_and(|e| e.covered()) => Err("this page hasn't loaded yet".to_owned()),
            "browser.find" => {
                let req = super::webkit_helpers::parse_find_args(args)?;
                engine::find(browser, &req.query, req.backwards, req.case_sensitive, req.clear)?;
                Ok(json!({ "browser": browser, "query": req.query, "cleared": req.is_clear() }))
            }
            "browser.extension_action" => {
                let req = super::webkit_ext_helpers::parse_extension_action_args(args)?;
                engine::extension_action(browser, req.extension.as_deref())
            }
            "browser.print" => engine::print(browser).map(|()| json!({ "browser": browser })),
            // The answer comes later as `Event::Markdown`: the clipboard and a toast.
            "browser.markdown" => self.markdown_with_reply(browser, args, &mut None),
            other => Err(format!("{other} is not a browser command")),
        }
    }

    /// Whether a browser shows the agent profile (the test profile).
    pub fn agent_profile(&self, browser: &str) -> bool {
        self.registry.get(browser).is_some_and(|e| e.agent_profile)
    }

    /// FORK(browser-profiles): the profile a command's `profile` names, as a
    /// block holds it (None: Personal). Refused where the engine has none.
    pub fn named_profile(&self, wanted: &str) -> Result<Option<String>, String> {
        let list = super::prefs::get().profiles;
        let found = super::profiles::find(&list, wanted)?.map(|p| p.id.clone());
        if found.is_some() && !engine::named_profiles() {
            return Err("named browser profiles need the WebKit engine and macOS 14 or later".to_owned());
        }
        Ok(found)
    }

    /// FORK(browser-profiles): tells the profile menu what there is to pick.
    pub fn share_profiles(&self) {
        super::profiles::share(engine::named_profiles(), &super::prefs::get().profiles);
    }

    /// FORK(browser-profiles): `share_profiles`, for a `settings.json` that just changed.
    pub fn profiles_changed(&self) {
        super::prefs::forget();
        self.share_profiles();
    }

    /// FORK(browser-profiles): counts each profile's sites, for Settings.
    pub fn count_profile_data(&self, cx: &mut App) -> Result<Value, String> {
        if engine::named_profiles() {
            engine::start(cx).map_err(|e| e.to_string())?; // its timers
            engine::count_sites(None);
            super::prefs::get().profiles.into_iter().for_each(|p| engine::count_sites(Some(p.id)));
        }
        Ok(Value::Null)
    }

    /// FORK(browser-profiles): signs a profile out of every site.
    pub fn sign_out_profile(&self, profile: Option<String>, cx: &mut App) -> Result<Value, String> {
        if !engine::named_profiles() {
            return Err(super::profiles::NEEDS_WEBKIT.to_owned());
        }
        engine::start(cx).map_err(|e| e.to_string())?;
        engine::sign_out(profile);
        Ok(Value::Null)
    }

    /// FORK(browser-profiles): the store of a profile that left the list goes
    /// too, and so does any page held for Undo on either side of it.
    pub fn delete_profile_data(&mut self, id: &str, cx: &mut App) {
        let in_it = |registry: &registry::Registry, b: &str| registry.get(b).is_some_and(|e| e.named.as_deref() == Some(id));
        let ended: Vec<u64> = self.switched.iter().filter(|s| in_it(&self.registry, &s.old.browser) || in_it(&self.registry, &s.new)).map(|s| s.number).collect();
        for number in ended {
            self.end_undo(number);
        }
        if !engine::named_profiles() {
            return;
        }
        match engine::start(cx) {
            Ok(()) => engine::delete_profile(id.to_owned()),
            Err(e) => tracing::warn!("browser: a deleted profile's data is still on disk: {e:#}"),
        }
    }

    /// FORK(browser-profiles): the profile called `name`, made if it is new.
    /// None: Personal.
    pub fn new_profile(&self, name: &str) -> Result<Option<String>, String> {
        if !engine::named_profiles() {
            return Err(super::profiles::NEEDS_WEBKIT.to_owned());
        }
        super::profiles::find_or_add(name).map(|p| p.map(|p| p.id))
    }

    /// FORK(browser-tabs): `browser` has a page here still.
    pub fn knows(&self, browser: &str) -> bool {
        self.registry.get(browser).is_some()
    }

    /// FORK(browser-profiles): the named profile `browser`'s page is in; None: Personal.
    pub fn named_of(&self, browser: &str) -> Option<String> {
        self.registry.get(browser).and_then(|e| e.named.clone())
    }

    /// FORK(browser-profiles): the page that replaces `browser`'s when it
    /// switches to `profile`: a new browser at the same address and zoom, since
    /// a page keeps the store it was made with. None: it is in that profile already.
    pub fn prepare_switch(&mut self, browser: &str, profile: Option<String>, model: &Model, chrome: &Node) -> Result<Option<super::pages::PageRef>, String> {
        let e = self.registry.get(browser).filter(|e| !e.held).ok_or_else(|| format!("no open browser {browser:?}: see `herdr-app ls`"))?;
        if e.agent_profile {
            return Err("an agent's test browser keeps its own profile".to_owned());
        }
        if e.named == profile {
            return Ok(None);
        }
        let saved = super::persist::SavedBrowser {
            url: e.page.url.clone(),
            zoom: e.page.zoom,
            profile: super::persist::profile_key(false, profile.as_deref()).to_owned(),
            title: String::new(),
        };
        let blocks = registry::blocks(model, chrome);
        let new = self.registry.issue(blocks.iter().map(|b| b.browser.as_str()).chain(registry::handles(model)));
        let url = saved.url.clone();
        // As after a restart: the new page opens at the zoom saved for it.
        if let Some(clean) = super::persist::sanitize_entry(&saved) {
            self.session_state.browsers.insert(new.clone(), clean);
        }
        Ok(Some(super::pages::PageRef { browser: new, url, profile }))
    }

    /// FORK(browser-profiles): the block now shows `new`; `old` stays open for
    /// Undo. Returns the switch's number, for `end_undo`.
    pub fn switched(&mut self, old: super::pages::PageRef, new: &str) -> u64 {
        self.registry.hold(&old.browser);
        engine::set_held(&old.browser, true);
        if self.session_state.browsers.remove(&old.browser).is_some() {
            self.session_saver.mark_dirty();
        }
        self.switches += 1;
        self.switched.push(Switched { number: self.switches, old, new: new.to_owned() });
        self.switches
    }

    /// FORK(browser-profiles): the page `browser` replaced, if it is still
    /// open, at the address it is on now. The caller's block shows it again.
    pub fn undo_switch(&mut self, browser: &str) -> Option<super::pages::PageRef> {
        let i = self.switched.iter().position(|s| s.new == browser)?;
        let mut old = self.switched.remove(i).old;
        self.registry.release(&old.browser);
        engine::set_held(&old.browser, false);
        if let Some((url, zoom)) = self.registry.get(&old.browser).map(|e| (e.page.url.clone(), e.page.zoom)).filter(|(url, _)| !url.is_empty()) {
            self.record_session_entry(&old.browser, &url, zoom);
            old.url = url;
        }
        Some(old)
    }

    /// FORK(browser-profiles): too late to undo switch `number`; the next
    /// `reconcile` closes its old page.
    pub fn end_undo(&mut self, number: u64) -> bool {
        let Some(i) = self.switched.iter().position(|s| s.number == number) else { return false };
        let old = self.switched.remove(i).old;
        self.registry.release(&old.browser);
        true
    }

    pub fn info(&self, browser: &str, focused: bool) -> Option<Value> {
        self.registry.get(browser).filter(|e| !e.held).map(|e| e.json_with_visible(focused, view::is_visible(&e.browser)))
    }

    /// A page's whole url, from Herdr's own record, for the three Rust-only
    /// uses that need it (CAM-2531): `browser.copy_url`, the address the
    /// window paints (and gives the bar's box, `address::for_bar`), and the same page opened in another profile.
    /// Never handed to another mod, the socket or a log;
    /// `page_url_has_three_callers` pins the callers.
    pub fn page_url(&self, browser: &str) -> Option<String> {
        self.registry.get(browser).map(|e| e.page.url.clone())
    }

    /// FORK(browser-tabs): `Entry::bare`.
    pub fn is_bare(&self, browser: &str) -> bool {
        self.registry.get(browser).is_some_and(|e| e.bare())
    }

    /// FORK(browser-tabs): the saved title of a page that hasn't opened this
    /// run, cut as an open page's is (`public_title_after`).
    pub fn saved_title(&self, browser: &str) -> Option<String> {
        self.session_state.browsers.get(browser).map(|b| b.title.clone()).filter(|t| !t.is_empty())
    }

    pub fn list(&self, focused_pane: Option<&str>) -> Vec<Value> {
        self.registry
            .list()
            .iter()
            .filter(|e| !e.held)
            .map(|e| e.json_with_visible(e.shown && e.pane.is_some() && e.pane.as_deref() == focused_pane, view::is_visible(&e.browser)))
            .collect()
    }

    /// Gives the keyboard to `page` (`super::keyboard_page`), or leaves it
    /// with Herdr when it's None. Compared with who really has it (GPUI's
    /// focus, which AppKit's first responder follows; the window's
    /// first-responder veto keeps a page from taking it on its own). True:
    /// GPUI's focus is on a page that
    /// shouldn't have it, and the window must put it back (`restore_focus`).
    pub fn keys(&mut self, page: Option<&str>, window: &mut Window, cx: &mut App) -> bool {
        if self.wanted.as_ref().map(Option::as_deref) != Some(page) {
            tracing::debug!("browser: the keyboard belongs to {}", page.map_or_else(|| "Herdr".into(), super::log_safe));
            self.wanted = Some(page.map(str::to_owned));
        }
        // Before giving it: the page's own focus request is then allowed.
        view::set_wanted(page);
        let actual = view::responder(window, cx);
        let hand = super::hand(page, &actual);
        if hand != Hand::Keep && actual != Responder::Herdr {
            tracing::debug!("browser: taking the keyboard back from {actual}");
        }
        let (holder, take_back) = match hand {
            Hand::Keep => (actual, false),
            // Not yet created: Herdr holds it meanwhile (not a hidden page),
            // and the next sync tries again.
            Hand::Give(id) if !view::give_keys(id, window, cx) => {
                let take_back = actual != Responder::Herdr;
                (Responder::Herdr, take_back)
            }
            Hand::Give(id) => {
                engine::set_focus(id);
                (Responder::Page(id.to_owned()), false)
            }
            Hand::TakeBack => (Responder::Herdr, true),
        };
        if self.holder.as_ref() != Some(&holder) {
            tracing::debug!("browser: {holder} has the keyboard");
            self.holder = Some(holder);
        }
        take_back
    }

    /// Whether GPUI's focus is on a page's native view.
    pub fn is_page_focus(&self, focus: &gpui::FocusHandle, cx: &App) -> bool {
        view::page_of_focus(focus, cx).is_some()
    }

    /// Whether an open browser is currently running chromeless (requested
    /// `chrome: "none"` AND its live URL is a trusted loopback Astrolabe URL).
    pub fn is_chromeless(&self, browser: &str) -> Option<bool> {
        self.registry.get(browser).map(registry::Entry::effective_chromeless)
    }

    /// Whether at least one person-profile WebExtension is loaded.
    pub fn has_loaded_extensions(&self) -> bool {
        engine::has_loaded_extensions()
    }

    /// An agent-profile browser's (access on, last attaching terminal).
    /// None: no such browser, or the person's profile.
    pub fn agent_state(&self, browser: &str) -> Option<(bool, Option<String>)> {
        self.registry.get(browser).filter(|e| e.agent_profile).map(|e| (e.agent_access, e.last_agent.clone()))
    }

    /// The browsers with agent access on, with their last attaching terminal.
    pub fn agents_on(&self) -> Vec<(String, Option<String>)> {
        self.registry.list().iter().filter(|e| e.agent_profile && e.agent_access).map(|e| (e.browser.clone(), e.last_agent.clone())).collect()
    }

    /// Agent access on or off (`agent::may_set_access`: on only from the
    /// pane's own control). Off ends the agent's token and connection; the
    /// connection's end reopens the page (engine::agent_gone).
    pub fn set_agent_access(&mut self, browser: &str, on: bool, from: Source) -> Result<(), String> {
        agent::may_set_access_with_mode(on, from, super::prefs::get().agent_access).map_err(str::to_owned)?;
        let e = self.registry.get(browser).ok_or_else(|| format!("no open browser {browser:?}: see `herdr-app ls`"))?;
        if on {
            if engine::has_local_pdf(browser) || e.page.url.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("file:")) {
                return Err("agent access is refused while a browser pane holds a local PDF".to_owned());
            }
            agent::needs_agent_profile(e.agent_profile).map_err(str::to_owned)?;
        }
        self.registry.set_access(browser, on);
        proxy::set_access(browser, on);
        view::set_keep_drawing(browser, on);
        if !on {
            proxy::revoke(browser);
        }
        self.record_epoch();
        tracing::info!("{}", super::access_line(on, browser, from));
        Ok(())
    }

    /// The caller's browser and a token url for it (`{ attach }` on the
    /// control socket). `tab_of`: a pane's tab.
    /// `check`: the same choice and checks, no token (`herdr.check`).
    pub fn attach(&mut self, terminal: &str, space: &str, tab: &str, wanted: Option<&str>, check: bool, tab_of: &dyn Fn(&str) -> Option<String>) -> Result<Value, String> {
        let entries: Vec<(&registry::Entry, Option<String>)> =
            self.registry.list().iter().map(|e| (e, e.pane.as_deref().and_then(tab_of))).collect();
        let candidates: Vec<Candidate> = entries
            .iter()
            .map(|(e, t)| Candidate {
                browser: &e.browser,
                space: e.space.as_deref(),
                tab: t.as_deref(),
                focused_at: e.focused_at,
                agent_profile: e.agent_profile,
                access: e.agent_access,
            })
            .collect();
        let (browser, how) = match agent::select(&Caller { space, tab, wanted }, &candidates) {
            Ok(chosen) => chosen,
            Err(e) => {
                if let (Some(w), Some(prev)) = (wanted, &self.previous_epoch)
                    && prev.active_agent_browsers.iter().any(|b| b == w)
                {
                    return Err(super::persist::restarted_message(Some(w), prev));
                }
                return Err(e);
            }
        };
        let chosen = candidates.iter().find(|c| c.browser == browser).ok_or("the browser went away")?;
        agent::ready(chosen)?;
        if engine::has_local_pdf(browser) {
            return Err("agent access is refused while a browser pane holds a local PDF".to_owned());
        }
        let (browser, pane, space) = (browser.to_owned(), entries.iter().find(|(e, _)| e.browser == browser).and_then(|(e, _)| e.pane.clone()), chosen.space.map(str::to_owned));
        let epoch = json!({
            "pid": std::process::id(),
            "started_at_ms": super::persist::process_started_at_ms(),
        });
        if check {
            return Ok(json!({ "browser": browser, "pane": pane, "space": space, "selection": how, "epoch": epoch }));
        }
        let url = proxy::attach(&browser)?;
        self.registry.attached(&browser, terminal);
        self.record_epoch();
        Ok(json!({ "cdpUrl": url, "browser": browser, "pane": pane, "space": space, "selection": how, "epoch": epoch }))
    }

    /// The native dialog for "Allow agent…" on `browser`, if it may open now
    /// (`agent::may_ask`: the app active, no other dialog open; an open
    /// agent-profile browser). Marks it open until `answer`.
    pub fn ask(&mut self, browser: &str) -> Result<super::Ask, String> {
        agent::may_ask(super::confirm::app_active(), self.asking.as_deref()).map_err(str::to_owned)?;
        let e = self.registry.get(browser).ok_or_else(|| format!("no open browser {browser:?}"))?;
        if engine::has_local_pdf(browser) {
            return Err("agent access is refused while a browser pane holds a local PDF".to_owned());
        }
        agent::needs_agent_profile(e.agent_profile).map_err(str::to_owned)?;
        let site = agent::site(&e.page.url);
        let (title, body) = agent::consent_text(browser, &site).map_err(str::to_owned)?;
        self.asking = Some(browser.to_owned());
        Ok(super::Ask { browser: browser.to_owned(), site, title, body })
    }

    /// The dialog's reply: access turns on only if `agent::turns_access_on`
    /// says so, for a browser still open on the agent profile at the site
    /// the dialog named. Ok(true): it is on now. Every refusal is logged.
    /// The check reads the registry, which page events update through the
    /// window's event channel; this runs as the dialog returns, before any
    /// event from while it was open is applied, so a navigation during the
    /// dialog isn't seen here (`docs/browser-dev.md` says so).
    pub fn answer(&mut self, ask: &super::Ask, reply: super::Reply) -> Result<bool, String> {
        self.asking = None;
        let b = &ask.browser;
        let unchanged = self.registry.get(b).is_some_and(|e| e.agent_profile && agent::site(&e.page.url) == ask.site);
        if let Err(why) = agent::turns_access_on(&reply, unchanged) {
            tracing::info!("browser: agent access stays off browser={}: {why}", super::log_safe(b));
            return Ok(false);
        }
        self.set_agent_access(b, true, Source::NativeConfirm)?;
        Ok(true)
    }

    pub fn set_bindings(&mut self, bindings: Vec<(String, String)>) {
        view::set_bindings(bindings);
    }

    /// Whether the `browser-prototype` mod draws this block
    /// (`super::element`): the browser runs, and this block owns the page or
    /// it is about to open here. Otherwise the window draws [`Self::element`]
    /// (an error, another block owns the page, an id that can't open).
    pub fn drawn_by_mod(&self, node: &str, browser: &str) -> bool {
        self.error.is_none()
            && match self.registry.owned_by(node, browser) {
                Some(_) => true,
                None => self.registry.get(browser).is_none() && registry::herdr_id(browser),
            }
    }

    /// Whether this block owns the open page, so its frame places the page.
    pub fn owns(&self, node: &str, browser: &str) -> bool {
        self.registry.owned_by(node, browser).is_some()
    }

    /// What a browser block shows when the mod doesn't draw it
    /// ([`Self::drawn_by_mod`]): why the page isn't there, on the theme's
    /// `surface`. The page itself never shows here, and its address shows as
    /// scheme and host: `herdr-app shot` gives this to any control client.
    pub fn element(&self, node: &str, browser: &str, url: &str, look: Look) -> AnyElement {
        let owner = self.registry.owned_by(node, browser);
        let (title, note) = match (&self.error, owner) {
            (Some(e), _) => (None, format!("The browser can't start: {e}")),
            (None, Some(registry::Entry { failed: Some(why), page, .. })) => (Some((*why).to_owned()), super::public_url(&page.url)),
            (None, Some(e)) => page_text(&e.page.url, &e.page.title, &e.prev_url, e.page.loading),
            (None, None) if self.registry.get(browser).is_some() => (None, format!("Browser {browser} shows in another block.")),
            // An agent-profile block whose id isn't shaped like Herdr's (`registry::blocks`).
            (None, None) if !registry::herdr_id(browser) => (None, "This browser doesn't open: an agent-profile browser needs an id shaped like Herdr's (b and 1-9 digits: b1, b2, …).".to_owned()),
            (None, None) => (None, opening(url)),
        };
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_1()
            .p_4()
            .overflow_hidden()
            .bg(look.surface)
            .when_some(title, |d, t| d.text_color(look.text).child(t))
            .child(div().text_color(look.dim).child(note))
            .into_any_element()
    }

    /// Painted after everything else: drops this frame's `nativeView`
    /// reports no block took, and records which page addresses the frame
    /// painted (`address::end_frame`, which the shot check reads).
    pub fn frame_end(&self) -> Option<AnyElement> {
        Some(
            canvas(|_, _, _| {}, |_, _, _, _| {
                super::element::end_frame();
                super::address::end_frame();
            })
            .absolute()
            .size_0()
            .into_any_element(),
        )
    }
}

/// The placeholder's title and note for the page a block owns: the address
/// as scheme and host, the title cut of url pieces, the previous page's too
/// (`herdr-app shot` renders this for any control client; CAM-2398).
fn page_text(url: &str, title: &str, previous: &str, loading: bool) -> (Option<String>, String) {
    if loading {
        return (None, opening(url));
    }
    (Some(super::public_title_after(title, url, previous)).filter(|t| !t.is_empty()), super::public_url(url))
}

/// The placeholder's note for a page still opening: its address as scheme and host.
fn opening(url: &str) -> String {
    format!("Opening {}", super::public_url(url))
}

#[cfg(test)]
mod placeholder_tests {
    use super::{opening, page_text};

    #[test]
    fn the_placeholder_shows_only_the_host_and_a_cut_title() {
        let url = "https://a.test/dl/MADEUPPATHTOKEN0001?code=MADEUPQUERYVALUE01";
        assert_eq!(opening(url), "Opening https://a.test");
        assert_eq!(page_text(url, "", "", true), (None, "Opening https://a.test".to_owned()));
        assert_eq!(page_text(url, "Download MADEUPPATHTOKEN0001", "", false), (Some("Download ".to_owned()), "https://a.test".to_owned()));
        // A stale title from the page before the move.
        assert_eq!(page_text("https://b.test/", "Sign in MADEUPPATHTOKEN0001", url, false), (Some("Sign in ".to_owned()), "https://b.test".to_owned()));
        // An untitled page, titled with its url: the host.
        assert_eq!(page_text(url, "a.test/dl/MADEUPPATHTOKEN0001", "", false), (Some("a.test".to_owned()), "https://a.test".to_owned()));
    }

    #[test]
    fn normalize_open_url_handles_multibyte_utf8_at_byte_5() {
        for input in ["€€", "ééé", "  €€  ", "  ééé"] {
            for agent_profile in [false, true] {
                let res = super::normalize_open_url(input, agent_profile);
                assert!(!res.as_ref().is_err_and(|e| e.contains("local PDF")), "misclassified {input:?}: {res:?}");
            }
        }
        let err = super::normalize_open_url("file:///tmp/sample.pdf", true).unwrap_err();
        assert!(err.contains("agent profile"), "{err}");
    }

    #[test]
    fn parse_attach_epoch_fields_rejects_malformed_and_overflowing_values() {
        use serde_json::json;

        assert_eq!(super::parse_attach_epoch_fields(&json!({})).unwrap(), (None, None));
        assert_eq!(super::parse_attach_epoch_fields(&json!({ "epoch": null })).unwrap(), (None, None));
        assert_eq!(
            super::parse_attach_epoch_fields(&json!({ "epoch": { "pid": 42, "started_at_ms": 1234 } })).unwrap(),
            (Some(42), Some(1234))
        );
        assert_eq!(
            super::parse_attach_epoch_fields(&json!({ "epoch": { "pid": u32::MAX } })).unwrap(),
            (Some(u32::MAX), None)
        );
        assert_eq!(
            super::parse_attach_epoch_fields(&json!({ "providerEpoch": { "pid": 7, "started_at_ms": 99 } })).unwrap(),
            (Some(7), Some(99))
        );

        let rejected = [
            json!({ "epoch": "bad" }),
            json!({ "epoch": { "pid": 999_999_999_999_u64 } }),
            json!({ "epoch": { "pid": "bad" } }),
            json!({ "epoch": { "pid": -1 } }),
            json!({ "epoch": { "pid": null } }),
            json!({ "epoch": { "started_at_ms": "bad" } }),
            json!({ "epoch": { "started_at_ms": -1 } }),
            json!({ "provider_pid": 999_999_999_999_u64 }),
            json!({ "provider_started_at_ms": "bad" }),
        ];
        for req in rejected {
            assert!(super::parse_attach_epoch_fields(&req).is_err(), "must reject {req}");
        }
    }
}

/// A browser block's page, painted every frame after its mod: it shows where
/// the mod's `nativeView` says, inside the block (`element::spot`), or
/// fills the block when `whole` (the mod didn't load). `surface` shows for
/// the frame or two the page takes to catch up when the block moves.
/// Not painted in a frame, the page hides.
pub fn page(browser: &str, whole: bool, surface: Hsla) -> Option<AnyElement> {
    Some(div().absolute().inset_0().child(PageSlot { id: browser.to_owned(), whole, surface }).into_any_element())
}

/// Fills its parent; shows the page's native view at the spot inside it.
struct PageSlot {
    id: String,
    whole: bool,
    surface: Hsla,
}

impl Element for PageSlot {
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    /// The spot comes from this frame's reports, which the mod's
    /// `nativeView` makes while it prepaints (before this, its sibling), or
    /// from the last one when the mod's paint is reused.
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let spot = if self.whole { Some(bounds) } else { super::element::spot(super::element::Kind::Browser, &self.id, bounds) }?;
        let native = view::native_with_surface(&self.id, self.surface, cx)?;
        view::fit(&self.id, spot.size);
        let mut element = native.into_any_element();
        element.prepaint_as_root(spot.origin, spot.size.map(AvailableSpace::Definite), window, cx);
        Some(element)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        element: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(element) = element {
            element.paint(window, cx);
        }
    }
}
