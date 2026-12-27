//! FORK(astrolabe-session): runs `session.flip` (flipping a pane in place between
//! `Content::Terminal` and `Content::Mod { name: "astrolabe-session", props }`) and
//! `session.start` (starting a new relay session over `operator.sock` off the UI
//! thread and opening it in a new Chat tab).
//! It also opens the terminal a Chat pane hands its session to (`open_handoff_terminal`).
//! `src/window.rs` carries only one-line `FORK(astrolabe-session)` call sites.

use super::*;
use crate::fork::astrolabe::StartSessionRequest;

thread_local! {
    /// The start the person was last asked to allow a folder for, with the question's key. Any mod
    /// can open the palette with a question of its own; only the app's carries the key, and what
    /// starts is kept here, so nothing the question sends back can change it.
    static ASKED: std::cell::RefCell<Option<(String, StartSessionRequest)>> =
        const { std::cell::RefCell::new(None) };
}

/// Notes the question about to be asked for `req`, and gives what the palette needs to ask it
/// (`defaults/frame/palette/allow.js`).
fn ask_to_allow(key: String, req: StartSessionRequest, folder: String) -> Value {
    let ask = json!({ "key": key, "harness": req.harness, "folder": folder });
    let req = StartSessionRequest { allow_folder: Some(folder), ..req };
    ASKED.with(|a| *a.borrow_mut() = Some((key, req)));
    ask
}

/// The start that the question with this key was about, once.
fn allowed_start(key: &Value) -> Option<StartSessionRequest> {
    ASKED.with(|a| a.borrow_mut().take_if(|(k, _)| key == k.as_str())).map(|(_, req)| req)
}

#[derive(Debug, PartialEq, Eq)]
enum FlipOutcome {
    ToSession {
        session: String,
        terminal: String,
    },
    ToTerminal {
        terminal: String,
        evicted_session: Option<String>,
    },
}

fn flip_pane_content(
    content: &mut Content,
    explicit_session: Option<&str>,
    terminal_session_label: impl FnOnce(&str) -> Option<String>,
) -> Result<FlipOutcome, &'static str> {
    let explicit_session = explicit_session
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    match content.clone() {
        Content::Terminal { terminal } => {
            let session = explicit_session.or_else(|| {
                terminal_session_label(&terminal)
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
            });
            let Some(session) = session else {
                return Err(
                    "session.flip: terminal has no astrolabe.session label and no session argument was given",
                );
            };
            if !crate::fork::astrolabe_session::is_valid_session_id(&session) {
                return Err("session.flip: session id must be 1-64 letters, digits, '-' or '_'");
            }
            let props = if terminal.trim().is_empty() {
                json!({ "session": session })
            } else {
                json!({ "session": session, "terminal": terminal })
            };
            *content = Content::Mod { name: "astrolabe-session".into(), props };
            Ok(FlipOutcome::ToSession { session, terminal })
        }
        Content::Mod { name, props } if name == "astrolabe-session" => {
            let Some(terminal) = props
                .get("terminal")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
            else {
                return Err(
                    "session.flip: astrolabe-session pane has no underlying terminal to flip back to",
                );
            };
            let evicted_session = props
                .get("session")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            *content = Content::Terminal { terminal: terminal.clone() };
            Ok(FlipOutcome::ToTerminal { terminal, evicted_session })
        }
        _ => Err("session.flip: pane is neither a terminal nor an astrolabe-session pane"),
    }
}

