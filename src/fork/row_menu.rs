//! FORK(text-menu): a pane's own rows in the app's right-click menu. A mod's `rowkeys.js`
//! runs `pane.menu` with the items as data, and hears which was picked; the menu itself
//! is `text_menu`'s, so rows and text get the same one.
//!
//! `rowSpot(copy)` (from `herdr-native`) draws nothing. It says where the row with the
//! keyboard is, so a menu opened by a key opens on it.

use std::{cell::RefCell, collections::HashMap, sync::Arc};

use gpui::{AnyElement, Bounds, ParentElement as _, Pixels, Styled as _, canvas, div};
use herdr_shell::{
    ArgumentDescriptor, ArgumentSchema, ComponentArgument, ComponentDescriptor, ComponentMaterializer, ComponentPayload, ComponentRegistry,
    ConstructorDescriptor, MaterializeRequest, RegistryError,
};
use serde_json::Value;

use super::text_menu::{Entry, Item};

pub const COMPONENT: &str = "RowSpot";

/// More items than any menu needs; a longer list is cut.
const MOST: usize = 24;

thread_local! {
    /// Where each copy last drew its row. A mod's paint is reused between its renders, so
    /// this is kept, not cleared each frame.
    static SPOTS: RefCell<HashMap<u64, Bounds<Pixels>>> = RefCell::default();
}

pub fn spot(copy: u64) -> Option<Bounds<Pixels>> {
    SPOTS.with_borrow(|spots| spots.get(&copy).copied())
}

/// Copies that are gone leave no spot behind.
pub fn keep_spots(live: impl Fn(u64) -> bool) {
    SPOTS.with_borrow_mut(|spots| spots.retain(|copy, _| live(*copy)));
}

/// The menu's entries for `items`: `{ label, key?, off?, ends? }`, or null for a line.
/// `pick` gets the place in `items` of the one chosen.
pub fn entries(items: &Value, pick: impl Fn(usize) + Clone + 'static) -> Vec<Entry> {
    let items = items.as_array().map(Vec::as_slice).unwrap_or_default();
    items
        .iter()
        .take(MOST)
        .enumerate()
        .filter_map(|(ix, item)| {
            if item.is_null() {
                return Some(Entry::Line);
            }
            // A row's own words can be in a label: one line, nothing hidden, cut to what a menu holds.
            let label: String = item.get("label")?.as_str()?.chars().filter(|c| !super::astrolabe_card::hidden(*c)).take(60).collect();
            let on = |key: &str| item.get(key).and_then(Value::as_bool).unwrap_or(false);
            let pick = pick.clone();
            let entry = Item::new(label, move |_, _| pick(ix)).enabled(!on("off")).ends(on("ends"));
            Some(match item.get("key").and_then(Value::as_str) {
                Some("open") => entry.keys("enter", "enter"),
                Some("copy") => entry.keys("cmd-c", "ctrl-c"),
                Some("long") => entry.keys("alt-cmd-c", "ctrl-alt-c"),
                _ => entry,
            }.into())
        })
        .collect()
}

pub fn register(registry: &mut ComponentRegistry) -> Result<(), RegistryError> {
    registry.register(
        ComponentDescriptor::new(COMPONENT, Arc::new(Materializer))
            .with_constructors(vec![ConstructorDescriptor::new("rowSpot", vec![ArgumentDescriptor::new("copy", ArgumentSchema::String)], payload)])
            .with_methods(Vec::new())
            .with_documentation(
                "Where the row with the keyboard is: `rowSpot(String(copyId()))`, laid over that row (`.absolute().inset_0()`). \
                 It draws nothing. `pane.menu` with `row: true` opens there.",
            ),
    )?;
    Ok(())
}

struct Row(u64);

fn payload(args: &[ComponentArgument]) -> Result<ComponentPayload, String> {
    match args {
        [ComponentArgument::String(copy)] => copy.parse().map(|copy| ComponentPayload::new(Row(copy))).map_err(|_| "rowSpot(copy): copy is String(copyId())".into()),
        _ => Err("rowSpot(copy): copy is String(copyId())".into()),
    }
}

struct Materializer;

impl ComponentMaterializer for Materializer {
    fn materialize(&self, request: MaterializeRequest<'_>) -> anyhow::Result<AnyElement> {
        let copy = request.payload().downcast_ref::<Row>().map(|row| row.0).ok_or_else(|| anyhow::anyhow!("rowSpot: no copy"))?;
        let note = move |bounds: Bounds<Pixels>, window: &mut gpui::Window, _: &mut gpui::App| {
            // What a scrolled list cuts off isn't where the row can be seen.
            let seen = bounds.intersect(&window.content_mask().bounds);
            SPOTS.with_borrow_mut(|spots| spots.insert(copy, seen));
        };
        request.finish(div().child(canvas(note, |_, _, _, _| {}).size_full()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, rc::Rc};

    #[test]
    fn a_mods_items_become_the_menus() {
        let picked = Rc::new(Cell::new(None));
        let pick = { let picked = picked.clone(); move |ix| picked.set(Some(ix)) };
        let items = serde_json::json!([
            { "label": "Open", "key": "open" }, null, { "label": "Copy\npath", "key": "copy", "off": true }, { "nothing": 1 }, { "label": "Close", "ends": true }
        ]);
        let got = entries(&items, pick);
        let said: Vec<_> = got.iter().map(|e| match e { Entry::Item(i) => (i.label.to_string(), i.enabled, i.ends), Entry::Line => ("-".into(), true, false), Entry::Note(_) => unreachable!() }).collect();
        assert_eq!(said, [("Open".into(), true, false), ("-".into(), true, false), ("Copypath".into(), false, false), ("Close".into(), true, true)]);
        assert!(entries(&serde_json::json!("no"), |_| {}).is_empty());
        assert_eq!(entries(&Value::Array(vec![items[0].clone(); 40]), |_| {}).len(), MOST);
        assert_eq!(picked.get(), None);
    }

    #[test]
    fn a_spot_names_its_copy() {
        assert!(payload(&[ComponentArgument::String("7".into())]).is_ok());
        assert!(payload(&[ComponentArgument::String("b1".into())]).is_err());
        assert!(payload(&[]).is_err());
    }
}
