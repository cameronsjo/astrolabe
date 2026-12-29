//! FORK(text-menu): the app's right-click menu over text: every text box, and
//! text you can select in a Doc, a Chat or any mod. Drawn here so it looks like
//! the mods' menus (`astrolabe-menu`) and can act on the field or the words the
//! press landed on. The Mac's own menu shows only over a web page.
//!
//! One menu is open at a time. It holds the keyboard until it closes, then
//! gives it back to what had it. `docs/fork/interactions.md` has the rules:
//! open first, copy next, whatever ends something last.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    Action, AnyElement, App, FocusHandle, InteractiveElement as _, IntoElement as _, KeyDownEvent, ParentElement as _, Pixels, Point, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, WindowId, anchored, deferred, div, prelude::FluentBuilder as _, px,
};
use gpui_base::{
    ElementExt as _,
    input::{Copy, Cut, InputContextMenuCapabilities, NativeMenu, NativeMenuItem, Paste, SelectAll, Undo},
};

use crate::{
    fork::{astrolabe_modal::MODAL_PRIORITY, tokens},
    settings::{color, z},
};

/// What an item does once the menu has closed and the keyboard is back.
pub type Run = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone)]
pub enum Entry {
    Item(Item),
    /// A quiet line of text: where a link goes.
    Note(SharedString),
    Line,
}

#[derive(Clone)]
pub struct Item {
    pub label: SharedString,
    /// The key that does the same, as keys.json spells it; empty for none.
    pub keys: &'static str,
    pub enabled: bool,
    /// It closes or ends something: drawn in red.
    pub ends: bool,
    pub run: Run,
}

impl Item {
    pub fn new(label: impl Into<SharedString>, run: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        Self { label: label.into(), keys: "", enabled: true, ends: false, run: Rc::new(run) }
    }

    /// An item that sends `action` to whatever had the keyboard.
    fn action(label: impl Into<SharedString>, action: Box<dyn Action>) -> Self {
        Self::new(label, move |window, cx| window.dispatch_action(action.boxed_clone(), cx))
    }

