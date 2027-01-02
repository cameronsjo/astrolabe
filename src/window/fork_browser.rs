//! FORK(browser): the browser pane's part of the window. Everything the fork
//! adds to `AppWindow` lives here, so `src/window.rs` carries only one-line
//! `FORK(browser)` call sites and upstream merges touch as little as possible
//! (`CLAUDE.md` § Merge-friendly by construction). A child module sees the
//! window's private fields and methods.

use super::*;
use crate::browser::block::{self, BrowserNode};
use gpui_base::input::{Input, InputEditorStyle, InputEvent, InputState};

/// FORK(browser-tabs): the pages a browser pane holds.
mod pages;

/// FORK(web-links): how long a link waits for the tabs at launch (20 s), and between looks.
const LAYOUT_LOOKS: usize = 200;
const LAYOUT_LOOK: std::time::Duration = std::time::Duration::from_millis(100);

/// The height of an agent browser's header (`AppWindow::agent_bar`).
const AGENT_HEADER: f32 = 26.0;

/// The height of a person-profile browser's inline find / extension strip
/// (`AppWindow::person_bar`), rendered strictly above the `WKWebView`.
const PERSON_HEADER: f32 = 28.0;

/// The height of a chromeless trusted loopback pane's slim native header strip
/// (`AppWindow::fork_chromeless_header`): tall enough to house the 18px
/// `pane_grip` strictly above the native webview (`(24 - 18) / 2 = 3px` top
/// margin, `21px < 24px`) so the hover grip never sits over the page, and
/// giving right-click access to Herdr's native pane context menu.
const CHROMELESS_HEADER: f32 = 24.0;

/// The window's browser state: one field on `AppWindow` (`fork`).
pub(super) struct ForkBrowser {
    /// Browser blocks' pages (`browser/`): placeholders where browsers aren't built in.
    pub(super) browsers: crate::browser::Browsers,
    /// The layout block's page the person clicked into (a browser id): it
    /// keeps the keyboard while it shows, until focus moves on purpose.
    layout_page: Option<String>,
    /// A Herdr control the person pressed and that took GPUI focus (a layout
    /// mod's input, a floating terminal): while it keeps that focus, it keeps
    /// the keyboard from the focused pane's page.
    control_focus: Option<FocusHandle>,
    /// keys.json's bindings as `(section, keys, action)`, from the last file
    /// that loaded: the key monitor's source while a page has the keyboard.
    #[cfg(all(target_os = "macos", feature = "browser-pane"))]
    page_keys: Vec<(String, String, String)>,
    /// Local terminals this app has labeled as its own this run
    /// (`fork_claim_terminals`): each once, so two apps on one core don't
    /// take a terminal back and forth.
    #[cfg(all(target_os = "macos", feature = "browser-pane"))]
    claimed: std::collections::HashSet<String>,
    /// When each terminal's last `terminal.label` write failed, so a retry
    /// waits `agent::LABEL_RETRY` rather than every listing tick.
    #[cfg(all(target_os = "macos", feature = "browser-pane"))]
    label_failed: std::collections::HashMap<String, std::time::Instant>,
    /// When this app last asked whether the apps that took its terminals
    /// still serve their sockets (`agent::taken_by_others`).
    #[cfg(all(target_os = "macos", feature = "browser-pane"))]
    taken_checked: Option<std::time::Instant>,
    /// Whether the shipped `browser-prototype` mod was edited (its files
    /// differ from `installed.json`'s record): then the window draws browser
    /// blocks itself and places the page whole, so an edited mod can't draw
    /// over a page's area until the next start moves it aside
    /// (cameronsjo/herdr-app#43). Read at start and when its files change.
    prototype_edited: bool,
    /// Whether the Astrolabe review modal was open in this window at the
    /// last render: a change syncs the keyboard (`fork_astrolabe_layer`).
    modal_open: bool,
    /// FORK(text-menu): the slot of the terminal view whose menu opened last.
    pub(super) pressed_terminal: Option<String>,
    /// FORK(row-picks): what `agent.dismiss` last put away on each terminal, for its `undo`.
    pub(super) dismissals: HashMap<String, fork_attention::Dismissed>,
    /// FORK(scenes): what each tab's scene is, and what can be taken back.
    pub(super) scenes: fork_scenes::Scenes,
    /// Inline `Cmd+F` browser find-bar state.
    find_state: FindBarState,
    /// Shared GPUI input state for the inline `Cmd+F` browser find bar.
    find_input: Option<Entity<InputState>>,
    /// Whether a debounced `session-state.json` flush timer is already queued.
    #[cfg(all(target_os = "macos", feature = "browser-pane"))]
    session_flush_scheduled: bool,
    /// FORK(browser-tabs): pages closed this run, last closed last.
    closed_pages: Vec<pages::ClosedPage>,
    /// FORK(browser-tabs): the page a link opened, while `adopt_page` places it: the
    /// next page opened is this one, not a new one.
    adopting: Option<(String, String)>,
    /// FORK(browser-tabs): the toast offering one back, and that page's old id.
    closed_toast: Option<(String, String)>,
}

impl ForkBrowser {
    pub(super) fn new() -> Self {
        Self {
            dismissals: HashMap::new(),
            scenes: Default::default(),
            browsers: crate::browser::Browsers::new(),
            layout_page: None,
            control_focus: None,
            #[cfg(all(target_os = "macos", feature = "browser-pane"))]
            page_keys: Vec::new(),
            #[cfg(all(target_os = "macos", feature = "browser-pane"))]
            claimed: Default::default(),
            #[cfg(all(target_os = "macos", feature = "browser-pane"))]
            label_failed: Default::default(),
            #[cfg(all(target_os = "macos", feature = "browser-pane"))]
            taken_checked: None,
            prototype_edited: prototype_edited(),
            modal_open: false,
            pressed_terminal: None,
            find_state: FindBarState::default(),
            find_input: None,
            #[cfg(all(target_os = "macos", feature = "browser-pane"))]
            session_flush_scheduled: false,
            closed_pages: Vec::new(),
            closed_toast: None,
            adopting: None,
        }
    }
}

/// Action resolved from a keystroke pressed inside the inline `Cmd+F` find bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FindBarKey {
    Dismiss,
    Next,
    Previous,
    Ignore,
}

/// Classifies a keystroke pressed inside the inline `Cmd+F` browser find bar:
/// - `Escape` dismisses the bar and restores focus
/// - `Enter` / `Return` steps forward (`Next`)
/// - `Shift+Enter` / `Shift+Return` steps backward (`Previous`)
pub(super) fn classify_find_bar_key(key: &str, shift: bool) -> FindBarKey {
    match key.to_ascii_lowercase().as_str() {
        "escape" => FindBarKey::Dismiss,
        "enter" | "return" if shift => FindBarKey::Previous,
        "enter" | "return" => FindBarKey::Next,
        _ => FindBarKey::Ignore,
    }
}

/// Builds the JSON payload sent to `browser.find` for an inline find-bar query or step.
pub(super) fn find_bar_command_args(query: &str, backwards: Option<bool>) -> Value {
    if query.is_empty() {
        return json!({ "clear": true });
    }
    match backwards {
        Some(back) => json!({ "query": query, "backwards": back }),
        None => json!({ "query": query }),
    }
}

/// Pure focus-transition state for the inline `Cmd+F` browser find bar.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct FindBarState {
    pub(super) active_browser: Option<String>,
    pub(super) previous_focus_was_page: bool,
}

impl FindBarState {
    pub(super) fn open(&mut self, browser: &str, was_page_focused: bool) {
        if self.active_browser.as_deref() != Some(browser) {
            self.previous_focus_was_page = was_page_focused;
        }
        self.active_browser = Some(browser.to_owned());
    }

    pub(super) fn dismiss(&mut self) -> (Option<String>, bool) {
        let browser = self.active_browser.take();
        let restore_page = std::mem::take(&mut self.previous_focus_was_page);
        (browser, restore_page)
    }

    pub(super) fn is_open_for(&self, browser: &str) -> bool {
        self.active_browser.as_deref() == Some(browser)
    }
}

/// Whether dismissing the inline find bar should call `restore_focus`:
/// - always when `find_input` itself holds focus;
/// - also when the browser page originally held focus (`restore_page`), focus
///   has not moved to another control, overlay, or pane (`!other_focused`), and
///   the same browser pane is still active (`same_browser`), such as when
///   dismissing from a find-bar button.
pub(super) fn should_restore_find_focus(find_focused: bool, restore_page: bool, other_focused: bool, same_browser: bool) -> bool {
    find_focused || (restore_page && !other_focused && same_browser)
}

/// Whether `browser.find` arguments represent an interactive find-bar open
/// (e.g. `Cmd+F` or command palette with no explicit `query` or `clear`).
pub(super) fn should_open_find_bar(args: &Value) -> bool {
    match args {
        Value::Null => true,
        Value::Object(map) => !map.contains_key("query") && !map.contains_key("clear"),
        _ => false,
    }
}

/// Whether a browser pane should render the person-profile inline header strip
/// (find bar and/or extension toolbar button) strictly above its `WKWebView`.
/// Agent-profile panes and chromeless panes NEVER show it.
pub(super) fn should_show_person_bar(is_agent: bool, chromeless: bool, find_open: bool, has_extensions: bool) -> bool {
    !is_agent && !chromeless && (find_open || has_extensions)
}

/// The heights of a browser pane's two header rows on the astrolabe layout: the
/// page tabs, then the bar (`browserRows` in `sheet-pane/fork.js` draws them).
const HEAD_ROWS: (f32, f32) = (36., 40.);

/// Whether a pane holding `content` has those rows on a layout with `terminal_menu`.
fn head_rows(terminal_menu: Option<&str>, content: Option<&Content>) -> bool {
    terminal_menu == Some("astrolabe-menu") && content.is_some_and(|c| block::block_ref(c).is_some())
}

/// Pane mods that draw the two header rows themselves (`toolbar.js` in each), so
/// on the astrolabe layout they get no header over them.
const OWN_HEAD: [&str; 8] = ["astrolabe-doc", "astrolabe-diff", "astrolabe-queue", "astrolabe-folio", "astrolabe-timeline", "astrolabe-range", "astrolabe-xray", "astrolabe-cost"];

/// Whether a pane holding `content` is one of those on a layout with `terminal_menu`.
fn own_head(terminal_menu: Option<&str>, content: Option<&Content>) -> bool {
    terminal_menu == Some("astrolabe-menu") && matches!(content, Some(Content::Mod { name, .. }) if OWN_HEAD.contains(&name.as_str()))
}

/// Editor colors for the inline browser find bar, following the current theme.
fn browser_find_input_style() -> InputEditorStyle {
    InputEditorStyle {
        foreground: c("foreground"),
        muted_foreground: c("muted"),
        background: c("input"),
        border: c("border"),
        selection: c("selection"),
        caret: c("foreground"),
        ..InputEditorStyle::default()
    }
}

/// Whether the shipped `browser-prototype` mod differs from what Herdr
/// installed (`mods::kinds` counts it as edited). Never where browsers
/// don't run: there the window draws every browser block anyway. It trusts
/// the fingerprints in `installed.json`, read when the window opens and
/// again only when the mod folder changes (`files_changed`): it guards
/// against a broken edit, not against someone who can also rewrite
/// `installed.json`, which is outside the threat model
/// (cameronsjo/herdr-app#59).
fn prototype_edited() -> bool {
    crate::browser::AVAILABLE && crate::mods::kinds(&std::collections::BTreeSet::from([block::BROWSER_MOD.to_owned()])).1 > 0
}

/// Whether a pane frame's header is drawn over the pane (`reveal: "hover"`)
/// rather than beside it. Never over a browser pane: the page's native view
/// takes the mouse moves over it, so the pane behind it never hears the
/// hover that would show the header.
pub(super) fn header_over(hover: bool, content: Option<&Content>) -> bool {
    hover && !content.is_some_and(block::is_browser)
}

/// Whether a browser block should hide its pane header (URL bar / toolbar) and
/// agent/test-profile banner.
///
/// When the browser is open (`live_chromeless` is `Some`), the live page's
/// `effective_chromeless` is authoritative so navigating away from a trusted
/// loopback Astrolabe URL immediately restores full browser chrome and the
/// agent/test-profile banner. Before the browser opens (`None`), falls back to
/// the block's saved `chrome` and `url`, still gated by
/// `block::is_chromeless_honored` and `block::is_trusted_chromeless_url`.
fn should_hide_chrome_ref(b: block::BrowserRef<'_>, live_chromeless: Option<bool>) -> bool {
    match live_chromeless {
        Some(live) => live,
        None => block::is_chromeless_honored(b.chrome, b.profile) && block::is_trusted_chromeless_url(b.url),
    }
}

#[cfg(test)]
pub(super) fn should_hide_chrome(b: &block::BrowserBlock, live_chromeless: Option<bool>) -> bool {
    let r = block::BrowserRef { browser: &b.browser, url: &b.url, profile: b.profile.as_deref(), chrome: b.chrome.as_deref() };
    should_hide_chrome_ref(r, live_chromeless)
}

/// Whether an agent-profile browser block should show its agent/test-profile
/// banner (`agent_bar`). Hidden ONLY when chromeless is active on a trusted
/// loopback Astrolabe URL; external URLs always keep the banner.
#[cfg(test)]
pub(super) fn should_show_agent_bar(has_agent_state: bool, b: &block::BrowserBlock, live_chromeless: Option<bool>) -> bool {
    has_agent_state && !should_hide_chrome(b, live_chromeless)
}

/// Validates the `chrome` option of `browser.open` against its `profile`
/// (`"agent"` or `None`) and the normalized `url`. `Ok(None)` for
/// default/`"full"`; `Err` for unknown values, and for `"none"` whenever
/// `block::chromeless_refusal` refuses it (today: always, CAM-2564) or `url`
/// isn't a trusted loopback Astrolabe URL.
pub(super) fn validate_open_chrome(chrome: Option<&str>, profile: Option<&str>, url: &str) -> Result<Option<String>, String> {
    match chrome {
        None | Some("full") => Ok(None),
        Some("none") => {
            if let Some(refusal) = block::chromeless_refusal(profile) {
                Err(refusal.to_owned())
            } else if block::is_trusted_chromeless_url(url) {
                Ok(Some("none".to_owned()))
            } else {
                Err("browser.open chrome \"none\" is only allowed for trusted loopback URLs (http://127.0.0.1:<port>/session/* or /doc/*)".into())
            }
        }
        Some(other) => Err(format!("browser.open chrome is \"full\" or \"none\", not {other:?}")),
    }
}

/// Whether `browser.open_link` takes `url`: http or https, and no blanks or control
/// characters, so the system's opener can only read it as one web address.
fn is_web_link(url: &str) -> bool {
    let scheme = url.split_once("://").filter(|(_, rest)| !rest.is_empty()).map(|(scheme, _)| scheme);
    scheme.is_some_and(|s| s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https")) && !url.contains(|c: char| c.is_whitespace() || c.is_control())
}

/// Whether a command changes the tab document (`dispatch`'s structural list).
/// Not the `browser.page_*` ones: they check the document of the pane they are
/// about, where this list falls back to the shown space's.
pub(super) fn structural(name: &str) -> bool {
    matches!(name, "browser.open" | "browser.close")
}

/// `needs_model_pane` for browser commands.
pub(super) fn needs_model_pane(name: &str, args: &Value) -> bool {
    name == "browser.open" && AppWindow::arg(args, "pane").is_none() && AppWindow::arg(args, "place") != Some("tab")
}

/// A press that moves GPUI focus onto a control (a layout mod's input, a
/// floating terminal) gives that control the keyboard, AppKit's included,
/// even while the focused pane is a browser page. Capture runs before the
/// control focuses itself; the check waits until after. A page's own native
/// view taking the focus (the press gave its pane the keyboard) is no control.
/// A mod may focus its control a moment after the press (the browser bar draws
/// its field on the click, then focuses it from a timer), so a press that moved
/// no focus by the deferred check is checked once more after [`LATE_FOCUS`].
pub(super) fn capture_press(_: &mut AppWindow, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<AppWindow>) {
    let before = window.focused(cx);
    cx.defer_in(window, move |this, window, cx| {
        if this.take_control_focus(before.as_ref(), window, cx) {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(LATE_FOCUS).await;
            let _ = this.update_in(cx, |this, window, cx| this.take_control_focus(before.as_ref(), window, cx));
        })
        .detach();
    });
}

/// FORK(browser-profiles): what the control socket hears when it asks for one
/// of the person's named profiles: an agent opens pages in Personal or the
/// test profile, and which account a page uses is the person's choice.
const PROFILES_SOCKET: &str = "browser profiles are refused on the control socket: the person picks one from the browser bar; agents use profile \"agent\"";

/// Why the control socket may not run a command with these `args`: they bring
/// a browser block in one of the person's named profiles (`pane.split`, `tab.new`, `layout.set`).
pub(super) fn named_block_refusal(person: bool, args: &Value) -> Option<&'static str> {
    (!person && crate::browser::profiles::names_a_profile(args)).then_some(PROFILES_SOCKET)
}

