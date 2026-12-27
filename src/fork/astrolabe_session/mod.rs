//! FORK(astrolabe-session): Native GPUI rich session pane (`sessionView(id)`),
//! registered in `herdr-native` as a method-free component so mod JavaScript
//! never sees session text, prompts, or stream events and never sends an
//! approval (`astrolabe_card::tests::no_js_api_sends_an_approval`).

pub mod client;
pub mod diff;
pub mod markdown;
pub mod mentions;
pub mod models;
pub mod notices;
pub mod protocol;
pub mod store;
pub mod view;

use std::{cell::RefCell, collections::HashMap, sync::Arc};

use gpui::{AnyElement, Entity, Subscription, WindowId, div, prelude::*};
use crate::fork::tokens;
use herdr_shell::{
    ArgumentDescriptor, ArgumentSchema, ComponentArgument, ComponentDescriptor,
    ComponentMaterializer, ComponentPayload, ComponentRegistry, ConstructorDescriptor,
    MaterializeRequest, RegistryError,
};

use self::view::SessionView;

/// The constructor a mod imports from `herdr-native`.
pub const CONSTRUCTOR: &str = "sessionView";

/// The registered component's name.
pub const COMPONENT: &str = "AstrolabeSession";

thread_local! {
    /// Retained `Entity<SessionView>` instances keyed by `(WindowId, session_id)`
    /// so mod re-renders reuse the live GPUI view, scroll position, Markdown
    /// chunk cache, and Unix socket connection without recreating them.
    static VIEWS: RefCell<HashMap<(WindowId, String), Entity<SessionView>>> = RefCell::default();
    /// Per-window `on_window_closed` cleanup subscriptions so closing a window
    /// evicts all retained `SessionView` entries belonging to that window.
    static WINDOW_CLOSE_SUBS: RefCell<HashMap<WindowId, Subscription>> = RefCell::default();
}

/// Returns the backing terminal address for an `astrolabe-session` mod pane, if any.
pub fn backing_terminal(node: &crate::layout::Node) -> Option<&str> {
    match node.content() {
        Some(crate::layout::Content::Mod { name, props }) if name == "astrolabe-session" => {
            props.get("terminal").and_then(serde_json::Value::as_str).filter(|s| !s.trim().is_empty())
        }
        _ => None,
    }
}