impl AppWindow {
    pub(super) fn fork_session_flip(
        &mut self,
        a: &Value,
        window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        let pane_id = Self::owned(a, "pane").or_else(|| self.model.focused_pane());
        let Some(pane_id) = pane_id else {
            return self.fail("session.flip: no pane to flip");
        };
        let explicit_session = Self::owned(a, "session").filter(|s| !s.trim().is_empty());

        // Locate the tab containing `pane_id`.
        let mut found_tab: Option<String> = None;
        for sp in &self.model.spaces {
            for tab in &sp.tabs {
                if tab.root.find(&pane_id).is_some() {
                    found_tab = Some(tab.id.clone());
                    break;
                }
            }
            if found_tab.is_some() {
                break;
            }
        }
        let Some(tab_id) = found_tab else {
            return self.fail(format!("session.flip: no pane {pane_id:?}"));
        };

        let live = &self.live;
        let Some(tab) = self.model.tab_mut(&tab_id) else {
            return self.fail(format!("session.flip: no tab {tab_id:?}"));
        };
        let Some(node) = tab.root.find_mut(&pane_id) else {
            return self.fail(format!("session.flip: no pane {pane_id:?}"));
        };

        let result = match &mut node.kind {
            crate::layout::Kind::Block { content } => {
                flip_pane_content(content, explicit_session.as_deref(), |terminal| {
                    live.get(terminal)
                        .and_then(|r| r.pointer("/labels/astrolabe.session"))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                })
            }
            _ => Err("session.flip: target is not a pane"),
        };

        match result {
            Ok(FlipOutcome::ToSession { session, terminal }) => {
                self.answer(Ok(json!({
                    "ok": true,
                    "pane": pane_id,
                    "mode": "session",
                    "session": session,
                    "terminal": terminal,
                })));
            }
            Ok(FlipOutcome::ToTerminal { terminal, evicted_session }) => {
                // Ensure the backing terminal carries `astrolabe.session=<id>` so flipping back
                // to Chat works even when the terminal was not opened via `open_handoff_terminal`.
                if let Some(sid) = evicted_session
                    .as_deref()
                    .filter(|id| crate::fork::astrolabe_session::is_valid_session_id(id))
                {
                    let core = self.core.clone();
                    let params = json!({
                        "terminal": terminal,
                        "labels": { "astrolabe.session": sid },
                    });
                    _cx.background_executor()
                        .spawn(async move {
                            if let Err(e) = core.call("terminal.label", params) {
                                tracing::warn!("session.flip: failed to stamp astrolabe.session label: {e:#}");
                            }
                        })
                        .detach();
                }
                // Another pane in this window may still show the session; it shares the
                // retained view, so keep it.
                let still_shown = evicted_session.as_deref().is_some_and(|id| session_shown(&self.model, id));
                if let Some(session_id) = evicted_session.filter(|_| !still_shown) {
                    crate::fork::astrolabe_session::evict_session(
                        window.window_handle().window_id(),
                        &session_id,
                    );
                }
                self.answer(Ok(json!({
                    "ok": true,
                    "pane": pane_id,
                    "mode": "terminal",
                    "terminal": terminal,
                })));
            }
            Err(msg) => self.fail(msg),
        }
    }

    pub(super) fn fork_session_start(
        &mut self,
        a: &Value,
        person: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(unix)]
        let home_dir = crate::fork::astrolabe::account_home().ok();
        #[cfg(not(unix))]
        let home_dir: Option<std::path::PathBuf> = None;

        // `allow_folder` is the key of the question the person just said Allow to.
        let answer = a.get("allow_folder").filter(|key| person && !key.is_null());
        let (mut req, requested_space) = if let Some(key) = answer {
            match allowed_start(key) {
                Some(req) => (req.clone(), req.space),
                None => return self.fail("session.start: nobody was asked to allow this folder; start the chat again"),
            }
        } else {
            match validate_start_call(person, a, home_dir.as_deref()) {
                Ok(parsed) => parsed,
                Err(msg) => return self.fail(msg),
            }
        };

        let space_id = match requested_space
            .or_else(|| self.model.active_space().map(|p| p.id.clone()))
        {
            Some(id) => id,
            None => return self.fail("session.start: no space yet: make one first (space.new)"),
        };
        if self.model.space(&space_id).is_none() {
            return self.fail(format!("session.start: no space {space_id:?}"));
        }
        if self.machine_of(&space_id).is_some() {
            return self.fail(
                "session.start: cannot start a local Astrolabe session in a remote space",
            );
        }
        if self.view_mod("astrolabe-session").is_none() {
            return self.fail("session.start: no mod \"astrolabe-session\" in mods/");
        }
        if let Err(err) = self.require_document(None) {
            return self.fail(err);
        }

        req.space = Some(space_id.clone());
        self.answer(Ok(json!({
            "ok": true,
            "pending": true,
            "space": space_id,
        })));