/// Whether `browser.open` with this `profile` is refused: a named one, from the socket.
fn named_open_refused(person: bool, profile: Option<&str>) -> bool {
    !person && !matches!(profile, None | Some("person" | "agent"))
}

/// What the control socket hears for `browser.markdown` on a person-profile page.
const MARKDOWN_REFUSED_SOCKET: &str =
    "browser.markdown is refused on the control socket for a person-profile page: the person converts it from the browser bar, its key or the palette; agents convert test-profile (agent) pages";

/// What the control socket hears for `browser.markdown` with `to: "agent"`.
const MARKDOWN_AGENT_SOCKET: &str =
    "browser.markdown to \"agent\" is refused on the control socket: it starts a new agent, which only the person does (the browser bar's markdown menu)";

/// How long after a press a mod's own focus call still counts as that press's.
const LATE_FOCUS: std::time::Duration = std::time::Duration::from_millis(250);

impl AppWindow {
    /// Records GPUI's focus as the control that holds the keyboard when it moved
    /// off `before` onto something that is neither the window nor a page.
    fn take_control_focus(&mut self, before: Option<&FocusHandle>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let after = window.focused(cx);
        let Some(f) = after.filter(|f| Some(f) != before && *f != self.focus && !self.fork.browsers.is_page_focus(f, cx)) else {
            return false;
        };
        self.fork.control_focus = Some(f);
        self.sync_browser_keys(window, cx);
        true
    }
}

/// Paints `url` as the header shows it (`address::painted_text`) in `spot`:
/// the host in the foreground color, the rest dimmed, cut at the end with
/// `…` and clipped to the spot. Records the paint for the shot check.
fn paint_address(browser: &str, url: &str, spot: gpui::Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let text = crate::browser::address::painted_text(url);
    if text.is_empty() {
        // Nothing to show is a handled spot: a shot must not wait for it.
        crate::browser::address::painted(browser);
        return;
    }
    let host = crate::browser::public_url(url);
    let host_len = if text.starts_with(&host) { host.len() } else { 0 };
    let font = window.text_style().font();
    let size = settings::z(12.0);
    let run = |len: usize, color: Hsla| gpui::TextRun { len, font: font.clone(), color, background_color: None, underline: None, strikethrough: None };
    let runs: Vec<gpui::TextRun> = [(host_len, c("foreground")), (text.len() - host_len, c("dim"))]
        .into_iter()
        .filter(|(len, _)| *len > 0)
        .map(|(len, color)| run(len, color))
        .collect();
    let (text, runs) = window.text_system().line_wrapper(font.clone(), size).truncate_line(text.into(), spot.size.width, "…", &runs, gpui::TruncateFrom::End);
    let line = window.text_system().shape_line(text, size, &runs, None);
    let painted = window.with_content_mask(Some(gpui::ContentMask { bounds: spot }), |window| {
        line.paint(spot.origin, spot.size.height, gpui::TextAlign::Left, None, window, cx)
    });
    match painted {
        // Only a real paint counts for the shot check.
        Ok(()) => crate::browser::address::painted(browser),
        Err(e) => tracing::debug!("browser: {}'s address did not paint: {e}", crate::browser::log_safe(browser)),
    }
}

/// A browser block in `herdr-app status`: the open browser's url and title
/// (`info`, already scheme and host only; `public_url` runs again here so
/// status never depends on `info` alone), or, when it isn't open, the tab
/// document's url as scheme and host (the live tab tree keeps the whole url;
/// the copy mirrored to herdr-core keeps the path only).
fn browser_status(info: Option<Value>, browser: &str, pane: &str, saved_url: &str) -> Value {
    match info {
        Some(i) => json!({ "browser": browser, "pane": pane, "url": crate::browser::public_url(i["url"].as_str().unwrap_or_default()), "title": i["title"] }),
        None => json!({ "browser": browser, "pane": pane, "url": crate::browser::public_url(saved_url) }),
    }
}

impl AppWindow {
    /// Pages' events reach `browser_event` (from `AppWindow::new`).
    pub(super) fn fork_spawn_events(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(events) = self.fork.browsers.events() {
            self._tasks.push(cx.spawn_in(window, async move |this, cx| {
                while let Ok(event) = events.recv().await {
                    if this.update_in(cx, |this, window, cx| this.browser_event(event, window, cx)).is_err() {
                        break;
                    }
                }
            }));
        }
        self.fork_open_web_links(window, cx);
    }

    /// FORK(web-links): opens each link macOS hands the app as a tab, in front.
    fn fork_open_web_links(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let links = crate::browser::web_links::arrivals();
        self._tasks.push(cx.spawn_in(window, async move |this, cx| {
            while let Ok(url) = links.recv().await {
                // The link that started the app is here before the tabs are. After the wait it
                // opens or says why it can't, as any command does.
                for _ in 0..LAYOUT_LOOKS {
                    match this.update(cx, |this, _| this.require_document(None).is_ok()) {
                        Ok(true) => break,
                        Ok(false) => cx.background_executor().timer(LAYOUT_LOOK).await,
                        Err(_) => return,
                    }
                }
                let open = mods::Request::Run { name: "browser.open".into(), args: json!({ "url": url, "place": "tab" }) };
                if this.update_in(cx, |this, window, cx| this.handle(open, window, cx)).is_err() {
                    return;
                }
            }
        }));
    }

    /// keys.json loaded: the key monitor's bindings follow.
    pub(super) fn fork_keys_loaded(&mut self) {
        #[cfg(all(target_os = "macos", feature = "browser-pane"))]
        {
            self.fork.page_keys = crate::keys::listing();
        }
        self.browser_keys();
    }

    /// The keys Herdr keeps while a page has the keyboard (`browser::keys::page_bindings`),
    /// from the keys.json GPUI last loaded: a file with a problem keeps the old ones, as GPUI does.
    pub(super) fn browser_keys(&mut self) {
        #[cfg(all(target_os = "macos", feature = "browser-pane"))]
        self.fork.browsers.set_bindings(crate::browser::keys::page_bindings(&self.fork.page_keys, &self.layout_name));
    }

    /// Mod folders whose files changed (`edited`, by name): re-reads whether
    /// `browser-prototype` is still as installed.
    pub(super) fn fork_mods_edited(&mut self, edited: &BTreeSet<String>) {
        if edited.contains(block::BROWSER_MOD) {
            self.fork.prototype_edited = prototype_edited();
        }
    }

    /// Whether the person clicked into a page that is a layout block, not a pane.
    pub(super) fn on_layout_page(&self) -> bool {
        self.fork.layout_page.is_some()
    }

    /// Focus moved on purpose: a layout block's page, or a control the
    /// person pressed, stops holding the keyboard.
    pub(super) fn fork_focus_moved(&mut self) {
        self.fork.layout_page = None;
        self.fork.control_focus = None;
    }

    /// Labels each of this app's local terminals with its control socket
    /// (`agent::SOCKET_LABEL`), so agent-browser in it finds the app that
    /// holds it now, not the one that started it (cameronsjo/herdr-app#6).
    /// A terminal is labeled when the core lists it with another socket or
    /// none, and then not again while another app holds it: the app started
    /// last holds the terminals it shows. Only while this app serves the
    /// socket it names; a failed write waits `agent::LABEL_RETRY`; and a
    /// terminal another app took comes back once that app quit
    /// (`agent::app_quit`, cameronsjo/herdr-app#31).
    pub(super) fn fork_claim_terminals(&mut self, cx: &mut Context<Self>) {
        #[cfg(all(target_os = "macos", feature = "browser-pane"))]
        {
            use crate::browser::agent;
            if !crate::browser::socket::serving() {
                return;
            }
            let socket = crate::mods::app_dir().join("herdr-app.sock").to_string_lossy().into_owned();
            let label = agent::SOCKET_LABEL;
            let now = std::time::Instant::now();
            for addr in agent::claim_todo(&self.model, &self.live, &self.fork.claimed, &socket) {
                if !agent::label_retry_due(self.fork.label_failed.get(&addr).copied(), now) {
                    continue;
                }
                self.fork.claimed.insert(addr.clone());
                let core = self.core.clone();
                let params = json!({ "terminal": addr, "labels": { (label): socket } });
                cx.spawn(async move |this, cx| {
                    let result = cx.background_executor().spawn(async move { core.call("terminal.label", params) }).await;
                    let _ = this.update(cx, |this, _| match result {
                        Ok(_) => {
                            this.fork.label_failed.remove(&addr);
                        }
                        Err(e) => {
                            // One warning per run of failures; the rest wait and log quietly.
                            if this.fork.label_failed.insert(addr.clone(), std::time::Instant::now()).is_none() {
                                tracing::warn!("browser: cannot label terminal {}: {e:#}", crate::browser::log_safe(&addr));
                            } else {
                                tracing::debug!("browser: still cannot label terminal {}: {e:#}", crate::browser::log_safe(&addr));
                            }
                            // Try again on a listing after the pause.
                            this.fork.claimed.remove(&addr);
                        }
                    });
                })
                .detach();
            }
            let live = &self.live;
            self.fork.claimed.retain(|a| live.contains_key(a));
            self.fork.label_failed.retain(|a, _| live.contains_key(a));
            // Terminals another app took: ask, off the main thread and at most
            // every LABEL_RETRY, whether that app still serves its socket.
            let taken = agent::taken_by_others(&self.live, &self.fork.claimed, &socket);
            let due = self.fork.taken_checked.is_none_or(|at| now.saturating_duration_since(at) >= agent::LABEL_RETRY);
            if !taken.is_empty() && due {
                self.fork.taken_checked = Some(now);
                cx.spawn(async move |this, cx| {
                    let released = cx
                        .background_executor()
                        .spawn(async move { taken.into_iter().filter(|(s, _)| agent::app_quit(s)).collect::<Vec<_>>() })
                        .await;
                    if released.is_empty() {
                        return;
                    }
                    let _ = this.update(cx, |this, _| {
                        // Only terminals the core still lists with the quit app's
                        // socket: one this app labeled meanwhile stays claimed, or
                        // a newer app's label would be taken from it at once.
                        let back = agent::still_labeled(&this.live, &released);
                        for t in &back {
                            this.fork.claimed.remove(t);
                        }
                        if !back.is_empty() {
                            tracing::info!("browser: taking back {} terminal(s) whose app quit", back.len());
                        }
                    });
                })
                .detach();
            }
        }
        #[cfg(not(all(target_os = "macos", feature = "browser-pane")))]
        let _ = cx;
    }

