//! Builds without browsers (not macOS, or no `browser` feature): blocks show
//! a placeholder, commands say why, nothing opens.

use gpui::{AnyElement, App, IntoElement, ParentElement, Styled, Window, div};
use serde_json::Value;

use crate::layout::Node;
use crate::model::Model;

/// Why there's no browser, for commands that need one.
const UNAVAILABLE: &str =
    "browser panes need a macOS build of Herdr with the `browser` feature (just browser-dev); this build shows them as placeholders";

/// Never sent in this build.
pub enum Event {}

#[derive(Default)]
pub struct Browsers;

impl Browsers {
    pub fn new() -> Self {
        Browsers
    }

    pub fn events(&mut self) -> Option<async_channel::Receiver<Event>> {
        None
    }

    pub fn apply(&mut self, event: Event) -> super::Update {
        match event {}
    }

    #[allow(dead_code)]
    pub fn prepare_open(&mut self,_url: &str, _model: &Model, _chrome: &Node) -> Result<(String, String), String> {
        Err(UNAVAILABLE.into())
    }

    pub fn prepare_open_for(&mut self, _url: &str, _agent_profile: bool, _model: &Model, _chrome: &Node) -> Result<(String, String), String> {
        Err(UNAVAILABLE.into())
    }

    pub fn flush_session_if_due(&mut self, _force: bool) {}

    pub fn needs_session_flush(&self) -> bool {
        false
    }

    pub fn take_restored_urls(&mut self) -> Vec<(String, String)> {
        Vec::new()
    }

    pub fn check_attach_epoch(&self, _req: &Value, _wanted: Option<&str>) -> Result<(), String> {
        Ok(())
    }

    pub fn reconcile(&mut self, _model: &Model, _chrome: &Node, _window: &mut Window, _cx: &mut App) {}

    pub fn command(&mut self, _name: &str, _browser: &str, _args: &Value) -> Result<Value, String> {
        Err(UNAVAILABLE.into())
    }

    pub fn agent_profile(&self, _browser: &str) -> bool {
        false
    }

    pub fn named_profile(&self, _wanted: &str) -> Result<Option<String>, String> {
        Err(UNAVAILABLE.into())
    }

    pub fn prepare_switch(&mut self, _browser: &str, _profile: Option<String>, _model: &Model, _chrome: &Node) -> Result<Option<super::pages::PageRef>, String> {
        Err(UNAVAILABLE.into())
    }

    pub fn share_profiles(&self) {}

    pub fn profiles_changed(&self) {}

    pub fn count_profile_data(&self, _cx: &mut App) -> Result<Value, String> {
        Ok(Value::Null)
    }

    pub fn sign_out_profile(&self, _profile: Option<String>, _cx: &mut App) -> Result<Value, String> {
        Err(UNAVAILABLE.into())
    }

    pub fn delete_profile_data(&mut self, _id: &str, _cx: &mut App) {}

    pub fn new_profile(&self, _name: &str) -> Result<Option<String>, String> {
        Err(UNAVAILABLE.into())
    }

    /// FORK(browser-tabs): no engine opens a page from a link here, so none is unknown.
    pub fn knows(&self, _browser: &str) -> bool {
        true
    }

    pub fn named_of(&self, _browser: &str) -> Option<String> {
        None
    }

    pub fn switched(&mut self, _old: super::pages::PageRef, _new: &str) -> u64 {
        0
    }

    pub fn undo_switch(&mut self, _browser: &str) -> Option<super::pages::PageRef> {
        None
    }

    pub fn end_undo(&mut self, _number: u64) -> bool {
        false
    }

    pub fn info(&self, _browser: &str, _focused: bool) -> Option<Value> {
        None
    }

    pub fn page_url(&self, _browser: &str) -> Option<String> {
        None
    }

    pub fn drop_child(&mut self, _browser: &str) {}

    pub fn is_bare(&self, _browser: &str) -> bool {
        true // no engine, so never a page to show
    }

    pub fn saved_title(&self, _browser: &str) -> Option<String> {
        None
    }

    pub fn list(&self, _focused_pane: Option<&str>) -> Vec<Value> {
        Vec::new()
    }

    pub fn is_chromeless(&self, _browser: &str) -> Option<bool> {
        None
    }

    pub fn has_loaded_extensions(&self) -> bool {
        false
    }

    pub fn agent_state(&self, _browser: &str) -> Option<(bool, Option<String>)> {
        None
    }

    pub fn agents_on(&self) -> Vec<(String, Option<String>)> {
        Vec::new()
    }

    pub fn set_agent_access(&mut self, _browser: &str, _on: bool, _from: super::Source) -> Result<(), String> {
        Err(UNAVAILABLE.into())
    }

    pub fn attach(&mut self, _terminal: &str, _space: &str, _tab: &str, _wanted: Option<&str>, _check: bool, _tab_of: &dyn Fn(&str) -> Option<String>) -> Result<serde_json::Value, String> {
        Err(UNAVAILABLE.into())
    }

    /// No pages: Herdr always has the keyboard.
    pub fn keys(&mut self, _page: Option<&str>, _window: &mut Window, _cx: &mut App) -> bool {
        false
    }

    pub fn is_page_focus(&self, _focus: &gpui::FocusHandle, _cx: &App) -> bool {
        false
    }

    /// No agent browsers, so no dialog.
    pub fn ask(&mut self, _browser: &str) -> Result<super::Ask, String> {
        Err(UNAVAILABLE.into())
    }

    /// Never asked: nothing turns access on.
    pub fn answer(&mut self, _ask: &super::Ask, _reply: super::Reply) -> Result<bool, String> {
        Err(UNAVAILABLE.into())
    }

    /// No pages, so the window always draws [`Self::element`].
    pub fn drawn_by_mod(&self, _node: &str, _browser: &str) -> bool {
        false
    }

    pub fn owns(&self, _node: &str, _browser: &str) -> bool {
        false
    }

    pub fn element(&self, _node: &str, browser: &str, url: &str, look: super::Look) -> AnyElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_1()
            .p_4()
            .bg(look.surface)
            .text_color(look.dim)
            .child(div().text_color(look.text).child(placeholder(browser, url)))
            .child(UNAVAILABLE)
            .into_any_element()
    }

    pub fn frame_end(&self) -> Option<AnyElement> {
        None
    }
}

/// The placeholder's line: the saved url as scheme and host, as native's
/// placeholder shows it, since `herdr-app shot` gives it to any control
/// client (CAM-2398).
fn placeholder(browser: &str, url: &str) -> String {
    format!("Browser {browser}: {}", super::public_url(url))
}

/// No pages to show.
pub fn page(_browser: &str, _whole: bool, _surface: gpui::Hsla) -> Option<AnyElement> {
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_placeholder_shows_only_the_host() {
        assert_eq!(super::placeholder("b1", "https://a.test/dl/MADEUPPATHTOKEN0001?code=MADEUPQUERYVALUE01"), "Browser b1: https://a.test");
    }
}