        cx.spawn_in(window, async move |this, cx| {
            let sent = req.clone();
            let result = cx
                .background_executor()
                .spawn(async move { crate::fork::astrolabe::start_session(&sent) })
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.draining {
                    return;
                }
                match result {
                    Ok(started) => {
                        let target = if this.model.space(&space_id).is_some() {
                            Some(space_id)
                        } else {
                            None
                        };
                        match this.new_mod_tab(
                            target,
                            "",
                            "astrolabe-session".into(),
                            json!({ "session": started.session_id }),
                            true,
                        ) {
                            Ok(_) => {
                                this.sync(window, cx);
                                this.flush_documents(false, window, cx);
                            }
                            Err(err) => {
                                tracing::warn!("session.start failed to open tab: {err}");
                                this.command_error("session.start", &err, window, cx);
                            }
                        }
                    }
                    Err(err) => this.session_not_started(req, err, window, cx),
                }
            });
        })
        .detach();
    }

    /// Asks to allow the folder when that is all the relay wants; shows why otherwise.
    fn session_not_started(
        &mut self,
        req: StartSessionRequest,
        err: crate::fork::astrolabe::StartError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Not over an open palette: a Return meant for it would answer the question.
        if let Some(folder) = err.not_allowed
            && !self.overlays.iter().any(|o| o.id == "palette")
        {
            tracing::info!("session.start: asking to allow chats in a new folder");
            let spec = json!({
                "mod": "frame-palette", "kind": "popup", "at": "top", "offset": 60, "width": 620,
                "props": { "allow": ask_to_allow(self.model.fresh_id("allow"), req, folder) },
            });
            return self.open_overlay("palette".into(), spec, window, cx);
        }
        let msg = err.text;
        tracing::warn!("session.start failed: {msg}");
        // Relay text, escaped as the approval card escapes it.
        let shown = |t: &str| crate::fork::astrolabe_card::visible(t, false);
        match crate::fork::astrolabe::split_hint(&msg) {
            // The relay said what to do next: the reason on the first line, the next step under it.
            (reason, Some(hint)) => {
                let spec = json!({"kind":"toast", "notification":{
                    "title": format!("Chat not started: {}", shown(reason)),
                    "body": format!("{}{}", crate::fork::astrolabe::HINT_PREFIX, shown(hint)),
                    "level": "error",
                }});
                self.open_overlay(crate::mods::new_overlay_id(), spec, window, cx);
            }
            (_, None) => self.command_error("session.start", &shown(&msg), window, cx),
        }
    }
}

fn expand_tilde(folder: &str, home_dir: Option<&std::path::Path>) -> Result<String, String> {
    if folder == "~" {
        if let Some(home) = home_dir {
            return Ok(home.to_string_lossy().into_owned());
        }
    } else if let Some(rest) = folder.strip_prefix("~/") {
        if rest.starts_with('/') {
            return Err(format!("session.start: folder {folder:?} must not start with \"~//\""));
        }
        if let Some(home) = home_dir {
            return Ok(home.join(rest).to_string_lossy().into_owned());
        }
    }
    Ok(folder.to_owned())
}

fn validate_start_call(
    person: bool,
    a: &Value,
    home_dir: Option<&std::path::Path>,
) -> Result<(crate::fork::astrolabe::StartSessionRequest, Option<String>), String> {
    if !person {
        return Err(
            "session.start is refused on the control socket: it runs only from the palette".into(),
        );
    }
    parse_start_args(a, home_dir)
}

fn parse_start_args(
    a: &Value,
    home_dir: Option<&std::path::Path>,
) -> Result<(crate::fork::astrolabe::StartSessionRequest, Option<String>), String> {
    let harness = a
        .get("harness")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "session.start: harness is required".to_owned())?;
    let raw_folder = a
        .get("folder")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "session.start: folder is required".to_owned())?;
    let folder = expand_tilde(raw_folder, home_dir)?;

    let optional_str = |key: &str| -> Result<Option<String>, String> {
        match a.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => {
                let trimmed = s.trim();
                Ok((!trimmed.is_empty()).then(|| trimmed.to_owned()))
            }
            Some(_) => Err(format!("session.start: {key} must be a string")),
        }
    };

    let model = optional_str("model")?;
    let permission_mode = optional_str("permission_mode")?;
    let preset = optional_str("preset")?;
    let space_id = optional_str("space_id")?;

    let req = crate::fork::astrolabe::StartSessionRequest {
        harness: harness.to_owned(),
        folder,
        space: space_id.clone(),
        model,
        permission_mode,
        preset,
        allow_folder: None, // only the person's answer to a question sets it
    };
    crate::fork::astrolabe::validate_start_request(&req)
        .map_err(|e| format!("session.start: {e}"))?;
    Ok((req, space_id))
}

/// FORK(astrolabe-session): the pane a terminal handoff of `session` replaces: the focused
/// pane when it shows the session, else the first Chat pane showing it. `(space, tab, pane)`.
fn handoff_pane(model: &crate::model::Model, session: &str) -> Option<(String, String, String)> {
    let shows = |n: &Node| crate::fork::astrolabe_session::shown_session(n) == Some(session);
    let mut first = None;
    for sp in &model.spaces {
        for tab in &sp.tabs {
            for n in tab.root.walk() {
                if !shows(n) {
                    continue;
                }
                let found = (sp.id.clone(), tab.id.clone(), n.id.clone());
                if model.focused_pane().as_deref() == Some(n.id.as_str()) {
                    return Some(found);
                }
                first.get_or_insert(found);
            }
        }
    }
    first
}

/// Whether any pane in `model` still shows relay session `id` (and so shares its retained view).
fn session_shown(model: &crate::model::Model, id: &str) -> bool {
    model.spaces.iter().flat_map(|sp| &sp.tabs).any(|tab| {
        tab.root.walk().into_iter().any(|n| crate::fork::astrolabe_session::shown_session(n) == Some(id))
    })
}