    /// After `sync`: pages follow the model, and the keyboard follows them.
    pub(super) fn fork_after_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The shown layout: a block a layout option set hides has no page.
        // `shown_chrome()` by its fields, so `fork.browsers` can still be borrowed mutably.
        let shown = self.option_projection.as_ref().map_or(&self.chrome, |p| &p.tree);
        self.fork.browsers.reconcile(&self.model, shown, window, cx);
        for (browser, url) in self.fork.browsers.take_restored_urls() {
            self.save_browser_url(&browser, &url);
        }
        self.fork.browsers.flush_session_if_due(false);
        self.fork.browsers.share_profiles();
        let shown = self.option_projection.as_ref().map_or(&self.chrome, |p| &p.tree);
        crate::fork::astrolabe_session::reconcile_window(window.window_handle().window_id(), &self.model, shown);
        self.sync_browser_keys(window, cx);
        self.fork_scenes_publish(); // FORK(scenes)
    }

    /// The Astrolabe review modal's layer (`astrolabe_modal::layer`), and a
    /// keyboard sync after any render where it opened or closed in this
    /// window. Opening and closing happen outside the window (a card's
    /// button, Escape, Deny, the item going away), so without this a page
    /// would keep the keys under a modal that just opened, or the focused
    /// page wouldn't get them back until the next press.
    pub(super) fn fork_astrolabe_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // The menu last: it can open over the modal's own text.
        let layer = crate::fork::astrolabe_modal::layer(window).into_iter().chain(crate::fork::text_menu::layer(window)).collect();
        let here = window.window_handle().window_id();
        let open = crate::fork::astrolabe_modal::open_in(here) || crate::fork::text_menu::open_in(here);
        if open != self.fork.modal_open {
            self.fork.modal_open = open;
            cx.defer_in(window, |this, window, cx| this.sync_browser_keys(window, cx));
        }
        layer
    }

    /// Who has the keyboard (`browser::keyboard_page`): a dialog, popup or the
    /// Astrolabe review modal, or
    /// a control the person pressed while it keeps GPUI focus, else a layout
    /// block's page the person clicked, else the focused pane's page while its
    /// tab shows and no layout terminal block has focus, else GPUI. Runs after
    /// every request, press, focus loss, overlay change and page event, so a
    /// change that skips `sync` (a restore, a popup) still moves the keyboard.
    /// A page that has GPUI's focus and shouldn't gives it back to what
    /// `restore_focus` picks (never a page, so this ends there).
    pub(super) fn sync_browser_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The Astrolabe review modal is no overlay, but it holds the keyboard the same way.
        let here = window.window_handle().window_id();
        let dialog = crate::fork::astrolabe_modal::holds_keys(self.overlays.iter().any(|o| o.kind.modal_keys()), here) || crate::fork::text_menu::open_in(here);
        let control = self.fork.control_focus.as_ref().is_some_and(|f| f.is_focused(window));
        // A text menu gives the keyboard back to that control when it closes.
        if !control && !crate::fork::text_menu::open_in(here) {
            self.fork.control_focus = None;
        }
        // An overlay that holds GPUI's focus (a Window overlay's mod focused its
        // own input on open, with no press for `capture_press` to see) is a
        // Herdr control too: the page under it doesn't take the keys.
        let control = control || self.overlays.iter().any(|o| o.focus.contains_focused(window, cx));
        // The inline person-profile find bar keeps keyboard focus while focused
        // so typing reaches the find field instead of the WKWebView below it.
        if let Some(b) = self.fork.find_state.active_browser.as_deref()
            // FORK(browser-tabs): a page behind another one has no bar to type in.
            && self.fork.browsers.info(b, false).is_none_or(|i| i["shown"] == false)
        {
            let (left, _) = self.fork.find_state.dismiss();
            // Its marks go with the bar; a page that is gone refuses, which is fine.
            let _ = self.fork.browsers.command("browser.find", &left.unwrap_or_default(), &json!({ "clear": true }));
        }
        let find_focused = self.fork.find_state.active_browser.is_some()
            && self
                .fork
                .find_input
                .as_ref()
                .is_some_and(|i| i.read(cx).focus_handle(cx).is_focused(window));
        let control = control || find_focused;
        if let Some(b) = &self.fork.layout_page
            && !self.shown_chrome().visible_blocks().iter().any(|n| n.browser() == Some(b.as_str()))
        {
            self.fork.layout_page = None;
        }
        let pane_page = self.pane_page();
        // A mod block holding the keyboard (`pane.go` onto a focusable mod,
        // upstream's `focus_block`) is a Herdr control too: the focused pane
        // stays the browser's, but typing goes to the mod.
        let control = control || self.focused_block.as_ref().is_some_and(|b| self.mod_block_shown(b));
        let page = crate::browser::keyboard_page(dialog, control, self.fork.layout_page.as_deref(), pane_page.as_deref()).map(str::to_owned);
        if self.fork.browsers.keys(page.as_deref(), window, cx) {
            self.restore_focus(window, cx);
        }
    }

    /// The focused pane's page, while its tab shows and no layout terminal
    /// block has the focus.
    fn pane_page(&self) -> Option<String> {
        let block = terminal_block(self.shown_chrome(), self.focused_pane.as_deref()).is_some();
        (!block && self.shows_tab())
            .then(|| self.model.focused_pane())
            .flatten()
            .and_then(|p| self.model.active_tab().and_then(|t| t.shown().find(&p)).and_then(|n| n.browser()).map(str::to_owned))
    }

    /// The browser the person is on: a layout block's page they clicked
    /// into, else the focused pane's page (`pane_page`), as for the keyboard.
    fn focused_browser(&self) -> Option<String> {
        self.fork.layout_page.clone().or_else(|| self.pane_page())
    }

    /// A page changed, took the keyboard or asked to close.
    fn browser_event(&mut self, event: crate::browser::Event, window: &mut Window, cx: &mut Context<Self>) {
        let u = self.fork.browsers.apply(event);
        #[cfg(all(target_os = "macos", feature = "browser-pane"))]
        if self.fork.browsers.needs_session_flush() && !self.fork.session_flush_scheduled {
            self.fork.session_flush_scheduled = true;
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(crate::browser::persist::SAVE_DEBOUNCE).await;
                let _ = this.update(cx, |this, _| {
                    this.fork.session_flush_scheduled = false;
                    this.fork.browsers.flush_session_if_due(true);
                });
            })
            .detach();
        }
        if u.clicked_herdr {
            // A click on Herdr: a layout block's page lets go (a pane's page
            // keeps it until the click moves the focused pane).
            self.fork.layout_page = None;
            return self.sync_browser_keys(window, cx);
        }
        if let Some((opener, url)) = u.child {
            return self.adopt_page(&u.browser, &opener, url, window, cx);
        }
        if let Some(url) = u.open_behind {
            return self.open_behind(&u.browser, &url, window, cx);
        }
        if let Some(opener) = u.downloaded_for {
            return self.drop_download_page(&u.browser, &opener, window, cx);
        }
        let pane = self.browser_pane(&u.browser);
        if let Some(url) = &u.url {
            self.save_browser_url(&u.browser, url);
        }
        if let Some(text) = u.copy {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
        // A saved page opens in the Doc pane beside its browser (CAM-2836).
        // A browser shown as a layout block has no pane to split: the toast says where the file went.
        if let (Some(file), Some(pane)) = (u.open_doc, &pane) {
            let args = json!({ "direction": "right", "pane": pane, "mod": "astrolabe-doc", "props": { "file": file } });
            let r = self.run_as("pane.split", args, true, window, cx);
            if let Some(e) = r.get("error") {
                tracing::warn!("browser {}: couldn't open the saved page in the Doc pane: {e}", crate::browser::log_safe(&u.browser));
            }
        }
        // A page saved for a new agent goes to astrolabe-projects, which starts it and says so.
        if let Some((start, path)) = u.agent {
            mods::set_shared(crate::browser::CLIP_KEY.to_owned(), json!({ "path": path, "at": crate::model::now_ms() }));
            if !mods::send_command("astrolabe-projects", &start) {
                mods::set_shared(crate::browser::CLIP_KEY.to_owned(), serde_json::Value::Null);
                tracing::warn!("browser {}: no projects mod to start an agent", crate::browser::log_safe(&u.browser));
                let body = format!("The page is saved as {path}, but the projects mod isn't running, so no agent started.");
                let spec = json!({ "kind": "toast", "notification": { "title": "Couldn't send to an agent", "body": body, "level": "error" } });
                self.open_overlay(mods::new_overlay_id(), spec, window, cx);
            }
        }
        if let Some((title, body, error)) = u.notice {
            let level = if error { "error" } else { "info" };
            let spec = json!({ "kind": "toast", "notification": { "title": title, "body": body, "level": level } });
            self.open_overlay(mods::new_overlay_id(), spec, window, cx);
        }
        if let Some(url) = u.open_tab {
            let r = self.open_extension_page(&url, window, cx);
            if let Some(e) = r.get("error") {
                tracing::warn!("browser: WebExtension openNewTab failed: {e}");
            }
            return;
        }
        if u.close && pane.is_some() {
            // Takes the pane too when it is the pane's only page.
            let r = self.run_as("browser.page_close", json!({ "browser": u.browser }), false, window, cx);
            if let Some(e) = r.get("error") {
                tracing::warn!("browser {}: the page asked to close: {e}", crate::browser::log_safe(&u.browser));
            }
            return;
        }
        if u.focused {
            // The person clicked into the page: a control that had the keyboard
            // lets go (GPUI focus too, so its caret goes); a layout block's page
            // holds the keyboard; a pane's page makes its pane the focused one.
            // A mod block that held the keyboard lets go first (as a terminal
            // click does), or the page could never take it back from a mod an
            // agent focused through the socket (`pane.go`).
            self.focused_block = None;
            let control_focused = self.fork.control_focus.take().is_some_and(|f| f.is_focused(window));
            let find_focused = self
                .fork
                .find_input
                .as_ref()
                .is_some_and(|i| i.read(cx).focus_handle(cx).is_focused(window));
            if control_focused || find_focused {
                self.restore_focus(window, cx);
            }
            self.fork.layout_page = pane.is_none().then(|| u.browser.clone());
            if let Some(pane) = pane.filter(|p| self.model.focused_pane().as_ref() != Some(p) || self.focused_pane.as_ref() != Some(p)) {
                self.model.focus_pane(&pane);
                self.focused_pane = None;
                return self.sync(window, cx);
            }
        }
        self.sync_browser_keys(window, cx);
        self.publish(cx);
        cx.notify();
    }

    /// Opens (or refocuses) the compact inline `Cmd+F` find bar for a
    /// person-profile browser pane. Refused on agent-profile panes.
    fn open_browser_find(&mut self, browser: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<Value, String> {
        if browser.is_empty() {
            return Err("browser.find needs browser (an id from `herdr-app ls`), or a focused browser pane".to_owned());
        }
        if self.fork.browsers.info(browser, false).is_none() {
            return Err(format!("no open browser {browser:?}: see `herdr-app ls`"));
        }
        if self.fork.browsers.agent_state(browser).is_some() {
            return Err("browser find bar is disabled on the agent profile".to_owned());
        }
        if self.fork.browsers.is_chromeless(browser) == Some(true) {
            return Err("browser find bar is disabled on chromeless panes".to_owned());
        }
        let reopening = !self.fork.find_state.is_open_for(browser);
        let was_page_focused = self.focused_browser().as_deref() == Some(browser);
        let input = if let Some(input) = self.fork.find_input.clone() {
            input
        } else {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in page"));
            cx.subscribe(&input, |this, input, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    let query = input.read(cx).value().to_string();
                    if let Some(b) = this.fork.find_state.active_browser.clone() {
                        let args = find_bar_command_args(&query, None);
                        let _ = this.fork.browsers.command("browser.find", &b, &args);
                    }
                }
                InputEvent::PressEnter { shift, .. } => {
                    this.run_browser_find_step(*shift, cx);
                }
                _ => {}
            })
            .detach();
            self.fork.find_input = Some(input.clone());
            input
        };
        input.update(cx, |state, _| state.set_editor_style(browser_find_input_style()));
        self.fork.find_state.open(browser, was_page_focused);
        input.update(cx, |state, cx| {
            state.focus(window, cx);
            if reopening && !state.value().is_empty() {
                state.select_all(window, cx);
            }
        });
        self.sync_browser_keys(window, cx);
        cx.notify();
        Ok(json!({ "browser": browser, "find_bar": true }))
    }

    /// Steps to the next (`backwards == false`) or previous (`backwards == true`)
    /// match for the active inline browser find bar.
    fn run_browser_find_step(&mut self, backwards: bool, cx: &mut Context<Self>) {
        let Some(browser) = self.fork.find_state.active_browser.clone() else { return };
        let Some(input) = self.fork.find_input.as_ref() else { return };
        let query = input.read(cx).value().to_string();
        if query.is_empty() {
            return;
        }
        let args = find_bar_command_args(&query, Some(backwards));
        let _ = self.fork.browsers.command("browser.find", &browser, &args);
    }

    /// Closes the inline browser find bar, clears the active find highlight, and
    /// returns keyboard focus to the browser pane (or GPUI's prior focus if no
    /// browser pane holds the keyboard).
    fn close_browser_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let find_focused = self
            .fork
            .find_input
            .as_ref()
            .is_some_and(|i| i.read(cx).focus_handle(cx).is_focused(window));
        let (browser, restore_page) = self.fork.find_state.dismiss();
        let other_focused = !find_focused
            && (window.focused(cx).is_some_and(|f| f != self.focus && !self.fork.browsers.is_page_focus(&f, cx))
                || self.overlays.iter().any(|o| o.focus.contains_focused(window, cx))
                || self.fork.control_focus.as_ref().is_some_and(|f| f.is_focused(window))
                || self.focused_block.is_some());
        let same_browser = browser.is_some() && browser.as_deref() == self.focused_browser().as_deref();
        if let Some(browser) = browser {
            let _ = self.fork.browsers.command("browser.find", &browser, &json!({ "clear": true }));
        }
        if should_restore_find_focus(find_focused, restore_page, other_focused, same_browser) {
            self.restore_focus(window, cx);
        }
        self.sync_browser_keys(window, cx);
        cx.notify();
    }

    /// Compact person-profile strip rendered strictly above the `WKWebView`
    /// inside `fork_render_browser`: houses the inline `Cmd+F` find bar (when
    /// open for this pane) and/or the clickable `"Ext"` toolbar button (when at
    /// least one WebExtension is loaded). Never rendered on agent-profile panes.
    fn person_bar(&self, node: &str, browser: &str, find_open: bool, has_extensions: bool, cx: &mut Context<Self>) -> AnyElement {
        let find_input = find_open.then(|| self.fork.find_input.clone()).flatten();
        let b_ext = browser.to_owned();
        let mut strip = div()
            .id(SharedString::from(format!("person-bar-{node}")))
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_2()
            .h(settings::z(PERSON_HEADER))
            .bg(c("raised"))
            .border_b_1()
            .border_color(c("border"))
            .text_size(settings::z(12.0))
            .text_color(c("foreground"))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        if let Some(input) = find_input {
            let input_key = input.clone();
            let input_prev = input.clone();
            let input_next = input.clone();
            strip = strip
                .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                    match classify_find_bar_key(&ev.keystroke.key, ev.keystroke.modifiers.shift) {
                        FindBarKey::Dismiss => {
                            this.close_browser_find(window, cx);
                            cx.stop_propagation();
                        }
                        FindBarKey::Next if !input_key.read(cx).focus_handle(cx).is_focused(window) => {
                            this.run_browser_find_step(false, cx);
                            cx.stop_propagation();
                        }
                        FindBarKey::Previous if !input_key.read(cx).focus_handle(cx).is_focused(window) => {
                            this.run_browser_find_step(true, cx);
                            cx.stop_propagation();
                        }
                        _ => {}
                    }
                }))
                .child(div().flex_1().min_w(settings::z(80.0)).max_w(settings::z(360.0)).child(Input::new(&input)))
                .child(
                    div()
                        .id(SharedString::from(format!("browser-find-prev-{node}")))
                        .flex_none()
                        .px_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(|s| s.bg(c("hover")))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.run_browser_find_step(true, cx);
                            input_prev.update(cx, |s, cx| s.focus(window, cx));
                        }))
                        .child("↑"),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("browser-find-next-{node}")))
                        .flex_none()
                        .px_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(|s| s.bg(c("hover")))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.run_browser_find_step(false, cx);
                            input_next.update(cx, |s, cx| s.focus(window, cx));
                        }))
                        .child("↓"),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("browser-find-close-{node}")))
                        .flex_none()
                        .px_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(|s| s.bg(c("hover")))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close_browser_find(window, cx);
                        }))
                        .child("×"),
                );
        }

        // Spacer pushes the extension button to the right edge.
        strip = strip.child(div().flex_1());

        if has_extensions {
            strip = strip.child(
                div()
                    .id(SharedString::from(format!("browser-ext-action-{node}")))
                    .flex_none()
                    .px_2()
                    .rounded_sm()
                    .bg(c("surface"))
                    .border_1()
                    .border_color(c("border"))
                    .text_color(c("foreground"))
                    .cursor_pointer()
                    .hover(|s| s.bg(c("hover")))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        // FORK(browser-profiles): a tab the extension opens takes this page's profile.
                        let pane = this.browser_pane(&b_ext);
                        this.fork.layout_page = pane.is_none().then(|| b_ext.clone());
                        if let Some(pane) = pane.filter(|p| this.model.focused_pane().as_ref() != Some(p) || this.focused_pane.as_ref() != Some(p)) {
                            this.model.focus_pane(&pane);
                            this.focused_pane = None;
                            this.sync(window, cx);
                        }
                        if let Err(e) = this.fork.browsers.command("browser.extension_action", &b_ext, &json!({})) {
                            let spec = json!({ "kind": "toast", "notification": { "title": "Extensions", "body": e, "level": "error" } });
                            this.open_overlay(mods::new_overlay_id(), spec, window, cx);
                        }
                    }))
                    .child("Ext"),
            );
        }

        strip.into_any_element()
    }

    /// The header of an agent-profile browser block: a warning that this is
    /// a test profile, whether agent access is on (and which terminal last
    /// attached, as it claimed), and its button. It is a status marker, not
    /// the control: "Allow agent…" only opens the native macOS dialog
    /// (`ask_agent_access`), and access turns on only from that dialog's
    /// Allow. "Stop agent" turns access off at once.
    fn agent_bar(&self, node: &str, browser: &str, cx: &mut Context<Self>) -> AnyElement {
        let (on, last) = self.fork.browsers.agent_state(browser).unwrap_or((false, None));
        let mode = crate::browser::prefs::get().agent_access;
        // The id, so the person can match the native dialog ("Browser b3, …") to this pane.
        let id = crate::browser::log_safe(browser);
        let state = match (on, last) {
            (false, _) => format!("Agent off · {id}"),
            (true, None) => format!("Agent ON · {id}"),
            (true, Some(t)) => format!("Agent ON · {id} · {t}"),
        };
        let b = browser.to_owned();
        let (label, sets) = crate::browser::access_button_for(on, mode);
        let btn = div()
            .id(SharedString::from(format!("agent-access-{node}")))
            .px_2()
            .rounded_sm()
            .cursor_pointer()
            .child(label);
        let btn = if on {
            btn.bg(c("surface")).border_1().border_color(c("border")).text_color(c("foreground"))
        } else {
            btn.bg(c("accent")).text_color(c("accent_foreground"))
        };
        div()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_2()
            .h(settings::z(AGENT_HEADER))
            .bg(c("raised"))
            .border_b_1()
            .border_color(c("border"))
            .text_size(settings::z(12.0))
            .text_color(c("foreground"))
            .child(div().flex_none().size(settings::z(7.0)).rounded_full().bg(if on { c("working") } else { c("dim") }))
            .child(div().flex_1().overflow_hidden().whitespace_nowrap().text_color(c("muted")).child(crate::browser::dev_switch_note().unwrap_or("Agent profile")))
            .child(div().whitespace_nowrap().text_color(if on { c("foreground") } else { c("dim") }).child(state))
            .child(
                // It does what the label said, not a toggle of the live state.
                btn.on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                    if sets {
                        if mode == crate::browser::prefs::AgentAccessMode::Confirm {
                            // A double click's second click opens nothing.
                            if ev.click_count() <= 1 {
                                this.ask_agent_access(&b, window, cx);
                            }
                            return;
                        }
                        this.allow_agent(&b, window, cx);
                        return;
                    }
                    let _ = this.set_agent_access(&b, false, crate::browser::Source::PaneControl);
                    this.publish(cx);
                    cx.notify();
                })),
            )
            .into_any_element()
    }

    /// "Allow agent", where Settings doesn't ask for the dialog: access goes on at once, or a toast
    /// says why it can't (the pane holds a local file, say).
    fn allow_agent(&mut self, browser: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(e) = self.set_agent_access(browser, true, crate::browser::Source::PaneControl) {
            self.agent_access_error(&e, window, cx);
        }
        self.publish(cx);
        cx.notify();
    }

    fn agent_access_error(&mut self, error: &str, window: &mut Window, cx: &mut Context<Self>) {
        let spec = json!({"kind":"toast", "notification":{"title":"agent access","body":error,"level":"error"}});
        self.open_overlay(mods::new_overlay_id(), spec, window, cx);
    }

    /// "Allow agent…": the native macOS dialog asking whether agents may
    /// drive `browser` (`browser::confirm`). Only its Allow turns access on
    /// (`Browsers::answer`). It runs from a foreground task, outside every
    /// borrow of the window: AppKit's modal loop runs inside the call.
    fn ask_agent_access(&mut self, browser: &str, window: &mut Window, cx: &mut Context<Self>) {
        let ask = match self.fork.browsers.ask(browser) {
            Ok(ask) => ask,
            Err(e) => {
                tracing::info!("browser: no agent access dialog for {}: {e}", crate::browser::log_safe(browser));
                self.agent_access_error(&e, window, cx);
                return;
            }
        };
        cx.spawn_in(window, async move |this, cx| {
            let reply = crate::browser::confirm(&ask);
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(e) = this.fork.browsers.answer(&ask, reply) {
                    this.agent_access_error(&e, window, cx);
                }
                this.publish(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// While any browser has agent access on, a strip along the bottom of the
    /// window names each one, with a Stop button. It sits outside the layout,
    /// so hiding, moving or editing a block, or switching tab or space, can't
    /// hide it. It is informational: a mod, a theme or a page can still
    /// cover or recolor it.
    fn agent_watch(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let on = self.fork.browsers.agents_on();
        if on.is_empty() || !crate::browser::prefs::get().agent_strip {
            return None;
        }
        let mut strip = div()
            .id("agent-watch")
            .flex_none()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_2()
            .h(settings::z(24.0))
            .overflow_hidden()
            .bg(c("raised"))
            .border_t_1()
            .border_color(c("border"))
            .text_size(settings::z(12.0))
            .text_color(c("foreground"));
        if let Some(note) = crate::browser::dev_switch_note() {
            strip = strip.child(div().whitespace_nowrap().child(note));
        }
        for (browser, last) in on {
            let label = match last {
                Some(t) => format!("Agent ON: {browser} · {t}"),
                None => format!("Agent ON: {browser}"),
            };
            let b = browser.clone();
            strip = strip
                .child(div().flex_none().size(settings::z(7.0)).rounded_full().bg(c("working")))
                .child(div().whitespace_nowrap().child(label))
                .child(
                    div()
                        .id(SharedString::from(format!("agent-watch-stop-{browser}")))
                        .px_2()
                        .rounded_sm()
                        .bg(c("surface"))
                        .border_1()
                        .border_color(c("border"))
                        .text_color(c("foreground"))
                        .cursor_pointer()
                        .child("Stop agent")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.set_agent_access(&b, false, crate::browser::Source::PaneControl);
                            this.publish(cx);
                            cx.notify();
                        })),
                );
        }
        Some(strip.into_any_element())
    }

    /// Adds the `"Browser"` key context while a browser pane is focused so `"browser"`
    /// keybindings (`cmd-shift-c`, `cmd-l`, `cmd-f`, `cmd-p`, `cmd-shift-m`, zoom) also
    /// work when GPUI (e.g. pane header, tab switch, or find bar) holds focus instead of
    /// the WKWebView (herdr-app#232).
    pub(super) fn fork_key_context(&self, mut ctx: gpui::KeyContext) -> gpui::KeyContext {
        if self.focused_browser().is_some() {
            ctx.add("Browser");
        }
        ctx
    }

    /// The window's tree with the agent-access strip, when one shows, taking
    /// the bottom of the window from the layout.
    pub(super) fn fork_with_agent_watch(&self, tree: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        match self.agent_watch(cx) {
            Some(strip) => div().size_full().flex().flex_col().child(div().flex_1().min_h_0().flex().child(tree)).child(strip).into_any_element(),
            None => tree,
        }
    }

    /// Turns agent access for `browser` on or off. On only
    /// from the native dialog's Allow (or the dev switch of a dev-agent-access
    /// test build); off
    /// from anywhere, and off revokes the agent's token and ends its
    /// connection, which reopens the page (nothing the agent set survives).
    fn set_agent_access(&mut self, browser: &str, on: bool, from: crate::browser::Source) -> Result<Value, String> {
        self.fork.browsers.set_agent_access(browser, on, from)?;
        Ok(json!({ "browser": browser, "agent_access": on }))
    }

    /// The socket's `attach` request (agent-browser's provider,
    /// `herdr-app __agent-browser-provider`): a token url for the caller's
    /// browser, if the person allowed it. Only the socket answers this; it is
    /// no command, so no mod or key can.
    pub(super) fn fork_attach_reply(&mut self, attach: &Value, cx: &mut Context<Self>) -> Value {
        match self.attach_agent(attach) {
            // The marker's "last: terminal tN" follows at once.
            Ok(v) => {
                self.publish(cx);
                cx.notify();
                v
            }
            Err(e) => json!({ "error": e }),
        }
    }

    /// `{ attach: { terminal, session, browser? } }`: picks the caller's
    /// browser (`browser::agent::select`) and hands back its token url.
    /// `terminal` is the caller's claim (`HC_TERMINAL_ID`): a routing hint,
    /// not an identity; the gate is the person's switch on the browser.
    fn attach_agent(&mut self, req: &Value) -> Result<Value, String> {
        let terminal = req.get("terminal").and_then(Value::as_str).filter(|t| !t.is_empty()).ok_or_else(crate::browser::not_in_herdr)?;
        if terminal.contains('/') {
            return Err(crate::browser::remote(terminal));
        }
        // Terminal ids are per core: `t3` on another core is another terminal.
        crate::browser::same_core(terminal, req.get("core").and_then(Value::as_str), crate::browser::core_id(&self.core.hello).as_deref())?;
        let pane = self.model.tabs().flat_map(|t| t.root.walk()).find(|n| n.terminal() == Some(terminal)).map(|n| n.id.clone());
        let Some(pane) = pane else {
            return Err(if self.live.contains_key(terminal) { crate::browser::parked(terminal) } else { crate::browser::no_terminal(terminal) });
        };
        let space = self.model.space_of(&pane).ok_or_else(|| crate::browser::parked(terminal))?;
        if space.machine.is_some() {
            return Err(crate::browser::remote(terminal));
        }
        let (space, tab) = (space.id.clone(), self.model.tab_of(&pane).map(|t| t.id.clone()).unwrap_or_default());
        let wanted = req.get("browser").and_then(Value::as_str);
        self.fork.browsers.check_attach_epoch(req, wanted)?;
        let tab_of = |p: &str| self.model.tab_of(p).map(|t| t.id.clone());
        let check = req.get("check").and_then(Value::as_bool).unwrap_or(false);
        let r = self.fork.browsers.attach(terminal, &space, &tab, wanted, check, &tab_of);
        if let Ok(v) = &r
            && !check
        {
            tracing::info!("browser: agent attach browser={} terminal={} (claimed, unverified) selection={}", crate::browser::log_safe(v["browser"].as_str().unwrap_or("?")), crate::browser::log_safe(terminal), v["selection"].as_str().unwrap_or("?"));
        }
        r
    }

    /// A browser pane's saved url follows its page: it reopens where it was.
    /// (A browser block of the layout keeps the url its file gives it.)
    fn save_browser_url(&mut self, browser: &str, url: &str) {
        let Some(pane) = self.browser_pane(browser) else { return };
        if let Some(n) = self.model.tab_of(&pane).map(|t| t.id.clone()).and_then(|t| self.model.tab_mut(&t)).and_then(|t| t.root.find_mut(&pane))
            && let Kind::Block { content } = &mut n.kind
        {
            crate::browser::pages::set_url(content, browser, url);
        }
    }

    /// `browser.open`: a browser pane beside a pane, or as a new tab in its space.
    /// `profile`: `"agent"` (a separate Chromium profile, the only kind an
    /// agent may drive) or `"person"` (default).
    /// `chrome`: `"full"` (default); `"none"` (chromeless) is refused until a
    /// shipped surface needs it, and always with the person profile
    /// (`block::chromeless_refusal`).
    fn open_browser(&mut self, url: &str, place: &str, pane: Option<String>, profile: Option<&str>, chrome: Option<&str>, focus: Option<bool>) -> Result<Value, String> {
        let profile = match profile {
            None | Some("person") => None,
            Some("agent") => Some("agent".to_owned()),
            // FORK(browser-profiles): the person's own, by id or name (`named_open_refused` keeps the socket out).
            Some(other) => self.fork.browsers.named_profile(other)?,
        };
        let (browser, url) = match self.fork.adopting.take() {
            Some(page) => page,
            None => self.fork.browsers.prepare_open_for(url, profile.as_deref() == Some("agent"), &self.model, &self.chrome)?,
        };
        let chrome = validate_open_chrome(chrome, profile.as_deref(), &url)?;
        let target = pane.or_else(|| self.default_placement_pane()); // FORK(caller)
        let block = |id: &str| Node::block(id, block::content_with_chrome(&browser, &url, profile.as_deref(), chrome.as_deref()));
        match place {
            "right" | "down" => {
                let target = target.ok_or("no pane to open the browser beside: make a space first (space.new), or use place \"tab\"")?;
                if self.model.tab_of(&target).is_none() {
                    return Err(format!("no pane {target:?}"));
                }
                let machine = self.model.space_of(&target).and_then(|s| s.machine.clone());
                self.require_document(machine.as_deref())?;
                let new = self.model.fresh_id_on("p", machine.as_deref());
                let axis = if place == "right" { Axis::Row } else { Axis::Column };
                if focus == Some(false) {
                    self.model.split_with_unfocused(&target, axis, block(&new));
                } else {
                    self.model.split_with(&target, axis, block(&new));
                }
                Ok(json!({ "browser": browser, "pane": new, "url": url }))
            }
            "tab" => {
                let space = target.as_deref().and_then(|p| self.model.space_of(p)).or_else(|| self.model.active_space()).map(|s| s.id.clone());
                // FORK(web-links): with no space open the page gets its own, as a person's new tab does.
                let Some(space) = space else {
                    self.require_document(None)?;
                    let (space, tab, new) = (self.model.fresh_id_on("sp", None), self.model.fresh_id_on("tb", None), self.model.fresh_id_on("p", None));
                    self.model.add_space(&space, "Web", &mods::home().to_string_lossy(), Tab::with_pane(&tab, "", block(&new)));
                    return Ok(json!({ "browser": browser, "pane": new, "tab": tab, "space": space, "url": url }));
                };
                let machine = self.machine_of(&space);
                self.require_document(machine.as_deref())?;
                let (tab, new) = (self.model.fresh_id_on("tb", machine.as_deref()), self.model.fresh_id_on("p", machine.as_deref()));
                // FORK(caller): don't yank focus out of another space unless explicitly asked.
                let effective_focus = match focus {
                    Some(explicit) => explicit,
                    None => !(self.caller_pane.is_some() && self.model.active.as_deref() != Some(space.as_str())),
                };
                self.add_new_tab(&space, Tab::with_pane(&tab, "", block(&new)), effective_focus);
                Ok(json!({ "browser": browser, "pane": new, "tab": tab, "space": space, "url": url }))
            }
            other => Err(format!("browser.open place is \"right\", \"down\" or \"tab\", not {other:?}")),
        }
    }

    /// FORK(browser-profiles): the block showing `browser`, in a tab.
    fn browser_content(&mut self, browser: &str) -> Option<&mut Content> {
        let pane = self.browser_pane(browser)?;
        let tab = self.model.tab_of(&pane)?.id.clone();
        match &mut self.model.tab_mut(&tab)?.root.find_mut(&pane)?.kind {
            Kind::Block { content } => Some(content),
            _ => None,
        }
    }

    /// FORK(browser-profiles): shows `browser`'s address in another profile.
    /// Its page can't move to another store, so a new page takes its place and
    /// the old one stays open for Undo (`profiles::UNDO`), with what was typed.
    fn switch_browser_profile(&mut self, browser: &str, wanted: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<Value, String> {
        if wanted.is_empty() {
            return Err("browser.switch_profile needs profile: a name or an id from settings.json, browser.profiles, or \"person\"".to_owned());
        }
        let profile = self.fork.browsers.named_profile(wanted)?;
        let pane = self.browser_pane(browser).ok_or_else(|| format!("no browser pane {browser:?}: see `herdr-app ls`"))?;
        self.require_document(self.model.space_of(&pane).and_then(|s| s.machine.clone()).as_deref())?;
        let Some(new) = self.fork.browsers.prepare_switch(browser, profile, &self.model, &self.chrome)? else {
            return Ok(json!({ "browser": browser, "switched": false }));
        };
        let old = self.browser_content(browser).and_then(|c| crate::browser::profiles::swap_block(c, browser, &new)).ok_or("the browser's pane went away")?;
        let number = self.fork.browsers.switched(old, &new.browser);
        let name = crate::browser::profiles::name_of(&crate::browser::prefs::get().profiles, new.profile.as_deref()).to_owned();
        let undo = json!({ "name": "browser.undo_profile", "args": { "browser": new.browser } });
        let ms = crate::browser::profiles::UNDO.as_millis() as u64;
        let spec = json!({ "kind": "toast", "notification": { "title": format!("Now in {name}"), "body": "Click to undo", "level": "info", "timeout": ms, "action": undo, "verb": "Undo" } });
        self.open_overlay(mods::new_overlay_id(), spec, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(crate::browser::profiles::UNDO).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.fork.browsers.end_undo(number) {
                    this.fork_after_sync(window, cx);
                }
            });
        })
        .detach();
        Ok(json!({ "browser": new.browser, "switched": true }))
    }

    /// FORK(browser-profiles): adds a profile and shows `browser`'s address in it.
    /// Nothing is added when the page can't move.
    fn new_browser_profile(&mut self, browser: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<Value, String> {
        let pane = self.browser_pane(browser).filter(|_| !self.fork.browsers.agent_profile(browser) && self.fork.browsers.info(browser, false).is_some());
        let pane = pane.ok_or_else(|| format!("no browser pane {browser:?} that can change profile: see `herdr-app ls`"))?;
        self.require_document(self.model.space_of(&pane).and_then(|s| s.machine.clone()).as_deref())?;
        let profile = self.fork.browsers.new_profile(name)?;
        self.switch_browser_profile(browser, profile.as_deref().unwrap_or("person"), window, cx)
    }

    /// FORK(browser-profiles): `browser`'s address in another profile, as a page
    /// right of its own in the same pane. Its own page stays.
    fn open_profile_beside(&mut self, browser: &str, wanted: &str) -> Result<Value, String> {
        let pane = self.browser_pane(browser).ok_or_else(|| format!("no browser pane {browser:?}: see `herdr-app ls`"))?;
        if self.fork.browsers.agent_profile(browser) {
            return Err("an agent's test browser keeps its own profile".to_owned());
        }
        // None: a page behind the one on screen that hasn't opened since the app started.
        let url = self.fork.browsers.page_url(browser).ok_or_else(|| format!("no open browser {browser:?}: see `herdr-app ls`"))?;
        let url = if url.is_empty() { "about:blank".to_owned() } else { url };
        let profile = self.fork.browsers.named_profile(wanted)?;
        self.require_document(self.model.space_of(&pane).and_then(|s| s.machine.clone()).as_deref())?;
        self.add_page_in(&pane, browser, &url, profile)
    }

    /// FORK(browser-profiles): what Settings does to one profile, or to Personal.
    fn change_browser_profile(&mut self, name: &str, a: &Value, window: &mut Window, cx: &mut Context<Self>) -> Result<Value, String> {
        let wanted = Self::arg(a, "profile").filter(|p| !p.is_empty()).ok_or_else(|| format!("{name} needs profile"))?;
        let id = self.fork.browsers.named_profile(wanted)?;
        if name == "browser.sign_out_profile" {
            return self.fork.browsers.sign_out_profile(id, cx);
        }
        let id = id.ok_or("Personal can't be renamed or deleted")?;
        if name == "browser.rename_profile" {
            crate::browser::profiles::rename(&id, Self::arg(a, "name").unwrap_or_default())?;
        } else {
            self.delete_browser_profile(&id, window, cx)?;
        }
        self.fork.browsers.share_profiles();
        Ok(Value::Null)
    }

    /// FORK(browser-profiles): closes the profile's pages, takes it off the
    /// list and deletes its data. Nothing changes when a page can't close, and
    /// no data goes while one is open: it could sign itself back in.
    fn delete_browser_profile(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let shows = |n: &&Node| block::is_in_profile(n, id);
        if self.chrome.walk().iter().any(shows) {
            return Err("the window's layout shows a page of this profile: take it out of the layout first".to_owned());
        }
        let holding: Vec<String> = self.model.tabs().flat_map(|t| t.root.walk()).filter(shows).map(|n| n.id.clone()).collect();
        // A pane with pages of other profiles too loses only this one's.
        let (mut stay, mut panes) = (Vec::new(), Vec::new());
        for pane in holding {
            self.require_document(self.model.space_of(&pane).and_then(|s| s.machine.clone()).as_deref())?;
            match self.pages_outside(&pane, id) {
                Some(pages) => stay.push((pane, pages)),
                None => panes.push(pane),
            }
        }
        for pane in &panes {
            if self.model.tab_of(pane).and_then(|t| t.root.find(pane)).is_some_and(|n| !n.closable()) {
                return Err("a page of this profile is in a pane that can't close".to_owned());
            }
        }
        self.leave_profile(id, &stay);
        for pane in panes {
            // A tab's last pane takes the tab along, and a space's last tab the space:
            // the person said yes to that in Settings, so it isn't asked again.
            match self.model.tab_of(&pane).filter(|t| t.root.panes().len() == 1).map(|t| t.id.clone()) {
                Some(tab) => self.dispatch("tab.close", &json!({ "id": tab, "confirmed": true }), true, &mut None, window, cx),
                None => self.dispatch("pane.close", &json!({ "pane": pane }), true, &mut None, window, cx),
            }
        }
        if self.model.tabs().flat_map(|t| t.root.walk()).any(|n| block::is_in_profile(n, id)) {
            return Err("a page of this profile didn't close, so the profile is still there".to_owned());
        }
        crate::browser::profiles::remove(id)?;
        self.fork.browsers.delete_profile_data(id, cx);
        Ok(())
    }

    /// FORK(browser-profiles): puts back the page `browser` replaced.
    fn undo_browser_profile(&mut self, browser: &str) -> Result<Value, String> {
        let pane = self.browser_pane(browser).ok_or("too late to undo: that page is closed")?;
        self.require_document(self.model.space_of(&pane).and_then(|s| s.machine.clone()).as_deref())?;
        let old = self.fork.browsers.undo_switch(browser).ok_or("too late to undo: switch back from the profile menu")?;
        self.browser_content(browser).and_then(|c| crate::browser::profiles::swap_block(c, browser, &old)).ok_or("the browser's pane went away")?;
        Ok(json!({ "browser": old.browser }))
    }

    /// Hands a program's link to the layout's `browser-links` handler as a click in the
    /// calling terminal (else the focused pane); with none, or when it passes, the link
    /// opens in the default web browser. `program` in the link tells the handler apart
    /// from a click. Other link handlers never see it: they were written for clicks.
    fn open_program_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<Value, String> {
        if !is_web_link(url) {
            return Err("browser.open_link opens http and https links".into());
        }
        let handlers: crate::links::Handlers = self.link_handlers.borrow().iter().filter(|(id, _)| id == fork_mods::BROWSER_LINKS).cloned().collect();
        let mut click = crate::links::resolve(url, None, false).click(&handlers).ok_or("browser.open_link: not a link")?;
        for (_, link) in &mut click.handlers {
            link["program"] = true.into();
        }
        let pane = self.default_placement_pane().unwrap_or_default();
        let address = self.model.address_of(&pane).unwrap_or_default();
        self.handle_link(&pane, &address, &click, window, cx);
        Ok(json!({ "ok": true }))
    }

    /// `browser.*` commands. Returns whether `dispatch` returns at once
    /// (every command but `browser.open`, which goes on through dispatch's
    /// common tail, as `terminal.open` does).
    pub(super) fn fork_dispatch(&mut self, name: &str, a: &Value, person: bool, reply: &mut Option<std::sync::mpsc::Sender<Value>>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match name {
            "browser.open" => {
                let focus = match a.get("focus") {
                    None | Some(Value::Null) => Ok(None),
                    Some(Value::Bool(b)) => Ok(Some(*b)),
                    Some(_) => Err("browser.open focus is true or false".to_owned()),
                };
                let r = focus.and_then(|focus| {
                    if named_open_refused(person, Self::arg(a, "profile")) {
                        return Err(PROFILES_SOCKET.to_owned());
                    }
                    self.open_browser(
                        Self::arg(a, "url").unwrap_or_default(),
                        Self::arg(a, "place").unwrap_or("right"),
                        Self::owned(a, "pane"),
                        Self::arg(a, "profile"),
                        Self::arg(a, "chrome"),
                        focus,
                    )
                });
                self.answer(r);
                return false;
            }
            // Off from anywhere; on only from the native dialog's Allow
            // (`ask_agent_access`; the pane button only opens it), never from
            // here: an agent can reach the socket and write mods. `person` here
            // means a mod's run(), a key or a menu, which agents can also write.
            "browser.agent_access" => {
                let b = Self::arg(a, "browser").unwrap_or_default().to_owned();
                let on = a.get("on").and_then(Value::as_bool).unwrap_or(false);
                let from = if person {
                    crate::browser::Source::Mod
                } else if on && crate::browser::dev_switch() {
                    #[cfg(all(debug_assertions, feature = "dev-agent-access"))]
                    tracing::warn!("browser: DEV SWITCH (dev-agent-access build): the control socket turns agent access on for {}", crate::browser::log_safe(&b));
                    crate::browser::Source::DevSwitch
                } else {
                    crate::browser::Source::Socket
                };
                let r = self.set_agent_access(&b, on, from);
                // Not through sync (nothing else changed), but the header, the
                // strip and the mods' data must show the new state at once.
                self.publish(cx);
                cx.notify();
                self.answer(r);
            }
            "browser.close" => {
                let b = Self::arg(a, "browser").unwrap_or_default();
                if let Some(pane) = self.browser_pane(b) {
                    if self.holds_several(&pane) {
                        return self.page_dispatch("browser.page_close", &json!({ "browser": b }), person, reply, window, cx);
                    }
                    self.dispatch("pane.close", &json!({ "pane": pane }), person, reply, window, cx);
                    return true;
                }
                let r = match self.chrome.walk().into_iter().find(|n| n.browser() == Some(b)) {
                    Some(n) => Err(format!("browser {b} is a block of the shown layout (node {:?}): hide it with layout.hide, or edit the layout", n.id)),
                    None => Err(format!("no browser {b:?}: see `herdr-app ls`")),
                };
                self.answer(r);
            }
            n if pages::is_page_command(n) => return self.page_dispatch(n, a, person, reply, window, cx),
            // FORK(browser-links): a program's link takes the way a click on it takes.
            "browser.open_link" => {
                let r = self.open_program_link(Self::arg(a, "url").unwrap_or_default(), window, cx);
                self.answer(r);
            }
            // FORK(browser-profiles): the same address as another account. The common
            // tail opens the new page (`fork_after_sync`) and saves the tab.
            "browser.switch_profile" | "browser.undo_profile" | "browser.new_profile" => {
                let b = Self::owned(a, "browser").or_else(|| self.focused_browser()).unwrap_or_default();
                let r = if !person {
                    Err(PROFILES_SOCKET.to_owned())
                } else if a.get("browser").is_some_and(|b| !b.is_string() && !b.is_null()) {
                    // Never the page the person is on in place of one a mod meant to name.
                    Err(format!("{name}: browser is an id from `herdr-app ls`"))
                } else if name == "browser.undo_profile" {
                    self.undo_browser_profile(&b)
                } else if name == "browser.new_profile" {
                    self.new_browser_profile(&b, Self::arg(a, "name").unwrap_or_default(), window, cx)
                } else if a.get("beside").is_some_and(|b| !b.is_boolean() && !b.is_null()) {
                    Err("browser.switch_profile beside is true or false".to_owned())
                } else if a.get("beside").and_then(Value::as_bool) == Some(true) {
                    self.open_profile_beside(&b, Self::arg(a, "profile").unwrap_or_default())
                } else {
                    self.switch_browser_profile(&b, Self::arg(a, "profile").unwrap_or_default(), window, cx)
                };
                self.answer(r);
                return false;
            }
            "browser.rename_profile" | "browser.sign_out_profile" | "browser.delete_profile" | "browser.count_profile_data" => {
                let r = if !person {
                    Err(PROFILES_SOCKET.to_owned())
                } else if name == "browser.count_profile_data" {
                    self.fork.browsers.count_profile_data(cx)
                } else {
                    self.change_browser_profile(name, a, window, cx)
                };
                self.answer(r);
                return false;
            }
            "browser.agent_browser_setup" => self.answer(crate::browser::agent_browser_setup()),
            // The focused page's whole url onto the clipboard, from Herdr's own
            // record (CAM-2531). Never in the arm below, which copies a reply's
            // url into the tab document and answers with it: this command's
            // reply and errors carry no part of the url.
            "browser.copy_url" => {
                let focused = self.focused_browser();
                let url = focused.as_deref().and_then(|b| self.fork.browsers.page_url(b));
                let r = crate::browser::copy_url(person, focused, url).map(|(url, reply)| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(url));
                    reply
                });
                self.answer(r.map_err(str::to_owned));
            }
            "browser.find" | "browser.extension_action" | "browser.print" | "browser.markdown" => {
                let b = if let Some(pane) = Self::arg(a, "pane") {
                    let found = self.model.tabs().flat_map(|t| t.root.walk()).find(|n| n.id == pane).and_then(|n| n.browser()).map(str::to_owned);
                    match found {
                        Some(browser) => browser,
                        None => {
                            self.answer(Err(format!("pane {pane:?} is not a browser pane")));
                            return true;
                        }
                    }
                } else {
                    Self::owned(a, "browser").or_else(|| self.focused_browser()).unwrap_or_default()
                };
                // Starting an agent is the person's alone, on any page.
                if name == "browser.markdown" && !person && a.get("to").and_then(serde_json::Value::as_str) == Some("agent") {
                    self.answer(Err(MARKDOWN_AGENT_SOCKET.to_owned()));
                    return true;
                }
                // The socket converts only test-profile pages (CAM-2836): a
                // guard against an agent copying a signed-in page by accident,
                // not against a mod (a mod's run() counts as the person's,
                // like copy_url's R3 gap).
                if name == "browser.markdown" && !person && !b.is_empty() && !self.fork.browsers.agent_profile(&b) {
                    self.answer(Err(MARKDOWN_REFUSED_SOCKET.to_owned()));
                    return true;
                }
                let r = if name == "browser.find" && should_open_find_bar(a) {
                    self.open_browser_find(&b, window, cx)
                } else if name == "browser.markdown" {
                    #[cfg(all(target_os = "macos", feature = "browser-pane"))]
                    {
                        self.fork.browsers.markdown_with_reply(&b, a, reply)
                    }
                    #[cfg(not(all(target_os = "macos", feature = "browser-pane")))]
                    {
                        let _ = &reply;
                        self.fork.browsers.command(name, &b, a)
                    }
                } else {
                    self.fork.browsers.command(name, &b, a)
                };
                self.answer(r);
            }
            "browser.navigate" | "browser.back" | "browser.forward" | "browser.reload" | "browser.devtools" | "browser.zoom" | "browser.viewport" | "browser.open_external" => {
                // Zoom and viewport default to the focused browser (keys.json's `browser` keys name none).
                let b = Self::owned(a, "browser").or_else(|| self.focused_browser()).unwrap_or_default();
                // `quiet` (CAM-3202, navigate and devtools): checked before the command acts.
                let quiet = match crate::browser::quiet_arg(name, a) {
                    Ok(q) => q,
                    Err(e) => {
                        self.answer(Err(e));
                        return true;
                    }
                };
                // A socket caller can't silence devtools on a signed-in page.
                let quiet = crate::browser::quiet_for(quiet, person, self.fork.browsers.agent_profile(&b));
                let r = self.fork.browsers.command(name, &b, a);
                if let Some(url) = r.as_ref().ok().and_then(|v| v.get("url")).and_then(Value::as_str) {
                    let url = url.to_owned();
                    self.save_browser_url(&b, &url);
                }
                // The engine's word for the person (WebKit: its inspector is Safari's);
                // a quiet caller still gets it in the reply.
                if let Some(note) = r.as_ref().ok().filter(|_| !quiet).and_then(|v| v.get("note")).and_then(Value::as_str) {
                    let note = note.to_owned();
                    self.layout_notice("Web Inspector", &note, window, cx);
                }
                self.answer(r);
            }
            other => self.answer(Err(format!("unknown command {other:?}"))),
        }
        true
    }

    /// Whether a pane's header (the URL bar / toolbar) should be omitted
    /// because it is an approved chromeless trusted loopback Astrolabe surface.
    pub(super) fn fork_hide_pane_header(&self, content: Option<&Content>) -> bool {
        let Some(b) = content.and_then(block::block_ref) else { return false };
        should_hide_chrome_ref(b, self.fork.browsers.is_chromeless(b.browser))
    }

    /// The top header row height for `pane_grip`: chromeless panes use the
    /// slim native strip height (`CHROMELESS_HEADER`) so the 18px hover grip
    /// sits strictly above the webview, never over the page.
    pub(super) fn fork_grip_row(&self, content: Option<&Content>, header_row: Option<f32>) -> Option<f32> {
        if self.fork_hide_pane_header(content) {
            Some(CHROMELESS_HEADER)
        } else if self.has_head_rows(content) || self.fork_own_head(content) {
            header_row.map(|_| HEAD_ROWS.0) // the first row: the tabs
        } else {
            header_row
        }
    }

    /// Whether `sheet-pane` draws a browser pane's header in two rows, the page
    /// tabs and then the bar: on the astrolabe layout (`stillMarks` in its `fork.js`).
    fn has_head_rows(&self, content: Option<&Content>) -> bool {
        head_rows(self.chrome.terminal_menu.as_deref(), content)
    }

    /// Whether a pane's grip sits at the end of its first header row, off the
    /// tabs there, and not at its center.
    pub(super) fn fork_grip_at_end(&self, pane: &str) -> bool {
        self.model.active_tab().and_then(|t| t.root.find(pane)).is_some_and(|n| self.has_head_rows(n.content()) || self.fork_own_head(n.content()))
    }

    /// Whether the pane's mod draws the header itself: the window then draws none.
    /// Also while the pane fills its tab: the fill button (`fork_fill`) says so and ends that.
    pub(super) fn fork_own_head(&self, content: Option<&Content>) -> bool {
        let menu = self.chrome.terminal_menu.as_deref();
        // FORK(mod-kit): so does a mod that takes its rows from the kit.
        let kit = |name: &str| self.view_mod(name).is_some_and(|m| crate::fork::kit::imports(m, "toolbar.js"));
        own_head(menu, content) || (menu == Some("astrolabe-menu") && matches!(content, Some(Content::Mod { name, .. }) if kit(name)))
    }

    /// The height of a pane's header: room for both rows of a browser pane's.
    pub(super) fn fork_head_height(&self, content: Option<&Content>, height: f32) -> f32 {
        if self.has_head_rows(content) { height.max(HEAD_ROWS.0 + HEAD_ROWS.1) } else { height }
    }

    /// The page's whole address in a browser pane's header (CAM-2531),
    /// painted by the window after the bar's mod, into the spot the bar's
    /// `nativeView("address", id)` reports (`element::spot`, inside this
    /// header). The text comes from Herdr's own record (`page_url`) and goes
    /// to the screen, and to the bar's own mod when the person opens the box
    /// (`address::for_bar`): `address::painted_text` gives the host while a
    /// shot renders. None for a pane whose block isn't this window's browser.
    pub(super) fn fork_header_address(&self, n: &Node) -> Option<AnyElement> {
        let b = n.content().and_then(block::block_ref)?;
        if !self.fork.browsers.owns(&n.id, b.browser) {
            return None;
        }
        let url = self.fork.browsers.page_url(b.browser).filter(|u| !u.is_empty())?;
        let browser = b.browser.to_owned();
        crate::browser::address::in_header(&browser, &url);
        // Accessibility clients get the host alone (CAM-2562), never the
        // whole address the canvas paints.
        let label = crate::browser::address::a11y_host_label(&url);
        Some(
            div()
                .id(SharedString::from(format!("browser-address-{browser}")))
                .role(gpui::Role::Label)
                .aria_label(label)
                .absolute()
                .inset_0()
                .child(
                    canvas(|_, _, _| {}, move |header, _, window, cx| {
                        if let Some(spot) = crate::browser::element::spot(crate::browser::element::Kind::Address, &browser, header) {
                            crate::browser::address::box_closed(&browser);
                            paint_address(&browser, &url, spot, window, cx);
                        } else if crate::browser::address::cover_box() {
                            // A shot goes to any control client: the open box, which holds the whole address, is not in it.
                            // Opaque, whatever the theme's background is: the box is drawn below.
                            window.paint_quad(gpui::fill(header, Hsla { a: 1.0, ..c("background") }));
                        }
                    })
                    .absolute()
                    .inset_0(),
                )
                .into_any_element(),
        )
    }

    /// Slim native Herdr header strip for an approved chromeless trusted
    /// loopback pane. Replaces the browser URL bar + toolbar with a 24px
    /// native strip above the webview that hosts `pane_grip` (drag-to-move)
    /// without overlapping the WKWebView and opens Herdr's pane context menu
    /// (Rename, Split, Zoom, Close) on right-click.
    pub(super) fn fork_chromeless_header(&self, n: &Node, cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = n.content().and_then(block::block_ref)?;
        if !should_hide_chrome_ref(b, self.fork.browsers.is_chromeless(b.browser)) {
            return None;
        }
        let pane_id = n.id.clone();
        let focus_id = pane_id.clone();
        let menu_id = pane_id.clone();
        let title = n
            .title
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| {
                self.fork
                    .browsers
                    .info(b.browser, false)
                    .and_then(|i| i.get("title").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned))
            })
            .unwrap_or_else(|| "Astrolabe".to_owned());
        Some(
            div()
                .id(SharedString::from(format!("chromeless-head-{pane_id}")))
                .flex_none()
                .h(settings::z(CHROMELESS_HEADER))
                .w_full()
                .pl(settings::z(10.0))
                .pr(settings::z(self.fork_fill_room(&n.id, 10.0)))
                .flex()
                .flex_row()
                .items_center()
                .bg(c("background"))
                .border_b_1()
                .border_color(c("border"))
                .text_size(settings::z(11.0))
                .text_color(c("dim"))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.run_as("pane.focus", json!({ "pane": focus_id }), true, window, cx);
                    }),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                        this.open_menu("pane", json!({ "pane": menu_id }), Some(ev.position), window, cx);
                        cx.stop_propagation();
                    }),
                )
                .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(title))
                .into_any_element(),
        )
    }

    /// A browser pane in the mods' `panes` list: its page, no terminal.
    pub(super) fn fork_pane_json(&self, p: &Node, tab: &str, focused: bool, zoomed: bool) -> Option<Value> {
        let b = p.content().and_then(block::block_ref)?;
        let chromeless = should_hide_chrome_ref(b, self.fork.browsers.is_chromeless(b.browser));
        let (browser, url) = (b.browser, b.url);
        // A browser that isn't open: its saved url as scheme and host (codes
        // and magic links stay in the tab document only; an open one's comes
        // from `info`, which is scheme and host too).
        let url = &crate::browser::public_url(url);
        let info = self.fork.browsers.info(browser, focused);
        let field = |k: &str| info.as_ref().and_then(|i| i.get(k)).and_then(Value::as_str).filter(|v| !v.is_empty()).map(str::to_owned);
        let title = field("title").or_else(|| if info.is_none() { self.fork.browsers.saved_title(browser) } else { None }).or_else(|| field("url")).unwrap_or_else(|| url.clone());
        Some(json!({ "pane": p.id, "terminal": null, "browser": browser, "url": field("url").unwrap_or_else(|| url.clone()),
            "chrome": if chromeless { "none" } else { "full" }, "extensions": self.fork.browsers.has_loaded_extensions(),
            "handle": p.content().and_then(crate::browser::pages::handle), "pages": self.pages_json(p), "closed_pages": self.closed_pages_json(&p.id),
            "tab": tab, "title": title, "name": p.title, "focused": focused, "zoomed": zoomed, "movable": self.pane_movable(&p.id) }))
    }

    /// Non-browser mod panes in `c` (`Content::Mod { name, .. }`), for `ls` callers such as
    /// `study-panes` to reuse an already-open pane in the active tab.
    fn mod_panes_status(c: &Tab) -> Vec<Value> {
        c.root
            .panes()
            .into_iter()
            .filter_map(|n| {
                let content = n.content()?;
                if block::block_ref(content).is_some() {
                    return None;
                }
                let Content::Mod { name, .. } = content else { return None };
                Some(json!({ "pane": n.id, "mod": name, "name": n.title }))
            })
            .collect()
    }

    /// A tab in `herdr-app status`, with its browser blocks and non-browser mod panes.
    pub(super) fn fork_status_tab(&self, mut tab: Value, c: &Tab) -> Value {
        let browsers: Vec<Value> = c
            .root
            .walk()
            .into_iter()
            .filter_map(|n| n.content().and_then(block::block_ref).map(|b| browser_status(self.fork.browsers.info(b.browser, false), b.browser, &n.id, b.url)))
            .collect();
        if !browsers.is_empty() {
            tab["browsers"] = json!(browsers);
        }
        let mods = Self::mod_panes_status(c);
        if !mods.is_empty() {
            tab["mods"] = json!(mods);
        }
        tab
    }

    /// `herdr-app status`, with every open browser.
    pub(super) fn fork_status_world(&self, mut world: Value) -> Value {
        let focused = self.model.focused_pane();
        let browsers = self.fork.browsers.list(focused.as_deref());
        if !browsers.is_empty() {
            world["browsers"] = json!(browsers);
        }
        world
    }

    /// A browser block's view. An agent-profile browser gets Herdr's own
    /// header: the test-profile warning, the agent-access state, and the
    /// button that opens the native dialog (the only way agent access turns
    /// on). Whether to draw it comes from the open browser (fixed when it
    /// opened), never the block's `profile`: agents can edit layouts, and
    /// removing the field must not hide the marker while access is on.
    ///
    /// The body is the `browser-prototype` mod's copy for this block, which
    /// draws the placeholder and says where the page goes (`nativeView`),
    /// with the page painted after it every frame (`browser::page`,
    /// `browser::element`). The window draws the body itself when the page
    /// can't show here (`Browsers::drawn_by_mod`).
    pub(super) fn fork_render_browser(&self, n: &Node, browser: &str, url: &str, cx: &mut Context<Self>) -> AnyElement {
        let id = n.id.clone();
        let has_agent = self.fork.browsers.agent_state(browser).is_some();
        let chromeless = n
            .content()
            .and_then(block::block_ref)
            .is_some_and(|b| should_hide_chrome_ref(b, self.fork.browsers.is_chromeless(browser)));
        let show_agent_bar = has_agent && !chromeless;
        let find_open = self.fork.find_state.is_open_for(browser);
        // On the astrolabe layout the header's puzzle piece opens them; a block in the layout has no header.
        let in_header = self.has_head_rows(n.content()) && self.model.tab_of(&n.id).is_some();
        let has_extensions = !in_header && self.fork.browsers.has_loaded_extensions();
        let bar = if show_agent_bar {
            Some(self.agent_bar(&n.id, browser, cx))
        } else if should_show_person_bar(has_agent, chromeless, find_open, has_extensions) {
            Some(self.person_bar(&n.id, browser, find_open, has_extensions, cx))
        } else {
            None
        };
        let look = crate::browser::Look { surface: c("surface"), text: c("foreground"), dim: c("dim") };
        let root = self.copies.get(&n.id).and_then(|c| c.root.clone());
        let owns = self.fork.browsers.owns(&n.id, browser);
        let body = if let Some(root) = root.filter(|_| !self.fork.prototype_edited && self.fork.browsers.drawn_by_mod(&n.id, browser)) {
            // An empty or failed page shows the mod's words: its view, bare white, hides.
            let place = (owns && !self.fork.browsers.is_bare(browser)).then(|| crate::browser::page(browser, false, look.surface)).flatten();
            // The mod's root as `render_slot` draws a pane mod, without its
            // click handler: that one focuses the pane as a mod that keeps the
            // keyboard (publish, save), and the handler below would at once undo
            // it, so one click wrote the session twice (cameronsjo/herdr-app#43).
            let slot = div()
                .size_full()
                .key_context(super::key_context("Mod", "mod", block::BROWSER_MOD))
                // A layout block (not a tab's pane or an overlay's): as
                // `render_slot` does, a bare click leaves the keyboard with the
                // focused pane.
                .when(self.model.tab_of(&n.id).is_none() && !self.overlays.iter().any(|o| o.layout.as_ref().is_some_and(|l| l.find(&n.id).is_some())), |d| {
                    d.capture_any_mouse_down(cx.listener(|_, _, window, cx| cx.defer_in(window, |this, window, cx| this.refocus_pane(window, cx))))
                })
                .child(root);
            div().size_full().relative().child(slot).children(place).into_any_element()
        } else {
            // The window's own placeholder. Also when the mod didn't load (the mods' VM
            // failed, a broken edit) or was edited: the page then fills the body, so it
            // never depends on the mod runtime or code Herdr didn't ship.
            // A page that didn't load says why there instead.
            let fill = (owns && !self.fork.browsers.is_bare(browser)).then(|| crate::browser::page(browser, true, look.surface)).flatten();
            div().size_full().relative().child(self.fork.browsers.element(&n.id, browser, url, look)).children(fill).into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(bar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    // The page takes clicks itself once it shows; until then a click focuses the
                    // pane and gives the page the keyboard: a browser pane's keyboard is its
                    // page's, never the mod's (`focused_pane` stays None).
                    .on_any_mouse_down(cx.listener(move |this, _, window, cx| {
                        if this.model.tab_of(&id).is_none() {
                            return;
                        }
                        if this.model.focused_pane().as_deref() != Some(id.as_str()) {
                            this.model.focus_pane(&id);
                        }
                        this.focused_pane = None;
                        this.sync(window, cx);
                    }))
                    .child(body),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it brings `gpui::test`, which shadows `#[test]`.
    use super::{
        CHROMELESS_HEADER, FindBarKey, FindBarState, browser_status, classify_find_bar_key, find_bar_command_args,
        head_rows, header_over, own_head, is_web_link, named_open_refused, needs_model_pane, should_hide_chrome, should_open_find_bar, should_show_agent_bar,
        should_show_person_bar, structural, validate_open_chrome,
    };
    use crate::browser::block;
    use crate::layout::Content;
    use serde_json::json;

    #[test]
    fn a_link_from_macos_waits_for_the_tabs_and_opens_one() {
        crate::window::fork_mods::tests::in_own_process("window::fork_browser::tests", "web_link_opens_a_tab");
    }

    #[gpui::test]
    fn web_link_opens_a_tab(cx: &mut gpui::TestAppContext) {
        if !crate::window::fork_mods::tests::running_alone("web_link_opens_a_tab") || !crate::browser::AVAILABLE {
            return;
        }
        let (view, cx) = crate::window::tests::open_window(cx, "unused", "", json!({ "id": "root", "type": "block", "content": { "tab": "active" } }));
        let pages = |this: &super::AppWindow| this.model.tabs().flat_map(|t| t.root.walk()).filter(|n| crate::browser::block::BrowserNode::browser(*n).is_some()).count();
        view.update(cx, |this, _| this.documents.entry(String::new()).or_default().available = false);
        crate::browser::web_links::send("about:blank");
        cx.run_until_parked();
        view.update(cx, |this, _| {
            assert_eq!(pages(this), 0, "the tabs aren't here yet");
            this.documents.entry(String::new()).or_default().available = true;
        });
        cx.executor().advance_clock(super::LAYOUT_LOOK);
        cx.run_until_parked();
        // No space was open: the page has its own. The next link goes there too.
        view.update(cx, |this, _| assert_eq!((pages(this), this.model.active_space().map(|s| s.name.as_str())), (1, Some("Web"))));
        crate::browser::web_links::send("about:blank");
        cx.run_until_parked();
        view.update(cx, |this, _| assert_eq!((pages(this), this.model.spaces.len()), (2, 1)));
    }

    #[test]
    fn only_a_browser_pane_on_the_astrolabe_layout_has_two_header_rows() {
        let page = Content::Mod { name: block::BROWSER_MOD.into(), props: json!({ "browser": "b1" }) };
        let other = Content::Mod { name: "astrolabe-doc".into(), props: json!({}) };
        assert!(head_rows(Some("astrolabe-menu"), Some(&page)));
        assert!(!head_rows(Some("menu"), Some(&page)) && !head_rows(None, Some(&page)));
        assert!(own_head(Some("astrolabe-menu"), Some(&other)) && !own_head(Some("menu"), Some(&other)) && !own_head(Some("astrolabe-menu"), Some(&page)));
        assert!(!head_rows(Some("astrolabe-menu"), Some(&other)) && !head_rows(Some("astrolabe-menu"), None));
    }

    #[test]
    fn browser_status_gives_only_the_host() {
        let saved = "https://example.test/cb?step=2&id=42#top";
        assert_eq!(browser_status(None, "b1", "p1", saved), serde_json::json!({ "browser": "b1", "pane": "p1", "url": "https://example.test" }));
        let with_user = "https://me:pw@example.test/cb?step=2";
        assert_eq!(browser_status(None, "b1", "p1", with_user)["url"], "https://example.test");
        let magic = "https://example.test/login/MADEUPPATHTOKEN0001?x=1";
        assert_eq!(browser_status(None, "b1", "p1", magic)["url"], "https://example.test");
        // An open page: `info` is already host only; status cuts it again.
        let open = serde_json::json!({ "url": "https://example.test/cb?step=2", "title": "T" });
        assert_eq!(browser_status(Some(open), "b1", "p1", saved)["url"], "https://example.test");
    }

    #[test]
    fn only_the_person_opens_a_named_profile() {
        for ok in [None, Some("person"), Some("agent")] {
            assert!(!named_open_refused(false, ok), "{ok:?}");
        }
        for named in ["Work", "Agent", "Personal", "0F6B1C52-1111-4A6E-9A53-6D6A3C1E0A01"] {
            assert!(named_open_refused(false, Some(named)), "{named:?}");
            assert!(!named_open_refused(true, Some(named)), "{named:?}");
        }
    }

    #[test]
    fn a_hover_header_is_never_drawn_over_a_browser_pane() {
        let browser = block::content("b1", "https://example.test/", Some("agent"));
        assert!(!header_over(true, Some(&browser)), "a hover header would sit on the agent header");
        assert!(!header_over(false, Some(&browser)));
        let terminal = Content::Terminal { terminal: "t1".into() };
        assert!(header_over(true, Some(&terminal)));
        assert!(!header_over(false, Some(&terminal)));
    }

    #[test]
    fn browser_commands_are_structural_and_open_beside_a_pane_needs_one() {
        assert!(structural("browser.open") && structural("browser.close"));
        assert!(!structural("browser.navigate"));
        assert!(needs_model_pane("browser.open", &json!({})));
        assert!(!needs_model_pane("browser.open", &json!({ "place": "tab" })));
        assert!(!needs_model_pane("browser.open", &json!({ "pane": "p1" })));
        assert!(!needs_model_pane("browser.close", &json!({})));
    }

    #[test]
    fn open_link_takes_only_whole_web_addresses() {
        assert!(is_web_link("https://example.com/a?b#c") && is_web_link("HTTP://localhost:3000"));
        for no in ["", "https://", "file:///etc/passwd", "javascript:alert(1)", "-a Calculator", "https://a.test/b c", "https://a.test/\n"] {
            assert!(!is_web_link(no), "{no:?}");
        }
    }

    #[test]
    fn browser_open_refuses_chromeless_for_every_profile_and_url() {
        // CAM-2564: chromeless panes are refused until a shipped surface needs them.
        let urls = [
            "http://127.0.0.1:48110/session/pi-live",
            "http://127.0.0.1:48110/doc/architecture.md",
            "https://example.com/",
            "http://localhost:48110/session/pi-live",
            "http://127.0.0.1:48110/session/../admin",
        ];
        for url in urls {
            for profile in [None, Some("agent")] {
                assert!(validate_open_chrome(Some("none"), profile, url).is_err(), "browser.open must refuse chrome=none: {profile:?} {url}");
                assert_eq!(validate_open_chrome(Some("full"), profile, url), Ok(None));
                assert_eq!(validate_open_chrome(None, profile, url), Ok(None));
            }
            // The person profile is refused by its own rule, whatever the URL.
            let person = validate_open_chrome(Some("none"), None, url).unwrap_err();
            assert!(person.contains("person's browser"), "{person}");
            assert_ne!(validate_open_chrome(Some("none"), Some("agent"), url).unwrap_err(), person);
        }
        // Unknown chrome values are rejected.
        assert!(validate_open_chrome(Some("minimal"), Some("agent"), urls[0]).is_err());
    }

    #[test]
    fn a_saved_chromeless_block_keeps_its_url_bar_and_test_profile_banner() {
        // A layout file or a mod's layout edit may still carry chrome: "none";
        // the block loads, with full chrome, for every profile and URL.
        for url in [
            "http://127.0.0.1:48110/session/pi-live",
            "http://127.0.0.1:48110/doc/architecture.md",
            "https://example.com/",
            "http://127.0.0.1:48110@evil.test/session/pi-live",
        ] {
            for profile in [None, Some("person"), Some("agent")] {
                let b = block::BrowserBlock {
                    browser: "b1".into(),
                    url: url.into(),
                    profile: profile.map(Into::into),
                    chrome: Some("none".into()),
                };
                assert!(!should_hide_chrome(&b, None), "URL bar must show before open: {profile:?} {url}");
                assert!(should_show_agent_bar(true, &b, None), "test-profile banner must show before open: {profile:?} {url}");
                assert!(!should_hide_chrome(&b, Some(false)), "URL bar must show while open: {profile:?} {url}");
                assert!(should_show_agent_bar(true, &b, Some(false)), "test-profile banner must show while open: {profile:?} {url}");
            }
        }
    }

    #[test]
    fn chromeless_header_strip_keeps_pane_grip_strictly_above_webview_so_hover_never_covers_it() {
        // `pane_grip` is 18px tall, centered vertically in `row`:
        // top = (row - 18) / 2, bottom = top + 18.
        let grip_h = 18.0_f32;
        let grip_top = (CHROMELESS_HEADER - grip_h) / 2.0;
        let grip_bottom = grip_top + grip_h;
        assert!(
            grip_bottom < CHROMELESS_HEADER,
            "pane_grip bottom ({grip_bottom}) must be strictly above webview top ({CHROMELESS_HEADER})"
        );
    }

    #[test]
    fn person_find_and_extension_bar_rules() {
        // Empty/null args open the interactive inline find bar (e.g. Cmd+F).
        assert!(should_open_find_bar(&serde_json::Value::Null));
        assert!(should_open_find_bar(&json!({})));
        assert!(should_open_find_bar(&json!({ "pane": "p1" })));
        // Explicit query or clear executes browser.find directly.
        assert!(!should_open_find_bar(&json!({ "query": "hello" })));
        assert!(!should_open_find_bar(&json!({ "clear": true })));

        // Person profile shows bar when find is open or extensions are loaded.
        assert!(!should_show_person_bar(false, false, false, false));
        assert!(should_show_person_bar(false, false, true, false));
        assert!(should_show_person_bar(false, false, false, true));
        assert!(should_show_person_bar(false, false, true, true));

        // Agent profile and chromeless panes NEVER show the person bar.
        assert!(!should_show_person_bar(true, false, true, true));
        assert!(!should_show_person_bar(false, true, true, true));
    }

    #[test]
    fn find_bar_keys_commands_and_focus_state_behave_consistently() {
        assert_eq!(classify_find_bar_key("escape", false), FindBarKey::Dismiss);
        assert_eq!(classify_find_bar_key("Escape", true), FindBarKey::Dismiss);
        assert_eq!(classify_find_bar_key("enter", false), FindBarKey::Next);
        assert_eq!(classify_find_bar_key("return", false), FindBarKey::Next);
        assert_eq!(classify_find_bar_key("enter", true), FindBarKey::Previous);
        assert_eq!(classify_find_bar_key("Return", true), FindBarKey::Previous);
        assert_eq!(classify_find_bar_key("a", false), FindBarKey::Ignore);

        assert_eq!(find_bar_command_args("", None), json!({ "clear": true }));
        assert_eq!(find_bar_command_args("", Some(true)), json!({ "clear": true }));
        assert_eq!(find_bar_command_args("needle", None), json!({ "query": "needle" }));
        assert_eq!(find_bar_command_args("needle", Some(false)), json!({ "query": "needle", "backwards": false }));
        assert_eq!(find_bar_command_args("needle", Some(true)), json!({ "query": "needle", "backwards": true }));

        let mut state = FindBarState::default();
        assert!(!state.is_open_for("b1"));
        state.open("b1", true);
        assert!(state.is_open_for("b1"));
        assert!(state.previous_focus_was_page);
        // Re-opening on the same pane preserves the original focus origin.
        state.open("b1", false);
        assert!(state.previous_focus_was_page);
        // Switching to another pane updates the focus origin.
        state.open("b2", false);
        assert!(!state.is_open_for("b1"));
        assert!(state.is_open_for("b2"));
        assert!(!state.previous_focus_was_page);
        assert_eq!(state.dismiss(), (Some("b2".to_owned()), false));
        assert_eq!(state.dismiss(), (None, false));

        assert!(super::should_restore_find_focus(true, false, true, false));
        assert!(super::should_restore_find_focus(false, true, false, true));
        assert!(!super::should_restore_find_focus(false, true, true, true));
        assert!(!super::should_restore_find_focus(false, true, false, false));
        assert!(!super::should_restore_find_focus(false, false, false, true));
    }
}

/// A browser block runs as an ordinary mod: the shipped `browser-prototype`
/// (cameronsjo/herdr-app#4).
#[cfg(test)]
mod window_tests {
    use crate::browser::block::BROWSER_MOD;
    use serde_json::json;

    /// The test alone in a process of its own, on a fresh app home (a window takes
    /// the app home and the mods' request channel, which are process-wide); the
    /// fork's one copy of upstream's helper is in `fork_mods`.
    fn in_own_process(name: &str) {
        crate::window::fork_mods::tests::in_own_process("window::fork_browser::window_tests", name);
    }

    fn running_alone(name: &str) -> bool {
        crate::window::fork_mods::tests::running_alone(name)
    }

    #[test]
    fn a_browser_block_runs_the_browser_prototype_mod() {
        in_own_process("window_runs_the_browser_prototype_mod");
    }

    #[gpui::test]
    fn window_runs_the_browser_prototype_mod(cx: &mut gpui::TestAppContext) {
        if !running_alone("window_runs_the_browser_prototype_mod") {
            return;
        }
        let home = crate::mods::app_dir();
        assert!(std::env::var_os("HERDR_APP_HOME").is_some_and(|h| home == std::path::Path::new(&h)), "never the real app home");
        crate::mods::write_workspace().unwrap();
        std::fs::create_dir_all(home.join("layouts")).unwrap();
        // A browser block in the tree, a floating one (float_mod adds a
        // `float` prop), a stack header and a real mod beside them.
        let layout = json!({ "id": "root", "type": "row", "children": [
            { "id": "page", "type": "block", "content": { "mod": BROWSER_MOD, "props": { "browser": "b1", "url": "about:blank" } } },
            { "id": "other", "type": "block", "content": { "mod": "frame-none" } },
            // A stack whose header is a browser-prototype mod with a url: its
            // copy goes through mod_props too.
            { "id": "st", "type": "stack", "active": "s1",
              "header": { "content": { "mod": BROWSER_MOD, "props": { "browser": "b3", "url": "https://example.test/h?code=7" } } },
              "children": [ { "id": "s1", "type": "block", "content": { "mod": "frame-none" } } ] } ],
          "floating": [ { "id": "f", "content": { "mod": BROWSER_MOD, "props": { "browser": "b2", "url": "https://example.test/cb?code=42" } } } ] });
        std::fs::write(home.join("layouts/browsers.json"), layout.to_string()).unwrap();
        cx.update(crate::mods::init);
        let requests = crate::mods::install_policy();
        crate::mods::set_shared("layout".into(), json!("browsers"));
        crate::mods::set_shared("frame.welcomed".into(), json!("test"));
        let (view, cx) = cx.add_window_view(|window, cx| super::AppWindow::with_file_events(crate::hc::offline(), requests, Some(crate::files::FileEvents::for_test(home.clone())), window, cx));
        cx.run_until_parked();
        view.update(cx, |this, _| {
            assert_eq!(this.layout_name, "browsers");
            let (_, shown) = this.visible();
            assert!(shown.iter().any(|(s, i)| s == "page" && i.name == BROWSER_MOD), "visible: {:?}", shown.iter().map(|(s, _)| s).collect::<Vec<_>>());
            assert!(shown.iter().any(|(s, i)| s == "st#header" && i.name == BROWSER_MOD), "the stack header's copy is visible");
            let page = this.copies.get("page").expect("the browser block's mod copy");
            assert_eq!(page.inst.name, BROWSER_MOD);
            // It loaded: `herdr-native` (nativeView) resolves in the mods' VM.
            assert!(page.root.is_some() && page.error.is_none(), "browser-prototype did not load: {:?}", page.error);
            assert!(super::missing_mods("browsers").iter().all(|m| m != BROWSER_MOD), "the mod ships with Herdr");
        });
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        if crate::browser::AVAILABLE {
            // Regression (cameronsjo/herdr-app#68): the placement canvas must sit on the block
            // (inset_0), not below it at its static flex position, so nativeView's report lands inside.
            let (offset, size) = crate::browser::element::debug_held(crate::browser::element::Kind::Browser, "b1").expect("nativeView placed b1 inside its block");
            assert_eq!(offset, gpui::point(gpui::px(0.0), gpui::px(0.0)));
            assert!(size.width > gpui::px(0.0) && size.height > gpui::px(0.0), "non-empty spot: {size:?}");
        }
        view.update(cx, |this, _| {
            let (_, shown) = this.visible();
            // No copy's props hold a page's url, the float's included.
            let owned = this.owned_mods();
            for (slot, i) in shown.iter().map(|(s, i)| (s, i)).chain(owned.iter()) {
                assert!(i.props.get("url").is_none(), "{slot} got a url: {}", i.props);
            }
            assert_eq!(owned.get(&super::floats::slot("f")).map(|i| &i.props["float"]), Some(&json!("f")));
        });
        // A new VM (memory restart) keeps the catalog, or every page shows "did not load".
        cx.update(|window, cx| view.update(cx, |this, cx| assert!(this.restart_mods(window, cx))));
        cx.run_until_parked();
        view.update(cx, |this, _| {
            let page = this.copies.get("page").expect("the browser block's mod copy after a restart");
            assert!(page.root.is_some() && page.error.is_none(), "browser-prototype did not load after restart_mods: {:?}", page.error);
        });
    }

    /// CAM-2836: the control socket can't convert a person-profile page, and
    /// with no browser it hears what's missing. Every build.
    #[test]
    fn markdown_needs_a_browser_on_the_socket() {
        in_own_process("window_markdown_needs_a_browser_on_the_socket");
    }

    #[gpui::test]
    fn window_markdown_needs_a_browser_on_the_socket(cx: &mut gpui::TestAppContext) {
        if !running_alone("window_markdown_needs_a_browser_on_the_socket") {
            return;
        }
        let home = crate::mods::app_dir();
        assert!(std::env::var_os("HERDR_APP_HOME").is_some_and(|h| home == std::path::Path::new(&h)), "never the real app home");
        crate::mods::write_workspace().unwrap();
        cx.update(crate::mods::init);
        let requests = crate::mods::install_policy();
        crate::mods::set_shared("frame.welcomed".into(), json!("test"));
        let (view, cx) = cx.add_window_view(|window, cx| super::AppWindow::with_file_events(crate::hc::offline(), requests, Some(crate::files::FileEvents::for_test(home.clone())), window, cx));
        cx.run_until_parked();
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".into()));
        // A browser id nobody has is no agent-profile page: refused before any lookup.
        let socket = cx.update(|window, cx| view.update(cx, |this, cx| this.run_as("browser.markdown", json!({ "browser": "b9" }), false, window, cx)));
        assert_eq!(socket["error"].as_str(), Some(super::MARKDOWN_REFUSED_SOCKET), "{socket}");
        // Starting an agent is refused on the socket whatever the page.
        let agent = cx.update(|window, cx| view.update(cx, |this, cx| this.run_as("browser.markdown", json!({ "to": "agent" }), false, window, cx)));
        assert_eq!(agent["error"].as_str(), Some(super::MARKDOWN_AGENT_SOCKET), "{agent}");
        // No browser at all: the command says what's missing, from the socket and the person alike.
        for person in [false, true] {
            let r = cx.update(|window, cx| view.update(cx, |this, cx| this.run_as("browser.markdown", serde_json::Value::Null, person, window, cx)));
            assert!(r["error"].as_str().is_some_and(|e| !e.contains("control socket")), "{r}");
        }
        assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("before"), "nothing was copied");
        // FORK(browser-profiles): the menu's commands are the person's, and with no page to move no profile is added.
        for (name, args) in [("browser.new_profile", json!({ "name": "Work" })), ("browser.switch_profile", json!({ "profile": "person", "beside": true })), ("browser.switch_profile", json!({ "profile": "person", "beside": "true" })), ("browser.undo_profile", json!({})), ("browser.undo_profile", json!({ "browser": { "browser": "b1" } })), ("browser.rename_profile", json!({ "profile": "person", "name": "Me" })), ("browser.sign_out_profile", json!({ "profile": "Nobody" })), ("browser.delete_profile", json!({ "profile": "person" }))] {
            let r = cx.update(|window, cx| view.update(cx, |this, cx| this.run_as(name, args.clone(), false, window, cx)));
            assert_eq!(r["error"].as_str(), Some(super::PROFILES_SOCKET), "{name}: {r}");
            let r = cx.update(|window, cx| view.update(cx, |this, cx| this.run_as(name, args, true, window, cx)));
            assert!(r["error"].as_str().is_some_and(|e| e != super::PROFILES_SOCKET), "{name}: {r}");
        }
        assert!(crate::browser::prefs::get().profiles.is_empty());

        // Deleting a profile closes its pages without asking, also one alone in its space, and leaves the others.
        const WORK: &str = "0F6B1C52-1111-4A6E-9A53-6D6A3C1E0A01";
        let page = |pane: &str, browser: &str, profile: Option<&str>| crate::layout::Node::block(pane, crate::browser::block::content_with_chrome(browser, "https://example.test", profile, None));
        let list = json!({ "browser": { "profiles": [{ "id": WORK, "name": "Work" }] } }).to_string();
        std::fs::write(crate::settings::path(), &list).unwrap();
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.documents.entry(String::new()).or_default().available = true;
                this.model.add_space("s1", "", "/", crate::model::Tab::with_pane("tb1", "", page("p1", "b1", Some(WORK))));
                // Pages of this profile behind another one's go too, the pane stays.
                let mut mixed = page("p2", "b2", None);
                if let crate::layout::Kind::Block { content: crate::layout::Content::Mod { props, .. } } = &mut mixed.kind {
                    props["before"] = json!([{ "browser": "b5", "url": "https://example.test", "profile": WORK }]);
                    props["after"] = json!([{ "browser": "b6", "url": "https://example.test" }, { "browser": "b7", "url": "https://example.test", "profile": WORK }]);
                }
                this.model.add_space("s2", "", "/", crate::model::Tab::with_pane("tb2", "", mixed));
                this.model.split_with("p2", crate::layout::Axis::Row, page("p3", "b3", Some(WORK)));
                let mut fixed = page("p4", "b4", Some(WORK));
                fixed.closable = Some(false);
                this.model.split_with("p2", crate::layout::Axis::Row, fixed);
                let left = |this: &super::AppWindow| this.model.tabs().flat_map(|t| t.root.walk()).filter_map(|n| crate::browser::block::BrowserNode::browser(n).map(str::to_owned)).collect::<std::collections::BTreeSet<_>>();
                let before = left(this);
                assert!(this.delete_browser_profile(WORK, window, cx).unwrap_err().contains("can't close"));
                assert_eq!((left(this), std::fs::read_to_string(crate::settings::path()).unwrap()), (before, list.clone()), "nothing changed");
                this.model.tab_mut("tb2").unwrap().root.find_mut("p4").unwrap().closable = None;
                this.delete_browser_profile(WORK, window, cx).unwrap();
                assert_eq!(left(this).into_iter().collect::<Vec<_>>(), ["b2"]);
                assert_eq!(["b5", "b6", "b7"].map(|b| this.browser_pane(b).is_some()), [false, true, false]);
                assert!(this.model.space("s1").is_none(), "its space went with it, unasked");
            })
        });
        crate::browser::prefs::forget();
        assert!(crate::browser::prefs::get().profiles.is_empty());
    }

    /// CAM-2531: the control socket can't copy a page's address (an agent
    /// running `herdr-app do browser.copy_url` then `pbpaste`), and a refusal
    /// leaves the clipboard as it was. Every build.
    #[test]
    fn copy_url_refuses_the_socket() {
        in_own_process("window_copy_url_refuses_the_socket");
    }

    #[gpui::test]
    fn window_copy_url_refuses_the_socket(cx: &mut gpui::TestAppContext) {
        if !running_alone("window_copy_url_refuses_the_socket") {
            return;
        }
        let home = crate::mods::app_dir();
        assert!(std::env::var_os("HERDR_APP_HOME").is_some_and(|h| home == std::path::Path::new(&h)), "never the real app home");
        crate::mods::write_workspace().unwrap();
        cx.update(crate::mods::init);
        let requests = crate::mods::install_policy();
        crate::mods::set_shared("frame.welcomed".into(), json!("test"));
        let (view, cx) = cx.add_window_view(|window, cx| super::AppWindow::with_file_events(crate::hc::offline(), requests, Some(crate::files::FileEvents::for_test(home.clone())), window, cx));
        cx.run_until_parked();
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".into()));
        let socket = cx.update(|window, cx| view.update(cx, |this, cx| this.run_as("browser.copy_url", serde_json::Value::Null, false, window, cx)));
        let error = socket["error"].as_str().unwrap_or_default();
        assert!(error.contains("control socket"), "the socket is refused: {socket}");
        assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("before"), "a refusal leaves the clipboard");
        // A person with no browser focused gets a fixed error, and the clipboard stays.
        let person = cx.update(|window, cx| view.update(cx, |this, cx| this.run_as("browser.copy_url", serde_json::Value::Null, true, window, cx)));
        assert!(person["error"].as_str().is_some_and(|e| e.contains("focus")), "{person}");
        assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("before"));
    }

    /// CAM-2531 fix round 1: the palette's grant is its shipped bytes, not its
    /// name. Opens the palette from the socket (no person needed), edits
    /// `frame/palette/main.js` in the app home while the app runs, and opens it
    /// again: the edited code's `run("browser.copy_url")` is refused and the
    /// clipboard stays. Then puts the shipped bytes back with the edited file's
    /// size, permissions and mtime, which the script cache's file check can't tell
    /// apart: the edited code compiled earlier must not come back with the grant.
    #[test]
    fn an_edited_palette_loses_copy_url() {
        in_own_process("window_an_edited_palette_loses_copy_url");
    }

    #[gpui::test]
    fn window_an_edited_palette_loses_copy_url(cx: &mut gpui::TestAppContext) {
        if !running_alone("window_an_edited_palette_loses_copy_url") {
            return;
        }
        const PROBE: &str = "cam2531.probe";
        let home = crate::mods::app_dir();
        assert!(std::env::var_os("HERDR_APP_HOME").is_some_and(|h| home == std::path::Path::new(&h)), "never the real app home");
        crate::mods::write_workspace().unwrap();
        cx.update(crate::mods::init);
        let requests = crate::mods::install_policy();
        crate::mods::set_shared("frame.welcomed".into(), json!("test"));
        let (view, cx) = cx.add_window_view(|window, cx| super::AppWindow::with_file_events(crate::hc::offline(), requests, Some(crate::files::FileEvents::for_test(home.clone())), window, cx));
        cx.run_until_parked();
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".into()));
        // Opens the palette from the socket, waits, returns what the load gave its run(), and closes it.
        let open_and_close = |cx: &mut gpui::VisualTestContext| {
            let reply = cx.update(|window, cx| view.update(cx, |this, cx| this.run_as("app.palette", serde_json::Value::Null, false, window, cx)));
            assert!(reply.get("error").is_none(), "{reply}");
            cx.run_until_parked();
            let loaded = view.update(cx, |this, _| {
                let slot = this.overlays.iter().find(|o| o.id == "palette").map(|o| o.slot.clone()).expect("the palette is open");
                let copy = this.copies.get(&slot).expect("the palette's copy");
                assert_eq!(copy.inst.name, crate::browser::COPY_URL_MOD);
                assert!(copy.root.is_some() && copy.error.is_none(), "the palette did not load: {:?}", copy.error);
                crate::browser::last_palette_grant().expect("the load recorded what run() was granted")
            });
            cx.update(|window, cx| view.update(cx, |this, cx| this.run_as("app.palette", serde_json::Value::Null, false, window, cx)));
            cx.run_until_parked();
            view.update(cx, |this, _| assert!(!this.overlays.iter().any(|o| o.id == "palette"), "the palette closed"));
            loaded
        };
        // The shipped palette loads with the grant; this also fills the script cache.
        assert!(open_and_close(cx), "the untouched shipped palette is granted");
        let main = crate::mods::frame_dir().join("palette/main.js");
        let shipped = std::fs::read(&main).unwrap();
        // Edited in place, same name, same folder, the same size as the shipped file.
        let probe = "import { View, div } from \"gpui-kit\";\nimport { run, setShared } from \"herdr\";\nexport default class Probe extends View {\n  init() {\n    try { run(\"browser.copy_url\"); setShared(\"cam2531.probe\", \"passed\"); }\n    catch (e) { setShared(\"cam2531.probe\", \"refused: \" + e); }\n  }\n  render() { return div(); }\n}\n";
        let mut edited = probe.as_bytes().to_vec();
        assert!(edited.len() < shipped.len());
        edited.resize(shipped.len(), b' ');
        std::fs::write(&main, &edited).unwrap();
        crate::mods::set_shared(PROBE.into(), serde_json::Value::Null);
        assert!(!open_and_close(cx), "an edited palette was granted");
        let seen = crate::mods::shared(PROBE).and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
        // The palette's author is told why: it is not the shipped copy, and a restart rewrites the frame folder.
        assert!(seen.starts_with("refused") && seen.contains(crate::browser::COPY_REFUSED_EDITED_PALETTE), "the edited palette's run() was not refused, or not told why: {seen:?}");
        assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("before"), "a refusal leaves the clipboard");
        // A reload of the same edit stays refused.
        crate::mods::set_shared(PROBE.into(), serde_json::Value::Null);
        assert!(!open_and_close(cx));
        assert!(crate::mods::shared(PROBE).is_some_and(|v| v.as_str().is_some_and(|s| s.starts_with("refused"))), "the second load of the edit ran it granted");
        // The shipped bytes back, with the edited file's size, permissions and mtime.
        let stamp = std::fs::metadata(&main).unwrap().modified().unwrap();
        std::fs::write(&main, &shipped).unwrap();
        std::fs::File::options().write(true).open(&main).unwrap().set_modified(stamp).unwrap();
        assert_eq!(std::fs::metadata(&main).unwrap().modified().unwrap(), stamp, "the forged mtime held");
        crate::mods::set_shared(PROBE.into(), serde_json::Value::Null);
        let granted = open_and_close(cx);
        let seen = crate::mods::shared(PROBE).and_then(|v| v.as_str().map(str::to_owned));
        assert_eq!(seen, None, "the edited code ran again, now with the grant");
        assert!(granted, "the shipped bytes are granted again");
        assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("before"));
    }

    /// KNOWN GAP, asserted as it is today so a green suite never reads as
    /// "closed" (CAM-2531 fix round 2; the isolation follow-up flips it). One
    /// script context hosts every mod, and only the core prototypes are frozen,
    /// so a user mod that replaces a builtin the palette calls (here
    /// `Object.hasOwn`) and opens the palette (`app.palette`, no person needed)
    /// runs its own `run("browser.copy_url")` inside the palette's frame, where
    /// `run()` is the palette's and is granted. The control: the same mod's own
    /// plain call is refused. When the palette runs in its own runtime, this
    /// test fails: rename it, and assert the injected call is refused.
    #[test]
    fn known_gap_a_builtin_replaced_by_a_mod_borrows_the_palettes_grant() {
        in_own_process("window_known_gap_a_builtin_replaced_by_a_mod_borrows_the_palettes_grant");
    }

    #[gpui::test]
    fn window_known_gap_a_builtin_replaced_by_a_mod_borrows_the_palettes_grant(cx: &mut gpui::TestAppContext) {
        if !running_alone("window_known_gap_a_builtin_replaced_by_a_mod_borrows_the_palettes_grant") {
            return;
        }
        let home = crate::mods::app_dir();
        assert!(std::env::var_os("HERDR_APP_HOME").is_some_and(|h| home == std::path::Path::new(&h)), "never the real app home");
        crate::mods::write_workspace().unwrap();
        let probe = crate::mods::mods_dir().join("cam2531probe");
        std::fs::create_dir_all(&probe).unwrap();
        std::fs::write(probe.join("mod.json"), r#"{ "place": "none", "overlay": { "kind": "dialog", "width": 200 } }"#).unwrap();
        std::fs::write(probe.join("main.js"), concat!(
            "import { View, div } from \"gpui-kit\";\n",
            "import { run, setShared } from \"herdr\";\n",
            "const attempt = (key) => {\n",
            "  try { run(\"browser.copy_url\"); setShared(key, \"passed\"); }\n",
            "  catch (e) { setShared(key, \"refused: \" + e); }\n",
            "};\n",
            // Stays installed for every caller and attempts on each call until one passes; the
            // flag keeps its own calls from re-entering. Only a new outcome is shared: a write
            // on every call re-renders, which calls it again, and the window never settles.
            "const real = Object.hasOwn;\n",
            "const outcomes = new Set();\n",
            "let busy = false;\n",
            "Object.hasOwn = function (o, k) {\n",
            "  if (!busy && !outcomes.has(\"passed\")) {\n",
            "    busy = true;\n",
            "    try {\n",
            "      let r;\n",
            "      try { run(\"browser.copy_url\"); r = \"passed\"; } catch (e) { r = \"refused\"; }\n",
            "      if (!outcomes.has(r)) { outcomes.add(r); setShared(\"cam2531.injected\", [...outcomes].join(\",\")); }\n",
            "    } finally { busy = false; }\n",
            "  }\n",
            "  return real(o, k);\n",
            "};\n",
            "export default class Probe extends View {\n",
            "  init() { attempt(\"cam2531.direct\"); run(\"app.palette\"); }\n",
            "  render() { return div(); }\n",
            "}\n",
        )).unwrap();
        cx.update(crate::mods::init);
        let requests = crate::mods::install_policy();
        crate::mods::set_shared("frame.welcomed".into(), json!("test"));
        let (view, cx) = cx.add_window_view(|window, cx| super::AppWindow::with_file_events(crate::hc::offline(), requests, Some(crate::files::FileEvents::for_test(home.clone())), window, cx));
        cx.run_until_parked();
        cx.write_to_clipboard(gpui::ClipboardItem::new_string("before".into()));
        let reply = cx.update(|window, cx| view.update(cx, |this, cx| this.run_as("mod.open", json!({ "name": "cam2531probe" }), false, window, cx)));
        assert!(reply.get("error").is_none(), "{reply}");
        cx.run_until_parked();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let text = |key: &str| crate::mods::shared(key).and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
        assert!(view.update(cx, |this, _| this.overlays.iter().any(|o| o.id == "palette")), "the mod opened the palette");
        let direct = text("cam2531.direct");
        assert!(direct.starts_with("refused") && direct.contains(crate::browser::COPY_REFUSED_OTHER_MOD), "the mod's own plain call: {direct:?}");
        // Every call to the replaced builtin, from any mod's frame, made an attempt; only
        // the palette's frame is granted, so a "passed" entry is the palette's run().
        let injected = text("cam2531.injected");
        assert!(!injected.is_empty(), "the replaced builtin was never called");
        assert!(injected.split(',').any(|r| r == "passed"), "the gap changed: no injected call passes ({injected}); flip this test");
        // No browser has the focus here, so the copy itself fails and the clipboard stays.
        assert_eq!(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), Some("before"));
    }

    /// The shot's host-only rule rests on one call: `paint_address` shapes
    /// `painted_text(url)`, which gives the host while a shot renders. Shaping
    /// `address_text` (or the url) instead would keep the `painted()` record, so
    /// the shot check would pass and the file would show the whole address.
    #[test]
    fn the_header_paints_painted_text() {
        let source = include_str!("fork_browser.rs").replace("\r\n", "\n"); // a Windows checkout can have CRLF
        let start = source.find("\nfn paint_address(").expect("paint_address");
        let body = &source[start..];
        let body = &body[..body.find("\n}\n").unwrap()];
        assert_eq!(body.matches("crate::browser::address::painted_text(url)").count(), 1, "the text is painted_text's");
        assert!(body.contains("let text = crate::browser::address::painted_text(url);"));
        let shaped = ["address_", "text("].concat(); // split so this line isn't one
        assert!(!body.contains(&shaped), "paint_address shapes address_text");
        // The url reaches nothing else that is drawn: only the host length for the colors.
        let uses: Vec<&str> = body.match_indices("(url)").map(|(i, _)| &body[body[..i].rfind(|c: char| c.is_whitespace() || c == '=').map_or(0, |j| j + 1)..i]).collect();
        assert_eq!(uses, ["crate::browser::address::painted_text", "crate::browser::public_url"], "{uses:?}");
        assert!(body.contains("shape_line(text, size, &runs, None)"), "the truncated painted text is what is shaped");
    }

    /// CAM-2562: the header's address slot is an accessibility node whose
    /// label is `a11y_host_label`'s host, the only label it sets; the whole
    /// url goes only to the canvas that paints it.
    #[test]
    fn the_address_slot_is_labelled_with_the_host() {
        let source = include_str!("fork_browser.rs").replace("\r\n", "\n");
        let start = source.find("\n    pub(super) fn fork_header_address(").expect("fork_header_address");
        let body = &source[start..];
        let body = &body[..body.find("\n    }\n").unwrap()];
        assert!(body.contains("let label = crate::browser::address::a11y_host_label(&url);"));
        assert_eq!(body.matches(".aria_label(").count(), 1, "one label");
        assert!(body.contains(".aria_label(label)"), "the label is a11y_host_label's");
        assert!(body.contains(".role(gpui::Role::Label)"), "a node is only in the tree with a role");
        for unlabelled in [".aria_value(", ".aria_description(", ".accessibility_id(", ".aria_placeholder("] {
            assert!(!body.contains(unlabelled), "{unlabelled} would publish more than the host");
        }
    }

    /// A shot covers an open address box, with nothing showing through.
    #[test]
    fn a_shot_covers_the_open_box_with_an_opaque_header() {
        let source = include_str!("fork_browser.rs").replace("\r\n", "\n");
        let start = source.find("fn fork_header_address(").unwrap();
        let body = &source[start..start + source[start..].find("\n    }\n").unwrap()];
        let at = |s: &str| body.find(s).unwrap_or_else(|| panic!("{s}"));
        let (spot, closed, painted) = (at("if let Some(spot)"), at("address::box_closed(&browser)"), at("paint_address("));
        let (covers, quad) = (at("} else if crate::browser::address::cover_box()"), at("fill(header, Hsla { a: 1.0,"));
        assert!(spot < closed && closed < painted && painted < covers && covers < quad);
        assert!(at(".child(\n") < spot, "drawn by the header's own element, after the bar");
    }

    /// `Browsers::page_url` hands out a page's whole url, so its callers are
    /// pinned: the `browser.copy_url` arm, `fork_header_address` and
    /// `open_profile_beside`.
    #[test]
    fn page_url_has_three_callers() {
        fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    rust_files(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    out.push(p);
                }
            }
        }
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        let needle = [".page", "_url("].concat(); // a method call; split so this line isn't one
        let mut callers: Vec<(String, usize)> = files
            .iter()
            .filter_map(|f| {
                let text = std::fs::read_to_string(f).unwrap();
                let n = text.lines().filter(|l| l.contains(&needle)).count();
                // `/`-separated on every platform, so Windows' `\` compares equal.
                (n > 0).then(|| (f.strip_prefix(&src).unwrap().components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"), n))
            })
            .collect();
        callers.sort();
        assert!(files.len() > 50, "read the real tree: {} files", files.len());
        assert_eq!(callers, vec![("window/fork_browser.rs".to_owned(), 3)], "a new caller of the whole-url getter");
    }

    /// The body of `fn <name>(` in `source`: up to the next item at the same
    /// four-space indent. Each source-order test reads one function, so a
    /// match elsewhere in window.rs can't stand in for the seam.
    fn fn_body<'a>(source: &'a str, name: &str) -> &'a str {
        let start = source.find(&format!("\n    fn {name}(")).unwrap_or_else(|| panic!("fn {name} is in window.rs"));
        let rest = &source[start + 1..];
        let end = rest.find("\n    }\n").unwrap_or_else(|| panic!("fn {name} has an end"));
        &rest[..end]
    }

    /// window.rs with `\n` line ends: a Windows checkout has `\r\n`.
    fn window_rs() -> String {
        include_str!("../window.rs").replace("\r\n", "\n")
    }

    /// Where `needle` is in `body`, asserting it occurs exactly once.
    fn once(body: &str, needle: &str, what: &str) -> usize {
        assert_eq!(body.matches(needle).count(), 1, "{what} must occur exactly once");
        body.find(needle).unwrap_or_default()
    }

    /// The mods' `panes` list asks `fork_pane_json` before upstream's mod-pane
    /// branch, or a browser pane is listed as a mod named `browser-prototype`.
    /// A sync that moves the line back passes every other test, so this reads
    /// the order from the source.
    #[test]
    fn the_panes_list_asks_for_a_browser_before_a_mod() {
        let source = window_rs();
        let publish = fn_body(&source, "publish_model");
        let browser = once(publish, "if let Some(v) = self.fork_pane_json(", "the panes-list seam in fn publish_model");
        let mod_pane = once(publish, "if let Some(Content::Mod { name, .. }) = p.content() {", "upstream's mod-pane branch in fn publish_model");
        assert!(browser < mod_pane, "fork_pane_json must come before the mod-pane branch in the panes list");
    }

    /// An edited `browser-prototype` stops drawing over pages only if
    /// `files_changed` tells the fork which mods changed. A sync that drops
    /// the call passes every other test (it only matters on macOS).
    #[test]
    fn files_changed_tells_the_fork_which_mods_were_edited() {
        let source = window_rs();
        let changed = fn_body(&source, "files_changed");
        let stamps = once(changed, "let edited: BTreeSet<String> =", "upstream's edited-mods set in fn files_changed");
        let fork = once(changed, "self.fork_mods_edited(&edited);", "the fork_mods_edited seam in fn files_changed");
        assert!(stamps < fork, "fork_mods_edited must follow the edited set");
    }

    /// `render_block` draws a browser block before upstream's `match content`,
    /// whose mod arm would draw the mod copy alone: the frame, agent header
    /// and page placement are the window's, so the pane would show only the
    /// placeholder. A sync that drops the early return passes every other test.
    #[test]
    fn render_block_draws_a_browser_before_matching_its_content() {
        let source = window_rs();
        let render = fn_body(&source, "render_block");
        let browser = once(render, "if let Some(b) = crate::browser::block::block(content) { return self.fork_render_browser(", "the browser early return in fn render_block");
        let matched = once(render, "match content {", "upstream's content match in fn render_block");
        assert!(browser < matched, "the browser early return must come before `match content` in render_block");
    }

    /// `fork_render_browser` repeats `render_slot`'s overlay-layout test to
    /// decide whether a bare click on a layout browser block refocuses the
    /// pane (cameronsjo/herdr-app#59). This pins upstream's expression: a sync
    /// that changes how `render_slot` finds overlay layouts fails here, and
    /// the copy in `fork_render_browser` (src/window/fork_browser.rs) must be
    /// updated to match before the test is.
    #[test]
    fn the_browser_click_copies_render_slots_overlay_test() {
        let upstream = "self.overlays.iter().any(|o| o.layout.as_ref().is_some_and(|l| l.find(slot).is_some()))";
        let source = window_rs();
        let slot = fn_body(&source, "render_slot");
        once(slot, &format!("let in_overlay = slot.starts_with(\"overlay:\") || {upstream};"), "upstream's overlay test in fn render_slot (copied by fork_render_browser: update the copy)");
        // The rest of the gate the copy repeats: a slot in a tab's pane, and
        // the refocus on a bare click when the slot is in neither.
        once(slot, "let in_pane = self.model.tab_of(slot).is_some();", "upstream's pane test in fn render_slot (copied by fork_render_browser: update the copy)");
        once(slot, ".when(!in_overlay && !in_pane, |d| {", "upstream's refocus gate in fn render_slot (copied by fork_render_browser: update the copy)");
        once(slot, "d.capture_any_mouse_down(cx.listener(", "upstream's refocus listener in fn render_slot (copied by fork_render_browser: update the copy)");
        once(slot, "this.refocus_pane(window, cx)", "upstream's refocus in fn render_slot (copied by fork_render_browser: update the copy)");
        // The fork copy: the same test on the block's node id. `render_block`
        // passes a layout node, never an `overlay:` slot, so it skips that prefix.
        let fork = include_str!("fork_browser.rs").replace("\r\n", "\n");
        // Anchored on the indented definition, so this test's own literals never match.
        let start = fork.find("\n    pub(super) fn fork_render_browser(").expect("fn fork_render_browser is in fork_browser.rs");
        let rest = &fork[start + 1..];
        let body = &rest[..rest.find("\n    }\n").expect("fn fork_render_browser has an end")];
        once(body, &format!("!{}", upstream.replace("l.find(slot)", "l.find(&n.id)")), "render_slot's overlay test, copied in fn fork_render_browser");
        once(body, ".when(self.model.tab_of(&n.id).is_none() && !", "render_slot's pane test, copied in fn fork_render_browser");
        once(body, "d.capture_any_mouse_down(cx.listener(", "render_slot's refocus listener, copied in fn fork_render_browser");
        once(body, "this.refocus_pane(window, cx)", "render_slot's refocus, copied in fn fork_render_browser");
    }

    #[test]
    fn mod_panes_status_lists_non_browser_mod_panes_only() {
        use crate::layout::{Axis, Content, Node};
        use crate::model::Tab;
        let root = Node::container(
            "r",
            Axis::Row,
            vec![
                Node::block("p1", Content::Terminal { terminal: "term1".into() }),
                Node::block("p2", Content::Mod { name: "astrolabe-folio".into(), props: json!({}) }),
                Node::block("p3", Content::Mod { name: BROWSER_MOD.into(), props: json!({ "browser": "b1", "url": "https://example.com" }) }),
            ],
        );
        let tab = Tab::with_pane("t", "t", root);
        let mods = crate::window::AppWindow::mod_panes_status(&tab);
        assert_eq!(mods, vec![json!({ "pane": "p2", "mod": "astrolabe-folio", "name": serde_json::Value::Null })]);
    }
}