/// The session an `astrolabe-session` mod pane shows, if any.
pub fn shown_session(node: &crate::layout::Node) -> Option<&str> {
    match node.content() {
        Some(crate::layout::Content::Mod { name, props }) if name == "astrolabe-session" => {
            props.get("session").and_then(serde_json::Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        }
        _ => None,
    }
}

/// Evicts a single retained `SessionView` for `(window_id, session_id)`,
/// releasing its GPUI entity and background socket client.
pub fn evict_session(window_id: WindowId, session_id: &str) {
    VIEWS.with_borrow_mut(|map| {
        map.remove(&(window_id, session_id.to_owned()));
    });
}

/// Presses Stop in the shown Chat of `session_id` (`pane.stop`).
pub fn press_stop(window_id: WindowId, session_id: &str, window: &mut gpui::Window, cx: &mut gpui::App) {
    let view = VIEWS.with_borrow(|map| map.get(&(window_id, session_id.to_owned())).cloned());
    if let Some(view) = view {
        view.update(cx, |view, cx| view.press_stop(window, cx));
    }
}

/// FORK(find): opens Find in the shown Chat of `session_id`.
pub fn open_find(window_id: WindowId, session_id: &str, window: &mut gpui::Window, cx: &mut gpui::App) {
    let view = VIEWS.with_borrow(|map| map.get(&(window_id, session_id.to_owned())).cloned());
    if let Some(view) = view {
        view.update(cx, |view, cx| view.open_find(window, cx));
    }
}

/// FORK(row-picks): types a mention of each file in the shown Chat of `session_id`; false when it can't.
pub fn mention(window_id: WindowId, session_id: &str, files: &herdr_shell::DraggedPaths, window: &mut gpui::Window, cx: &mut gpui::App) -> bool {
    let view = VIEWS.with_borrow(|map| map.get(&(window_id, session_id.to_owned())).cloned());
    view.is_some_and(|view| view.update(cx, |view, cx| view.mention_dropped(files, window, cx)))
}

/// What is written in the message box of `session_id`'s Chat.
#[cfg(test)]
pub fn draft(window_id: WindowId, session_id: &str, cx: &gpui::App) -> String {
    let view = VIEWS.with_borrow(|map| map.get(&(window_id, session_id.to_owned())).cloned());
    view.map(|view| view.read(cx).draft().to_owned()).unwrap_or_default()
}

/// Evicts all retained `SessionView` entries belonging to `window_id`.
pub fn evict_window(window_id: WindowId) {
    VIEWS.with_borrow_mut(|map| {
        map.retain(|(wid, _), _| *wid != window_id);
    });
    crate::fork::look::note_spaces(window_id, std::iter::empty());
}

/// Evicts retained `SessionView` entries for `window_id` whose session is no longer
/// shown by any pane in `model` or `chrome` (e.g. after closing a tab, pane, or space).
pub fn reconcile_window(window_id: WindowId, model: &crate::model::Model, chrome: &crate::layout::Node) {
    // The chat draws in its project's color (`look::look`).
    let shown = model.spaces.iter().flat_map(|s| s.tabs.iter().flat_map(|t| t.root.walk()).filter_map(|n| Some((shown_session(n)?, s.id.as_str()))));
    crate::fork::look::note_spaces(window_id, shown);
    let has_any = VIEWS.with_borrow(|map| map.keys().any(|(wid, _)| *wid == window_id));
    if !has_any {
        return;
    }
    let mut live: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for space in &model.spaces {
        for tab in &space.tabs {
            for n in tab.root.walk() {
                if let Some(id) = shown_session(n) {
                    live.insert(id);
                }
            }
        }
    }
    for n in chrome.walk() {
        if let Some(id) = shown_session(n) {
            live.insert(id);
        }
    }
    VIEWS.with_borrow_mut(|map| {
        map.retain(|(wid, sid), _| *wid != window_id || live.contains(sid.as_str()));
    });
}

/// Registers method-free `sessionView(id)` in `herdr-native`'s catalog (`src/browser/element.rs`).
pub fn register(registry: &mut ComponentRegistry) -> Result<(), RegistryError> {
    registry.register(
        ComponentDescriptor::new(COMPONENT, Arc::new(Materializer))
            .with_constructors(vec![ConstructorDescriptor::new(
                CONSTRUCTOR,
                vec![ArgumentDescriptor::new("id", ArgumentSchema::String)],
                payload,
            )])
            .with_methods(Vec::new())
            .with_documentation(
                "A native Astrolabe session pane, drawn by Herdr: `sessionView(id)` with the relay's session id. \
                 Streams events directly from `session.sock` in Rust; no session text or stream events pass through mod JavaScript, \
                 and waiting approvals embed the native `approvalCard`.",
            ),
    )?;
    Ok(())
}

/// The relay's session id rule: 1-64 ASCII letters, digits, `-` or `_`. Checked before an id
/// reaches the socket client, so a bad id fails once here instead of reconnecting forever.
pub fn is_valid_session_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

struct Named {
    id: String,
}

fn payload(args: &[ComponentArgument]) -> Result<ComponentPayload, String> {
    match args {
        // An empty id draws the "no session selected" placeholder.
        [ComponentArgument::String(id)] if id.is_empty() || is_valid_session_id(id) => {
            Ok(ComponentPayload::new(Named { id: id.clone() }))
        }
        _ => Err("sessionView(id): id is an Astrolabe session id, 1-64 letters, digits, '-' or '_'".into()),
    }
}

struct Materializer;

impl ComponentMaterializer for Materializer {
    fn materialize(&self, mut request: MaterializeRequest<'_>) -> anyhow::Result<AnyElement> {
        let id = request
            .payload()
            .downcast_ref::<Named>()
            .map(|n| n.id.clone())
            .ok_or_else(|| anyhow::anyhow!("sessionView: no session id"))?;
        let _ = request.take_style();
        let _ = request.take_children()?;

        if id.trim().is_empty() {
            return Ok(div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(tokens::text::META)
                .text_color(crate::settings::color("dim"))
                .child("No Astrolabe session selected.")
                .into_any_element());
        }

        request.with_window_app(|window, cx| {
            let window_id = window.window_handle().window_id();
            let key = (window_id, id.clone());
            if let Some(existing) = VIEWS.with_borrow(|map| map.get(&key).cloned()) {
                return Ok(existing.into_any_element());
            }

            let created = cx.new(|cx| SessionView::new(id, window, cx));
            VIEWS.with_borrow_mut(|map| {
                map.insert(key, created.clone());
            });

            let needs_hook = WINDOW_CLOSE_SUBS.with_borrow(|subs| !subs.contains_key(&window_id));
            if needs_hook {
                let sub = cx.on_window_closed(move |cx, closed_id| {
                    if closed_id == window_id {
                        evict_window(closed_id);
                        cx.defer(move |_| {
                            WINDOW_CLOSE_SUBS.with_borrow_mut(|subs| {
                                subs.remove(&closed_id);
                            });
                        });
                    }
                });
                WINDOW_CLOSE_SUBS.with_borrow_mut(|subs| {
                    subs.insert(window_id, sub);
                });
            }

            Ok(created.into_any_element())
        })
    }
}