/// The labels of a handoff terminal: upstream's launch labels, plus `astrolabe.session`, which
/// `session.flip` reads to turn the terminal back into the Chat pane.
fn handoff_labels(space: &str, tab: &str, pane: &str, session: &str) -> Value {
    json!({
        "herdr.space": space,
        "herdr.tab": tab,
        "herdr.seen": "0",
        "herdr.launch": pane,
        "astrolabe.session": session,
    })
}

/// Puts the handoff terminal in the Chat pane, if the pane still shows `session`.
fn place_handoff_terminal(content: &mut Content, session: &str, address: &str) -> bool {
    match content {
        Content::Mod { name, props }
            if name == "astrolabe-session" && props.get("session").and_then(Value::as_str) == Some(session) =>
        {
            *content = Content::Terminal { terminal: address.to_owned() };
            true
        }
        _ => false,
    }
}

/// FORK(astrolabe-session): the relay acknowledged a Chat pane's handoff to a terminal
/// (CAM-2824): run its program, as an argv with no shell, in place of the Chat pane in
/// `window`. An error means no launch started; the caller shows it in the Chat pane.
pub(crate) fn open_handoff_terminal(
    window: AnyWindowHandle,
    session: String,
    handoff: crate::fork::astrolabe_session::store::TerminalHandoff,
    cx: &mut App,
) -> Result<(), String> {
    let handle = window.downcast::<AppWindow>().ok_or("the pane is not in an app window")?;
    handle
        .update(cx, |this, window, cx| this.fork_session_handoff(session, handoff, window, cx))
        .map_err(|e| format!("the window closed: {e:#}"))?
}

impl AppWindow {
    fn fork_session_handoff(
        &mut self,
        session: String,
        handoff: crate::fork::astrolabe_session::store::TerminalHandoff,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        const NAME: &str = "Open in terminal";
        if self.draining {
            return Err("the window is closing".into());
        }
        let (space, tab, pane) =
            handoff_pane(&self.model, &session).ok_or("no Chat pane shows this session any more")?;
        if self.machine_of(&space).is_some() {
            return Err("the session runs on this machine; its pane is in a remote space".into());
        }
        if self.pending_launches.contains(&pane) {
            return Err("a terminal is already opening in this pane".into());
        }
        let size = self.model.tab(&tab).and_then(|t| self.initial_size(&t.root, &pane, window));
        let labels = handoff_labels(&space, &tab, &pane, &session);
        let display = crate::terminal::initial_display(window);
        let generation = self.core_generation;
        let core = self.core.clone();
        let crate::fork::astrolabe_session::store::TerminalHandoff { argv, cwd } = handoff;
        let folder = Some(cwd).filter(|c| !c.is_empty());
        let run_folder = folder.clone();
        self.pending_launches.insert(pane.clone());
        let job = cx.background_executor().spawn(async move {
            core.run(argv, run_folder, labels, None, size, display)
                .map_err(|e| format!("cannot start a terminal: {e:#}"))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.pending_launches.remove(&pane);
                let address = match result {
                    Ok(address) => address,
                    Err(error) => {
                        tracing::warn!("session handoff failed: {error}");
                        if !this.draining {
                            this.command_error(NAME, &error, window, cx);
                        }
                        return;
                    }
                };
                let placed = generation == this.core_generation
                    && !this.draining
                    && this.require_document(None).is_ok()
                    && this.model.tab_mut(&tab).and_then(|t| t.root.find_mut(&pane)).is_some_and(|node| {
                        match &mut node.kind {
                            crate::layout::Kind::Block { content } => place_handoff_terminal(content, &session, &address),
                            _ => false,
                        }
                    });
                if !placed {
                    // The pane closed or changed meanwhile. Like upstream's `start_launch`, end
                    // a terminal nothing placed rather than adopt one the person closed.
                    tracing::warn!("session handoff: the Chat pane changed during launch");
                    if this.model.pane_of(&address).is_none() {
                        this.kill(vec![address], cx);
                    }
                    if !this.draining {
                        this.command_error(NAME, "the Chat pane changed while the terminal started", window, cx);
                    }
                    return;
                }
                // The Chat view is retained per window; drop it once no pane shows the session,
                // as `session.flip` to the terminal does.
                if !session_shown(&this.model, &session) {
                    crate::fork::astrolabe_session::evict_session(window.window_handle().window_id(), &session);
                }
                this.born.borrow_mut().insert(address.clone(), Instant::now());
                // Follow the session's folder until the first live folder report arrives.
                if let Some(folder) = folder {
                    this.cwds.insert(address, folder);
                }
                this.sync(window, cx);
                this.flush_documents(false, window, cx);
            });
        })
        .detach();
        Ok(())
    }
}

