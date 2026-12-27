//! FORK(text-menu): what a host needs to draw its own right-click menu over text.
//!
//! An input with no menu handler of its own uses the host's ([`set_input_menu`]).
//! Read-only text selects the word under a right press, then hands the host what was
//! pressed ([`set_text_menu`]). Without a host menu a right press does what it did.

use std::{rc::Rc, sync::Arc};

use gpui::{
    App, ClickEvent, Global, MouseButton, MouseClickEvent, MouseDownEvent, MouseUpEvent, Pixels,
    Point, SharedString, WeakEntity, Window,
};

use crate::{
    TextSelection,
    input::{InputContextMenuCapabilities, NativeMenu},
    text::{LinkClickHandlerFn, TextViewState, handle_link_click},
};

/// Draws an input's right-click menu. The menu it gets holds the input's own
/// items (spelling guesses), or none.
pub type InputMenu =
    Rc<dyn Fn(NativeMenu, InputContextMenuCapabilities, Point<Pixels>, &mut Window, &mut App)>;

struct HostInputMenu(InputMenu);
impl Global for HostInputMenu {}

/// Draws the right-click menu of every input that has no handler of its own.
pub fn set_input_menu(menu: InputMenu, cx: &mut App) {
    cx.set_global(HostInputMenu(menu));
}

pub(crate) fn input_menu(cx: &App) -> Option<InputMenu> {
    cx.try_global::<HostInputMenu>().map(|host| host.0.clone())
}

/// The link under a right press, with what a click on it does.
#[derive(Clone)]
pub struct PressedLink {
    pub url: SharedString,
    pub(crate) handler: Option<Arc<LinkClickHandlerFn>>,
}

impl PressedLink {
    /// Follows the link as a left click at `position` does.
    pub fn follow(&self, position: Point<Pixels>, window: &mut Window, cx: &mut App) {
        let down = MouseDownEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..Default::default()
        };
        let up = MouseUpEvent {
            button: MouseButton::Left,
            position,
            click_count: 1,
            ..Default::default()
        };
        let click = ClickEvent::Mouse(MouseClickEvent { down, up });
        handle_link_click(&self.handler, self.url.clone(), click, window, cx);
    }
}

/// What a right press on a text view landed on.
#[derive(Clone)]
pub struct TextPress {
    pub(crate) view: Option<WeakEntity<TextViewState>>,
    pub link: Option<PressedLink>,
    /// The press left the selection as it was: it landed on it, or on no word.
    /// Otherwise it selected the word there.
    pub kept: bool,
}

impl TextPress {
    /// Whether the view shows Markdown, so [`Self::markdown`] can answer.
    pub fn is_markdown(&self, cx: &App) -> bool {
        self.view.as_ref().and_then(WeakEntity::upgrade).is_some_and(|view| view.read(cx).is_markdown())
    }

    /// The Markdown source under the selection. `None` for a view that isn't
    /// Markdown, and for a selection that reaches into another view.
    pub fn markdown(&self, window: &mut Window, cx: &mut App) -> Option<String> {
        if !TextSelection::in_one_text(window, cx) {
            return None;
        }
        let view = self.view.as_ref()?.upgrade()?;
        let view = view.read(cx);
        let range = view.selected_source_range()?;
        view.source().get(range).map(str::to_owned)
    }

    /// Selects everything in the pressed view, and nothing else.
    pub fn select_all(&self, window: &mut Window, cx: &mut App) {
        if let Some(view) = self.view.as_ref().and_then(WeakEntity::upgrade) {
            TextSelection::clear(window, cx);
            view.update(cx, |view, cx| view.select_all(cx));
        }
    }
}

/// Draws the menu of a pressed text view.
pub type TextMenu = Rc<dyn Fn(TextPress, Point<Pixels>, &mut Window, &mut App)>;

struct HostTextMenu(TextMenu);
impl Global for HostTextMenu {}

/// Draws the right-click menu of every selectable text view.
pub fn set_text_menu(menu: TextMenu, cx: &mut App) {
    cx.set_global(HostTextMenu(menu));
}

pub(crate) fn has_text_menu(cx: &App) -> bool {
    cx.has_global::<HostTextMenu>()
}

/// Runs the host's menu once every listener has had the press. Deferred, not left for
/// the host's root to collect: an overlay hides the press from the root.
pub(crate) fn text_pressed(
    press: TextPress,
    position: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(menu) = cx.try_global::<HostTextMenu>().map(|host| host.0.clone()) {
        window.defer(cx, move |window, cx| menu(press, position, window, cx));
    }
}