    /// `mac` on a Mac, `other` elsewhere.
    pub fn keys(mut self, mac: &'static str, other: &'static str) -> Self {
        self.keys = if cfg!(target_os = "macos") { mac } else { other };
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn ends(mut self, ends: bool) -> Self {
        self.ends = ends;
        self
    }
}

impl From<Item> for Entry {
    fn from(item: Item) -> Self {
        Self::Item(item)
    }
}

/// An item the view under the pointer adds to a text menu: its label, and what it
/// does with the words that were selected before the press, if it was on them.
#[derive(Clone)]
pub struct Offer {
    pub label: SharedString,
    pub run: Rc<dyn Fn(Option<String>, &mut Window, &mut App)>,
}

struct Menu {
    window: WindowId,
    at: Point<Pixels>,
    entries: Vec<Entry>,
    /// The highlighted entry; None until a key or the pointer picks one.
    on: Option<usize>,
    focus: FocusHandle,
    before: Option<FocusHandle>,
}

thread_local! {
    static OPEN: RefCell<Option<Menu>> = const { RefCell::new(None) };
    static OFFERS: RefCell<Vec<Offer>> = const { RefCell::new(Vec::new()) };
}

/// A Return this soon after one that went somewhere belongs to it: pressed twice by accident, or held.
/// X11 doesn't say a key is held, so this is longer than its first repeat takes (660 ms).
const SAME_RETURN: Duration = Duration::from_millis(750);
/// And this soon after one that was left out: the next repeat of a held key, not someone pressing again.
const NEXT_REPEAT: Duration = Duration::from_millis(150);

thread_local! {
    /// Set when Return picked a menu's item or opened a row: until when another one belongs to it.
    static RETURN_USED: Cell<Option<Instant>> = const { Cell::new(None) };
    /// Set with it, until the key is let go: a Mac can wait longer than `SAME_RETURN` before the first repeat.
    static RETURN_DOWN: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// The longest a key is taken to be down with no word of it: more than a Mac's slowest first repeat (1.8 s).
const STILL_DOWN: Duration = Duration::from_millis(2500);

pub fn return_used() {
    let now = Instant::now();
    RETURN_USED.set(Some(now + SAME_RETURN));
    RETURN_DOWN.set(Some(now + STILL_DOWN));
}

pub fn key_up(ev: &gpui::KeyUpEvent) {
    if ev.keystroke.key == "enter" {
        RETURN_DOWN.set(None);
    }
}

/// Whether this key is the Return that just brought the keyboard here, still down or doubled. A
/// terminal must not get it: at a permission prompt it would say yes to something no one has read.
/// With ⌃ too: ⌃Return opens a row's menu.
pub fn return_spent(ev: &KeyDownEvent) -> bool {
    spent(&ev.keystroke, ev.is_held)
}

/// The same where nothing says a key is held, before it reaches a binding.
pub fn return_doubled(stroke: &gpui::Keystroke) -> bool {
    let now = Instant::now();
    let down = stroke.key == "enter" && RETURN_DOWN.get().is_some_and(|until| now < until);
    RETURN_DOWN.set(down.then(|| now + STILL_DOWN));
    spent(stroke, down)
}

fn spent(stroke: &gpui::Keystroke, is_held: bool) -> bool {
    let now = Instant::now();
    if let Some(until) = RETURN_USED.get().filter(|until| stroke.key == "enter" && (is_held || now < *until)) {
        RETURN_USED.set(Some(until.max(now + NEXT_REPEAT)));
        return true;
    }
    RETURN_USED.set(None);
    false
}

/// Adds items to the menu this right press opens. Call it from a `MouseButton::Right`
/// listener. A press on text opens the text's menu with them; one beside it, theirs alone.
pub fn offer(offers: impl IntoIterator<Item = Offer>, at: Point<Pixels>, window: &mut Window, cx: &mut App) {
    OFFERS.with_borrow_mut(|held| held.extend(offers));
    // The text heard the press first, so its menu has taken the offers by now.
    window.defer(cx, move |window, cx| {
        let mut entries = offered(take_offers(), None);
        if !entries.is_empty() && let Some(find) = crate::window::pressed_find(window, cx) {
            entries.extend([Entry::Line, find]);
        }
        open(entries, at, window, cx);
    });
}

pub fn take_offers() -> Vec<Offer> {
    OFFERS.take()
}

/// The menu's entries for `offers`; `words` is what was selected before the press.
pub fn offered(offers: Vec<Offer>, words: Option<String>) -> Vec<Entry> {
    offers
        .into_iter()
        .map(|offer| {
            let words = words.clone();
            Item::new(offer.label, move |window, cx| (offer.run)(words.clone(), window, cx)).into()
        })
        .collect()
}

/// Every text box and every text you can select gets this menu, a mod's as well as our own.
pub fn init(cx: &mut App) {
    gpui_base::context_press::set_text_menu(Rc::new(crate::window::text_pressed), cx);
    gpui_base::context_press::set_input_menu(
        Rc::new(|own, can, at, window, cx| {
            let find = (!can.is_editable()).then(|| crate::window::pressed_find(window, cx)).flatten();
            open(input_entries(own, can, find), at, window, cx);
        }),
        cx,
    );
}

/// A text box's menu: spelling first when the press was on a misspelled word. `find`: its pane's Find.
fn input_entries(own: NativeMenu, can: InputContextMenuCapabilities, find: Option<Entry>) -> Vec<Entry> {
    // The field's own list ends in Cut, Copy and Paste after a line; ours replace those.
    let mut entries: Vec<Entry> = own
        .items
        .into_iter()
        .map_while(|item| match item {
            NativeMenuItem::Action { label, disabled, action } => Some(Item::action(label, action).enabled(!disabled).into()),
            NativeMenuItem::Separator => None,
        })
        .collect();
    if entries.is_empty() {
        entries.push(Item::action("Undo", Box::new(Undo)).keys("cmd-z", "ctrl-z").enabled(can.is_editable()).into());
    }
    entries.extend([
        Entry::Line,
        Item::action("Cut", Box::new(Cut)).keys("cmd-x", "ctrl-x").enabled(can.is_editable() && can.is_copyable()).into(),
        Item::action("Copy", Box::new(Copy)).keys("cmd-c", "ctrl-c").enabled(can.is_copyable()).into(),
        Item::action("Paste", Box::new(Paste)).keys("cmd-v", "ctrl-v").enabled(can.is_editable()).into(),
    ]);
    entries.extend(find);
    entries.push(Item::action("Select all", Box::new(SelectAll)).keys("cmd-a", "ctrl-a").into());
    entries
}

/// Opens a menu at `at`, in place of any other, and gives it the keyboard.
pub fn open(entries: Vec<Entry>, at: Point<Pixels>, window: &mut Window, cx: &mut App) {
    if !entries.iter().any(|e| matches!(e, Entry::Item(_))) {
        return;
    }
    let here = window.window_handle().window_id();
    let focus = cx.focus_handle();
    // One menu opened over another gives the keyboard back to what the first took it from.
    let before = match OPEN.take() {
        Some(old) if old.window == here => old.before,
        _ => window.focused(cx),
    };
    OPEN.set(Some(Menu { window: here, at, entries, on: None, focus: focus.clone(), before }));
    window.focus(&focus, cx);
    window.refresh();
}

/// The same for a menu opened by a key: its first item is picked already.
pub fn open_at_first(entries: Vec<Entry>, at: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let first = step(&entries, None, true);
    open(entries, at, window, cx);
    OPEN.with_borrow_mut(|open| {
        if let Some(menu) = open {
            menu.on = first;
        }
    });
}

pub fn open_in(here: WindowId) -> bool {
    OPEN.with_borrow(|open| open.as_ref().is_some_and(|m| m.window == here))
}

/// Where `restore_focus` puts the keyboard while a menu is open.
pub fn focus_in(here: WindowId) -> Option<FocusHandle> {
    OPEN.with_borrow(|open| open.as_ref().filter(|m| m.window == here).map(|m| m.focus.clone()))
}

fn close(window: &mut Window, cx: &mut App) {
    if let Some(menu) = OPEN.take() {
        if let Some(before) = menu.before {
            window.focus(&before, cx);
        }
        window.refresh();
    }
}

fn choose(ix: usize, window: &mut Window, cx: &mut App) {
    let run = OPEN.with_borrow(|open| match open.as_ref()?.entries.get(ix)? {
        Entry::Item(item) if item.enabled => Some(item.run.clone()),
        _ => None,
    });
    if let Some(run) = run {
        close(window, cx);
        run(window, cx);
    }
}

/// The next item a press can use, round and round; `on` when there is none.
fn step(entries: &[Entry], on: Option<usize>, down: bool) -> Option<usize> {
    let n = entries.len();
    let from = on.unwrap_or(if down { n.saturating_sub(1) } else { 0 });
    (1..=n)
        .map(|by| if down { (from + by) % n } else { (from + n - by) % n })
        .find(|&i| matches!(&entries[i], Entry::Item(item) if item.enabled))
        .or(on)
}

/// The item whose key is the platform's edit key and `letter` (⌘V is `v`).
fn item_for(letter: &str) -> Option<usize> {
    let keys = format!("{}-{letter}", if cfg!(target_os = "macos") { "cmd" } else { "ctrl" });
    OPEN.with_borrow(|open| open.as_ref()?.entries.iter().position(|e| matches!(e, Entry::Item(item) if item.keys == keys)))
}

/// An edit key pressed while the menu is open does what its item does. With no such
/// item it does nothing: it must not reach a terminal behind the menu.
fn edit(letter: &str, window: &mut Window, cx: &mut App) {
    if let Some(ix) = item_for(letter) {
        choose(ix, window, cx);
    }
    cx.stop_propagation();
}

/// The letter of an edit command, whichever way it was pressed.
fn edit_letter(id: &str) -> Option<&'static str> {
    match id {
        "terminal.copy" => Some("c"),
        "terminal.paste" | "terminal.paste_image" => Some("v"),
        "terminal.select_all" => Some("a"),
        _ => None,
    }
}

/// Any command but an edit one closes the menu, then runs where the keyboard was.
fn command(id: &str, window: &mut Window, cx: &mut App) {
    match edit_letter(id) {
        Some(letter) => edit(letter, window, cx),
        None => {
            close(window, cx);
            cx.propagate();
        }
    }
}

fn key(ev: &KeyDownEvent, window: &mut Window, cx: &mut App) {
    let letter = ev.keystroke.key.as_str();
    let platform = if cfg!(target_os = "macos") { gpui::Modifiers::command() } else { gpui::Modifiers::control() };
    if ev.keystroke.modifiers == platform && item_for(letter).is_some() {
        return edit(letter, window, cx);
    }
    // A row's longer copy.
    if ev.keystroke.modifiers == (gpui::Modifiers { alt: true, ..platform }) && letter == "c" {
        let keys = if cfg!(target_os = "macos") { "alt-cmd-c" } else { "ctrl-alt-c" };
        if let Some(ix) = OPEN.with_borrow(|open| open.as_ref()?.entries.iter().position(|e| matches!(e, Entry::Item(item) if item.keys == keys))) {
            choose(ix, window, cx);
        }
        return cx.stop_propagation();
    }
    match letter {
        "escape" => close(window, cx),
        // The ⌃Return that opened this menu, still down: it chose nothing.
        "enter" if ev.is_held => {}
        "enter" => {
            if let Some(on) = OPEN.with_borrow(|open| open.as_ref().and_then(|m| m.on)) {
                return_used();
                choose(on, window, cx);
            }
        }
        key @ ("up" | "down") => {
            OPEN.with_borrow_mut(|open| {
                if let Some(m) = open {
                    m.on = step(&m.entries, m.on, key == "down");
                }
            });
            window.refresh();
        }
        _ => return,
    }
    cx.stop_propagation();
}

/// What the window's root draws, above everything else.
pub fn layer(window: &mut Window) -> Option<AnyElement> {
    let here = window.window_handle().window_id();
    let (at, entries, on, focus) =
        OPEN.with_borrow(|open| open.as_ref().filter(|m| m.window == here).map(|m| (m.at, m.entries.clone(), m.on, m.focus.clone())))?;
    let panel = div()
        .id("text-menu")
        .debug_selector(|| "text-menu".into())
        .track_focus(&focus)
        .key_context("TextMenu")
        .on_key_down(key)
        // The keymap and the Mac's Edit menu send commands, which come before a key does.
        .on_action(|a: &herdr_shell::action::ShellAction, window, cx| command(a.id(), window, cx))
        .on_action(|a: &crate::keys::CommandBinding, window, cx| command(&a.command().map(|(name, _)| name).unwrap_or_default(), window, cx))
        .on_action(|_: &Undo, window, cx| edit("z", window, cx))
        .on_action(|_: &Cut, window, cx| edit("x", window, cx))
        .occlude()
        .keep_text_selection("text-menu-panel-keep")
        .w(z(210.))
        .p(z(4.))
        .flex()
        .flex_col()
        .bg(color("popover"))
        .border_1()
        .border_color(color("border"))
        .rounded(z(super::custom_look::corner(8.)))
        .shadow_lg()
        .text_size(z(tokens::text::META.into()))
        .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
        .children(entries.into_iter().enumerate().map(|(ix, entry)| row(ix, entry, on == Some(ix))));
    let backdrop = div()
        .id("text-menu-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        // Closing the menu leaves the words selected, as the Mac does.
        .keep_text_selection("text-menu-keep")
        .on_any_mouse_down(|_, window, cx| {
            close(window, cx);
            window.prevent_default();
            cx.stop_propagation();
        })
        .child(anchored().position(at).snap_to_window_with_margin(px(8.)).child(panel));
    Some(deferred(backdrop).with_priority(MODAL_PRIORITY).into_any_element())
}

fn row(ix: usize, entry: Entry, on: bool) -> AnyElement {
    let item = match entry {
        Entry::Item(item) => item,
        Entry::Note(text) => return div().px(z(8.)).py(z(4.)).flex_none().text_color(color("dim")).child(text).into_any_element(),
        Entry::Line => return div().mx(z(8.)).my(z(4.)).h(px(1.)).flex_none().bg(color("border")).into_any_element(),
    };
    let enabled = item.enabled;
    div()
        .id(("text-menu-item", ix))
        .debug_selector(|| format!("text-menu-{}", item.label))
        .h(z(31.))
        .flex_none()
        .px(z(8.))
        .gap(z(12.))
        .flex()
        .items_center()
        .justify_between()
        .rounded(z(tokens::radius::CONTROL.into()))
        .text_color(color(if !enabled { "dim" } else if item.ends { "blocked" } else { "foreground" }))
        .when(!enabled, |el| el.opacity(tokens::state::DISABLED))
        .when(on, |el| el.bg(color("selected")))
        .when(enabled, |el| {
            el.hover(|s| s.bg(color("hover")))
                .active(|s| s.bg(tokens::press()))
                .on_click(move |_, window, cx| choose(ix, window, cx))
        })
        .child(div().min_w(px(0.)).truncate().child(item.label))
        .when(!item.keys.is_empty(), |el| el.child(div().flex_none().text_color(color("dim")).child(crate::keys::shortcut_label(item.keys))))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, Focusable as _};

    fn labels(entries: &[Entry]) -> Vec<String> {
        entries.iter().map(|e| match e { Entry::Item(i) => format!("{}{}", i.label, if i.enabled { "" } else { " (off)" }), Entry::Note(t) => t.to_string(), Entry::Line => "-".into() }).collect()
    }

    #[test]
    fn a_text_box_offers_what_it_can_do() {
        let can = InputContextMenuCapabilities::new().selection(true);
        assert_eq!(labels(&input_entries(NativeMenu::new(), can, None)), ["Undo", "-", "Cut", "Copy", "Paste", "Select all"]);
        let read = InputContextMenuCapabilities::new().readonly(true);
        assert_eq!(labels(&input_entries(NativeMenu::new(), read, None)), ["Undo (off)", "-", "Cut (off)", "Copy (off)", "Paste (off)", "Select all"]);
        // A hidden password never reaches the clipboard.
        let hidden = InputContextMenuCapabilities::new().selection(true).masked(true);
        assert_eq!(labels(&input_entries(NativeMenu::new(), hidden, None)), ["Undo", "-", "Cut (off)", "Copy (off)", "Paste", "Select all"]);
    }

    #[test]
    fn the_return_that_went_somewhere_is_not_typed_there() {
        let press = |key: &'static str, is_held| KeyDownEvent { keystroke: gpui::Keystroke::parse(key).unwrap(), is_held, prefer_character_input: false };
        assert!(!return_spent(&press("enter", false)));
        return_used();
        assert!(return_spent(&press("enter", true)) && return_spent(&press("enter", false)), "still down, or doubled");
        assert!(return_spent(&press("ctrl-enter", false)), "from ⌃Return");
        RETURN_USED.set(Some(Instant::now()));
        assert!(return_spent(&press("enter", true)) && return_spent(&press("enter", false)), "held for longer, on X11 too");
        RETURN_USED.set(Some(Instant::now()));
        assert!(!return_spent(&press("enter", false)), "pressed anew");
        assert!(!return_spent(&press("enter", true)), "and that one repeats as ever");
        return_used();
        assert!(!return_spent(&press("a", false)) && !return_spent(&press("enter", false)), "typing went on");
        // Before a binding nothing says it is held: it is until it is let go, however late its first repeat.
        let doubled = |key: &'static str| return_doubled(&press(key, false).keystroke);
        let up = || key_up(&gpui::KeyUpEvent { keystroke: gpui::Keystroke::parse("enter").unwrap() });
        return_used();
        RETURN_USED.set(Some(Instant::now()));
        assert!(doubled("enter") && doubled("enter"), "still down");
        up();
        assert!(doubled("enter"), "a repeat's own time");
        RETURN_USED.set(Some(Instant::now()));
        assert!(!doubled("enter"), "let go and pressed anew");
        return_used();
        assert!(!doubled("a") && !doubled("enter"), "typing went on");
    }

    #[test]
    fn a_misspelled_word_puts_its_guesses_first() {
        let own = NativeMenu::new().menu("their", Box::new(Undo)).menu("Learn Spelling", Box::new(Undo)).separator().menu("Cut", Box::new(Cut));
        let can = InputContextMenuCapabilities::new().selection(true);
        assert_eq!(labels(&input_entries(own, can, None)), ["their", "Learn Spelling", "-", "Cut", "Copy", "Paste", "Select all"]);
    }

    #[test]
    fn the_arrows_skip_lines_and_what_is_off() {
        let off = Item::new("b", |_, _| {}).enabled(false);
        let list: Vec<Entry> = vec![Item::new("a", |_, _| {}).into(), Entry::Line, off.into(), Item::new("c", |_, _| {}).into()];
        assert_eq!(step(&list, None, true), Some(0));
        assert_eq!(step(&list, None, false), Some(3));
        assert_eq!(step(&list, Some(0), true), Some(3));
        assert_eq!(step(&list, Some(3), true), Some(0));
    }

    /// A text box and a Markdown view under the menu's layer, as the window draws them.
    struct Page {
        input: gpui::Entity<gpui_base::input::InputState>,
    }

    impl gpui::Render for Page {
        fn render(&mut self, window: &mut Window, _: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
            div()
                .size_full()
                .relative()
                .child(gpui_base::TextSelectionLayer)
                .child(div().h(px(30.)).w(px(300.)).child(gpui_base::input::Input::new(&self.input)))
                .child(
                    div().h(px(100.)).w(px(300.)).debug_selector(|| "words".into()).child(
                        gpui_base::text::TextView::markdown("words", "alpha **beta** gamma").scrollable(false).selectable(true),
                    ),
                )
                .children(layer(window))
        }
    }

    fn page(cx: &mut gpui::TestAppContext) -> (gpui::Entity<Page>, &mut gpui::VisualTestContext) {
        cx.update(|cx| {
            gpui_base::init(cx);
            init(cx);
            gpui_base::context_press::set_text_menu(
                Rc::new(|press, at, window, cx| {
                    let copy = Item::new("Copy", |window, cx| {
                        let text = gpui_base::TextSelection::selected_text(window, cx);
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    });
                    let (all, md) = (press.clone(), press);
                    let all = Item::new("All", move |window, cx| all.select_all(window, cx));
                    let md = Item::new("Markdown", move |window, cx| {
                        let text = md.markdown(window, cx).unwrap_or_default();
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    });
                    open(vec![copy.into(), all.into(), md.into()], at, window, cx);
                }),
                cx,
            );
        });
        let (page, cx) = cx.add_window_view(|window, cx| Page {
            input: cx.new(|cx| gpui_base::input::InputState::new(window, cx).default_value("field words")),
        });
        cx.run_until_parked();
        (page, cx)
    }

    fn right_click(at: Point<Pixels>, cx: &mut gpui::VisualTestContext) {
        cx.simulate_mouse_move(at, None, Default::default());
        cx.simulate_mouse_down(at, gpui::MouseButton::Right, Default::default());
        cx.simulate_mouse_up(at, gpui::MouseButton::Right, Default::default());
        cx.run_until_parked();
    }

    fn pick(item: &'static str, cx: &mut gpui::VisualTestContext) {
        let at = cx.debug_bounds(item).unwrap_or_else(|| panic!("no {item}")).center();
        cx.simulate_mouse_move(at, None, Default::default());
        cx.simulate_click(at, Default::default());
        cx.run_until_parked();
    }

    fn copied(cx: &mut gpui::VisualTestContext) -> String {
        cx.update(|_, cx| cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default())
    }

    #[gpui::test]
    fn a_text_box_cuts_and_pastes_from_its_menu(cx: &mut gpui::TestAppContext) {
        let (page, cx) = page(cx);
        let at = gpui::point(px(12.), px(10.));
        right_click(at, cx);
        pick("text-menu-Select all", cx);
        right_click(at, cx);
        pick("text-menu-Cut", cx);
        assert_eq!(copied(cx), "field words");
        page.read_with(cx, |page, cx| assert_eq!(page.input.read(cx).value().as_str(), ""));
        // The same with keys alone: down past Undo and Cut to Paste, since nothing is selected.
        right_click(at, cx);
        cx.simulate_keystrokes("down down enter");
        cx.run_until_parked();
        page.read_with(cx, |page, cx| assert_eq!(page.input.read(cx).value().as_str(), "field words"));
        cx.update(|window, cx| {
            assert!(!open_in(window.window_handle().window_id()));
            assert!(page.read(cx).input.read(cx).focus_handle(cx).is_focused(window), "the menu gives the keyboard back");
        });
    }

    #[gpui::test]
    fn an_edit_key_works_the_open_menu_and_goes_no_further(cx: &mut gpui::TestAppContext) {
        let (page, cx) = page(cx);
        let at = gpui::point(px(12.), px(10.));
        let send = |id: &'static str, cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| window.dispatch_action(Box::new(herdr_shell::action::ShellAction::new(id)), cx));
            cx.run_until_parked();
        };
        let open = |cx: &mut gpui::VisualTestContext| cx.update(|window, _| open_in(window.window_handle().window_id()));
        right_click(at, cx);
        send("terminal.select_all", cx);
        right_click(at, cx);
        cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-x" } else { "ctrl-x" });
        cx.run_until_parked();
        assert_eq!(copied(cx), "field words");
        right_click(at, cx);
        send("terminal.paste", cx);
        assert!(!open(cx));
        page.read_with(cx, |page, cx| assert_eq!(page.input.read(cx).value().as_str(), "field words"));
        // This menu has no Paste: the key does nothing, and the menu stays.
        right_click(cx.debug_bounds("words").unwrap().origin + gpui::point(px(60.), px(8.)), cx);
        send("terminal.paste", cx);
        assert!(open(cx));
        send("tab.new", cx);
        assert!(!open(cx), "any other command closes it");
    }

    #[gpui::test]
    fn a_right_press_takes_the_word_and_keeps_a_selection(cx: &mut gpui::TestAppContext) {
        let (_, cx) = page(cx);
        let words = cx.debug_bounds("words").unwrap();
        let at = words.origin + gpui::point(px(60.), px(8.));
        right_click(at, cx);
        pick("text-menu-Copy", cx);
        assert_eq!(copied(cx), "beta");
        right_click(at, cx);
        pick("text-menu-All", cx);
        right_click(at, cx);
        pick("text-menu-Copy", cx);
        assert_eq!(copied(cx).trim(), "alpha beta gamma", "a press on selected words keeps them");
        right_click(at, cx);
        pick("text-menu-Markdown", cx);
        assert_eq!(copied(cx), "alpha **beta** gamma");
        // Beside the words, the selection stays and the menu acts on it.
        right_click(words.origin + gpui::point(px(290.), px(8.)), cx);
        pick("text-menu-Copy", cx);
        assert_eq!(copied(cx).trim(), "alpha beta gamma");
        // Escape and a click outside both close it, and neither runs anything.
        right_click(at, cx);
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        cx.update(|window, _| assert!(!open_in(window.window_handle().window_id())));
    }
}