/// FORK(astrolabe-sessions): a Chat (`astrolabe-session`) pane's `panes()` entry names the
/// relay session it shows (`session`), so the sidebar's Chats rows can focus the pane showing
/// one instead of opening a second. Only a valid relay session id is copied.
pub(super) fn add_pane_session(entry: Option<&mut Value>, content: Option<&Content>) {
    let Some(Content::Mod { name, props }) = content else { return };
    if name != "astrolabe-session" {
        return;
    }
    let Some(id) = props.get("session").and_then(Value::as_str) else { return };
    if !crate::fork::astrolabe_session::is_valid_session_id(id) {
        return;
    }
    if let Some(Value::Object(m)) = entry {
        m.insert("session".into(), Value::String(id.into()));
    }
}

#[cfg(test)]
fn open_started_session_in_model(
    model: &mut crate::model::Model,
    target_space: Option<&str>,
    started: &crate::fork::astrolabe::StartedSession,
) -> Result<Value, String> {
    if !crate::fork::astrolabe_session::is_valid_session_id(&started.session_id) {
        return Err("session.start: invalid session id".into());
    }
    let space = target_space
        .filter(|id| model.space(id).is_some())
        .map(str::to_owned)
        .or_else(|| model.active_space().map(|s| s.id.clone()))
        .ok_or_else(|| "session.start: no space yet".to_owned())?;
    let machine = model.space(&space).and_then(|s| s.machine.clone());
    if machine.is_some() {
        return Err(
            "session.start: cannot start a local Astrolabe session in a remote space".into(),
        );
    }
    let tab_id = model.fresh_id_on("tb", machine.as_deref());
    let pane_id = model.fresh_id_on("p", machine.as_deref());
    let tab = crate::model::Tab::with_pane(
        &tab_id,
        "",
        crate::layout::Node::block(
            pane_id.clone(),
            Content::Mod {
                name: "astrolabe-session".into(),
                props: json!({ "session": started.session_id }),
            },
        ),
    );
    model.add_tab(&space, tab);
    model.active = Some(space.clone());
    Ok(json!({
        "ok": true,
        "session": started.session_id,
        "space": space,
        "tab": tab_id,
        "pane": pane_id,
    }))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{Content, FlipOutcome, add_pane_session, flip_pane_content, handoff_labels, handoff_pane, place_handoff_terminal};

    #[test]
    fn a_chat_pane_entry_names_its_session_and_nothing_else_does() {
        let chat = |props: Value| Content::Mod { name: "astrolabe-session".into(), props };
        let entry = |content: &Content| {
            let mut v = json!({ "pane": "p1", "mod": "x" });
            add_pane_session(Some(&mut v), Some(content));
            v.get("session").cloned()
        };
        assert_eq!(entry(&chat(json!({ "session": "cc-1a2b" }))), Some(json!("cc-1a2b")));
        assert_eq!(entry(&chat(json!({ "session": "bad id" }))), None);
        assert_eq!(entry(&chat(json!({ "session": 5 }))), None);
        assert_eq!(entry(&chat(json!({}))), None);
        assert_eq!(entry(&Content::Mod { name: "markdown".into(), props: json!({ "session": "cc-1" }) }), None);
        assert_eq!(entry(&Content::Terminal { terminal: "t1".into() }), None);
        add_pane_session(None, Some(&chat(json!({ "session": "cc-1" }))));
    }

    #[test]
    fn a_handoff_terminal_replaces_only_its_chat_pane_and_flips_back() {
        let chat = |session: &str| Content::Mod { name: "astrolabe-session".into(), props: json!({ "session": session }) };
        let mut other = chat("cc-2");
        assert!(!place_handoff_terminal(&mut other, "cc-1", "t9"));
        let mut file = Content::Mod { name: "markdown".into(), props: json!({ "session": "cc-1" }) };
        assert!(!place_handoff_terminal(&mut file, "cc-1", "t9"));

        let mut content = chat("cc-1");
        assert!(place_handoff_terminal(&mut content, "cc-1", "t9"));
        assert!(matches!(&content, Content::Terminal { terminal } if terminal == "t9"));
        // The terminal's label is what `session.flip` reads to show the Chat again.
        let labels = handoff_labels("sp1", "tb1", "p1", "cc-1");
        assert_eq!(labels["astrolabe.session"], "cc-1");
        assert_eq!(labels["herdr.launch"], "p1");
        let flipped = flip_pane_content(&mut content, None, |t| {
            assert_eq!(t, "t9");
            labels["astrolabe.session"].as_str().map(str::to_owned)
        })
        .unwrap();
        assert_eq!(flipped, FlipOutcome::ToSession { session: "cc-1".into(), terminal: "t9".into() });
    }

    #[test]
    fn handoff_labels_are_upstream_launch_labels_plus_the_session() {
        // Upstream's `start_launch` builds its labels inline (no function to compare with):
        // herdr.space, herdr.tab, herdr.seen "0", herdr.launch. A handoff runs only in a
        // local space, where `mirror::local` returns the id unchanged.
        let labels = handoff_labels("sp1", "tb1", "p1", "cc-1");
        let expected = json!({
            "herdr.space": crate::mirror::local("sp1", None),
            "herdr.tab": crate::mirror::local("tb1", None),
            "herdr.seen": "0",
            "herdr.launch": "p1",
            "astrolabe.session": "cc-1",
        });
        assert_eq!(labels, expected);
    }

    #[test]
    fn a_handoff_prefers_the_focused_chat_pane() {
        let mut model = crate::model::Model::default();
        model.add_space("sp1", "app", "/tmp", crate::model::Tab::new("tb1", "main", "p1", "t1"));
        let chat = || Content::Mod { name: "astrolabe-session".into(), props: json!({ "session": "cc-1" }) };
        model.add_tab("sp1", crate::model::Tab::with_pane("tb2", "", crate::layout::Node::block("p2", chat())));
        model.add_tab("sp1", crate::model::Tab::with_pane("tb3", "", crate::layout::Node::block("p3", chat())));
        assert_eq!(handoff_pane(&model, "cc-9"), None);
        // `add_tab` shows the newest tab, so its pane is the focused one.
        let focused = model.focused_pane();
        let (space, tab, pane) = handoff_pane(&model, "cc-1").unwrap();
        assert_eq!(space, "sp1");
        assert_eq!(Some(pane.clone()), focused);
        assert_eq!((tab.as_str(), pane.as_str()), ("tb3", "p3"));
        // With a terminal focused, the first Chat pane showing the session.
        assert!(model.select_tab("tb1"));
        let (_, tab, pane) = handoff_pane(&model, "cc-1").unwrap();
        assert_eq!((tab.as_str(), pane.as_str()), ("tb2", "p2"));
    }

    #[test]
    fn blank_explicit_session_falls_back_to_terminal_label_or_fails() {
        let mut content = Content::Terminal { terminal: "term-1".into() };
        let outcome = flip_pane_content(&mut content, Some("   \t "), |t| {
            assert_eq!(t, "term-1");
            Some("sess-from-label".into())
        })
        .expect("should fall back to label");
        assert_eq!(
            outcome,
            FlipOutcome::ToSession {
                session: "sess-from-label".into(),
                terminal: "term-1".into(),
            }
        );

        let mut no_label = Content::Terminal { terminal: "term-2".into() };
        let err = flip_pane_content(&mut no_label, Some("   "), |_| None).unwrap_err();
        assert!(err.contains("no astrolabe.session label"), "{err}");
    }

    #[test]
    fn empty_terminal_id_is_not_stored_in_props_and_cannot_flip_back() {
        let mut content = Content::Terminal { terminal: "   ".into() };
        let outcome = flip_pane_content(&mut content, Some("sess-1"), |_| None).unwrap();
        assert_eq!(
            outcome,
            FlipOutcome::ToSession {
                session: "sess-1".into(),
                terminal: "   ".into(),
            }
        );
        match &content {
            Content::Mod { name, props } => {
                assert_eq!(name, "astrolabe-session");
                assert_eq!(props.get("session").and_then(Value::as_str), Some("sess-1"));
                assert!(
                    props.get("terminal").is_none(),
                    "empty terminal id must not be stored in props: {props}"
                );
            }
            other => panic!("expected Content::Mod, got {other:?}"),
        }

        let err = flip_pane_content(&mut content, None, |_| None).unwrap_err();
        assert!(err.contains("no underlying terminal"), "{err}");
    }

    #[test]
    fn round_trip_terminal_to_session_and_back_reports_evicted_session() {
        let mut content = Content::Terminal { terminal: "term-42".into() };
        let to_session = flip_pane_content(&mut content, Some("sess-42"), |_| None).unwrap();
        assert_eq!(
            to_session,
            FlipOutcome::ToSession {
                session: "sess-42".into(),
                terminal: "term-42".into(),
            }
        );

        let to_terminal = flip_pane_content(&mut content, None, |_| None).unwrap();
        assert_eq!(
            to_terminal,
            FlipOutcome::ToTerminal {
                terminal: "term-42".into(),
                evicted_session: Some("sess-42".into()),
            }
        );
        assert!(matches!(content, Content::Terminal { terminal } if terminal == "term-42"));
    }

    #[test]
    fn non_session_mod_pane_refuses_flip() {
        let mut content = Content::Mod { name: "other-mod".into(), props: json!({}) };
        let err = flip_pane_content(&mut content, Some("sess-1"), |_| None).unwrap_err();
        assert!(err.contains("neither a terminal nor an astrolabe-session pane"), "{err}");
    }

    #[test]
    fn invalid_session_id_is_rejected() {
        let mut content = Content::Terminal { terminal: "term-1".into() };
        let err = flip_pane_content(&mut content, Some("../bad"), |_| None).unwrap_err();
        assert!(err.contains("1-64 letters"), "{err}");
    }

    #[test]
    fn model_recognizes_flipped_session_backing_terminal() {
        let mut model = crate::model::Model::default();
        model.add_space(
            "p1",
            "app",
            "/tmp",
            crate::model::Tab::new("c1", "main", "x1", "term-live-1"),
        );
        let tab = model.tab_mut("c1").expect("tab c1");
        let node = tab.root.find_mut("x1").expect("pane x1");
        let crate::layout::Kind::Block { content } = &mut node.kind else {
            panic!("expected block node");
        };
        flip_pane_content(content, Some("sess-live-1"), |_| None).unwrap();

        assert_eq!(model.pane_of("term-live-1").as_deref(), Some("x1"));
        assert_eq!(model.address_of("x1").as_deref(), Some("term-live-1"));
    }

    #[test]
    fn parse_start_args_validates_inputs_and_expands_tilde() {
        #[cfg(windows)]
        let home = std::path::Path::new(r"C:\Users\tester");
        #[cfg(not(windows))]
        let home = std::path::Path::new("/Users/tester");
        let work = home.join("work").to_string_lossy().into_owned();

        let (req, space) = super::parse_start_args(
            &json!({
                "harness": "claude-code",
                "folder": "~/Projects/app",
                "model": "opus",
                "permission_mode": "plan",
                "space_id": "sp1"
            }),
            Some(home),
        )
        .unwrap();
        assert_eq!(req.harness, "claude-code");
        assert_eq!(req.folder, home.join("Projects/app").to_string_lossy());
        assert_eq!(req.model.as_deref(), Some("opus"));
        assert_eq!(req.permission_mode.as_deref(), Some("plan"));
        assert_eq!(space.as_deref(), Some("sp1"));

        // Pi with no permission mode succeeds; Pi with any permission mode fails.
        let (pi_req, _) = super::parse_start_args(
            &json!({ "harness": "pi", "folder": work }),
            Some(home),
        )
        .unwrap();
        assert_eq!(pi_req.harness, "pi");
        assert_eq!(pi_req.permission_mode, None);

        let err = super::parse_start_args(
            &json!({ "harness": "pi", "folder": work, "permission_mode": "manual" }),
            Some(home),
        )
        .unwrap_err();
        assert!(err.contains("pi"), "{err}");

        // Unsafe modes and unsupported harnesses are rejected.
        for bad in ["bypassPermissions", "dontAsk"] {
            let err = super::parse_start_args(
                &json!({ "harness": "claude-code", "folder": work, "permission_mode": bad }),
                Some(home),
            )
            .unwrap_err();
            assert!(err.contains("permission_mode"), "{err}");
        }
        // Safe Codex and ACP (agy) sessions are accepted; unsafe modes/presets are refused.
        let (cx_req, _) = super::parse_start_args(
            &json!({ "harness": "codex", "folder": work, "permission_mode": "read-only" }),
            Some(home),
        )
        .unwrap();
        assert_eq!(cx_req.harness, "codex");
        assert_eq!(cx_req.permission_mode.as_deref(), Some("read-only"));
        for bad in ["danger-full-access", "never", "acceptEdits"] {
            assert!(
                super::parse_start_args(
                    &json!({ "harness": "codex", "folder": work, "permission_mode": bad }),
                    Some(home),
                )
                .is_err(),
                "codex mode {bad:?} must be refused"
            );
        }
        let (acp_req, _) = super::parse_start_args(
            &json!({ "harness": "acp", "folder": work, "preset": "agy" }),
            Some(home),
        )
        .unwrap();
        assert_eq!(acp_req.harness, "acp");
        assert_eq!(acp_req.preset.as_deref(), Some("agy"));
        assert!(
            super::parse_start_args(
                &json!({ "harness": "acp", "folder": work, "preset": "bogus" }),
                Some(home),
            )
            .is_err()
        );
        assert!(
            super::parse_start_args(
                &json!({ "harness": "acp", "folder": work, "permission_mode": "plan" }),
                Some(home),
            )
            .is_err()
        );
        assert!(
            super::parse_start_args(
                &json!({ "harness": "claude-code", "folder": "relative/dir" }),
                Some(home),
            )
            .is_err()
        );
        // The app's own question is the only way to an `allow_folder`, once, whatever comes with it.
        let sent = json!({ "harness": "pi", "folder": work, "allow_folder": work });
        assert_eq!(super::parse_start_args(&sent, Some(home)).unwrap().0.allow_folder, None);
        let ask = super::ask_to_allow("allow1".into(), req.clone(), work.clone());
        assert_eq!(ask["folder"], json!(work));
        for wrong in [json!(work), json!(""), json!(true)] {
            assert_eq!(super::allowed_start(&wrong), None, "{wrong}");
        }
        let allowed = super::StartSessionRequest { allow_folder: Some(work.clone()), ..req };
        assert_eq!(super::allowed_start(&ask["key"]), Some(allowed));
        assert_eq!(super::allowed_start(&ask["key"]), None, "once");

        // `~//etc` must never discard `home` via Path::join.
        let tilde_err = super::parse_start_args(
            &json!({ "harness": "claude-code", "folder": "~//etc" }),
            Some(home),
        )
        .unwrap_err();
        assert!(tilde_err.contains("~//"), "{tilde_err}");

        // Control socket (`person = false`) is always refused.
        let sock_err = super::validate_start_call(
            false,
            &json!({ "harness": "claude-code", "folder": work }),
            Some(home),
        )
        .unwrap_err();
        assert!(sock_err.contains("control socket"), "{sock_err}");
        assert!(
            super::validate_start_call(
                true,
                &json!({ "harness": "claude-code", "folder": work }),
                Some(home),
            )
            .is_ok()
        );
    }

    #[test]
    fn open_started_session_in_model_rejects_remote_space() {
        let mut model = crate::model::Model::default();
        model.add_space(
            "rem/sp1",
            "app",
            "/srv/app",
            crate::model::Tab::new("rem/tb1", "main", "rem/p1", "rem/term-1"),
        );
        model.spaces[0].machine = Some("rem".into());
        let started = crate::fork::astrolabe::StartedSession {
            session_id: "cc-100".into(),
            harness: Some("claude-code".into()),
            cwd: Some("/tmp/app".into()),
        };
        let err = super::open_started_session_in_model(&mut model, Some("rem/sp1"), &started)
            .unwrap_err();
        assert!(err.contains("remote space"), "{err}");
    }

    #[test]
    fn open_started_session_in_model_opens_chat_tab_with_session_prop() {
        let mut model = crate::model::Model::default();
        model.add_space(
            "sp1",
            "app",
            "/tmp/app",
            crate::model::Tab::new("tb1", "main", "p1", "term-1"),
        );
        let started = crate::fork::astrolabe::StartedSession {
            session_id: "cc-99".into(),
            harness: Some("claude-code".into()),
            cwd: Some("/tmp/app".into()),
        };
        let reply = super::open_started_session_in_model(&mut model, Some("sp1"), &started).unwrap();
        assert_eq!(reply["ok"], true);
        assert_eq!(reply["session"], "cc-99");
        let tab_id = reply["tab"].as_str().unwrap();
        let pane_id = reply["pane"].as_str().unwrap();
        let tab = model.tab(tab_id).expect("new tab");
        let node = tab.root.find(pane_id).expect("new pane");
        match &node.kind {
            crate::layout::Kind::Block {
                content: Content::Mod { name, props },
            } => {
                assert_eq!(name, "astrolabe-session");
                assert_eq!(props, &json!({ "session": "cc-99" }));
            }
            other => panic!("expected astrolabe-session mod pane, got {other:?}"),
        }
    }

    #[test]
    fn a_folder_to_allow_opens_the_question_unless_the_palette_is_open() {
        crate::window::fork_mods::tests::in_own_process("window::fork_session::tests", "asks_to_allow");
    }

    #[gpui::test]
    fn asks_to_allow(cx: &mut gpui::TestAppContext) {
        if !crate::window::fork_mods::tests::running_alone("asks_to_allow") {
            return;
        }
        let folder = std::env::temp_dir().to_string_lossy().into_owned(); // absolute on every system
        let layout = json!({ "id": "context", "type": "block", "content": { "tab": "active" } });
        let (view, cx) = crate::window::tests::open_window(cx, "unused", "", layout);
        let (req, _) = super::parse_start_args(&json!({ "harness": "pi", "folder": folder }), None).unwrap();
        let err = crate::fork::astrolabe::StartError { text: "not allowed".into(), not_allowed: Some(folder) };
        let asked = || super::ASKED.with(|a| a.borrow().as_ref().map(|(key, _)| key.clone()));
        view.update_in(cx, |this, window, cx| {
            this.session_not_started(req.clone(), err.clone(), window, cx);
            assert_eq!(this.overlays.iter().filter(|o| o.id == "palette").count(), 1, "the question");
            let key = asked();
            assert!(key.is_some());
            // Asked again while it, or the palette, is open: only the message.
            this.session_not_started(req, err, window, cx);
            assert_eq!(this.overlays.iter().filter(|o| o.id == "palette").count(), 1);
            assert_eq!(asked(), key, "the open question still stands");
        });
    }
}
