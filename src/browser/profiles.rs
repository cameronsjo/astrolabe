//! FORK(browser-profiles): the person's named browser profiles. Each keeps its
//! own cookies and logins, so one site can be signed in to several accounts.
//!
//! A profile is `{ "id": <uuid>, "name": "Work" }` in `settings.json`'s
//! `browser.profiles`. The id names its WebKit store
//! (`WKWebsiteDataStore.dataStoreForIdentifier:`) and is what a browser
//! block's `profile` holds, so a rename moves nothing. "Personal" is not
//! listed: it is the person's default store, a block with no `profile`.
//!
//! A named profile is the person's in every other way: agents never drive it
//! (`Entry::agent_profile` stays false), and the control socket can't pick one.

#![cfg_attr(not(all(target_os = "macos", feature = "browser-pane")), allow(dead_code))]

use super::pages::{PageRef, Pages};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

/// What the default store is called wherever profiles have names.
pub const PERSONAL: &str = "Personal";
/// The longest profile name, in characters.
pub const NAME_MAX: usize = 24;
/// How long a switched page stays open for Undo.
pub const UNDO: std::time::Duration = std::time::Duration::from_secs(8);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Profile {
    /// The store's uuid, as `store_id` spells it.
    pub id: String,
    pub name: String,
}

/// `text` as a named profile's store id: a uuid, uppercase. None for anything
/// else, for the all-zero uuid (WebKit throws on it) and for the agent
/// profile's own store, so no block opens a person's page on that one.
pub fn store_id(text: &str) -> Option<String> {
    let groups: Vec<&str> = text.split('-').collect();
    let shaped = groups.iter().map(|g| g.len()).eq([8, 4, 4, 4, 12]) && groups.iter().all(|g| g.bytes().all(|b| b.is_ascii_hexdigit()));
    let id = text.to_ascii_uppercase();
    let zero = id.bytes().all(|b| matches!(b, b'0' | b'-'));
    (shaped && !zero && id != super::privacy::AGENT_STORE_UUID).then_some(id)
}

/// What `block_store` gives for a `profile` it can't read. No store has it.
pub const UNKNOWN: &str = "unknown";

/// The named profile a block's `profile` opens in; None: Personal, or the
/// agent profile. A value that is neither of those nor a store id (a name, a
/// mistyped id) is `UNKNOWN`: a store that forgets, never Personal's logins.
pub fn block_store(profile: Option<&str>) -> Option<String> {
    match profile {
        None | Some("" | "person" | "agent") => None,
        Some(other) => Some(store_id(other).unwrap_or_else(|| UNKNOWN.to_owned())),
    }
}

/// Whether a command's arguments hold a browser block in a named profile, at
/// any depth (`pane.split`'s props, a tree for `layout.set`): the control
/// socket can't open one that way either.
pub fn names_a_profile(args: &Value) -> bool {
    match args {
        Value::Array(items) => items.iter().any(names_a_profile),
        Value::Object(map) => {
            let block = map.get("mod").and_then(Value::as_str) == Some(super::block::BROWSER_MOD);
            let named = |page: &Value| block_store(page.get("profile").and_then(Value::as_str)).is_some();
            // FORK(browser-tabs): the pages behind the one on screen too.
            let props = map.get("props").filter(|_| block);
            let behind = |p: &Value| ["before", "after"].iter().any(|k| p.get(k).and_then(Value::as_array).is_some_and(|l| l.iter().any(named)));
            props.is_some_and(|p| named(p) || behind(p)) || map.values().any(names_a_profile)
        }
        _ => false,
    }
}

/// A name as shown: trimmed, without control or invisible format characters,
/// cut to `NAME_MAX`. None when nothing is left, and for the built-in names.
fn clean_name(name: &str) -> Option<String> {
    let kept: String = name.chars().filter(|c| !c.is_control() && !matches!(*c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')).collect();
    let name: String = kept.trim().chars().take(NAME_MAX).collect::<String>().trim_end().to_owned();
    let taken = [PERSONAL, "agent", "person"].iter().any(|b| b.eq_ignore_ascii_case(&name));
    (!name.is_empty() && !taken).then_some(name)
}

/// `browser.profiles`: each good entry, in order. A bad or repeated one is
/// left out and never costs the person their other browser settings.
pub fn read(value: &Value) -> Vec<Profile> {
    let mut out: Vec<Profile> = Vec::new();
    for entry in value.as_array().into_iter().flatten() {
        let field = |k: &str| entry.get(k).and_then(Value::as_str);
        let (Some(id), Some(name)) = (field("id").and_then(store_id), field("name").and_then(clean_name)) else { continue };
        if !out.iter().any(|p| p.id == id || p.name.to_lowercase() == name.to_lowercase()) {
            out.push(Profile { id, name });
        }
    }
    out
}

/// `read`, for `prefs::BrowserPrefs`.
pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Profile>, D::Error> {
    Value::deserialize(d).map(|v| read(&v))
}

/// The profile a command names, by id or by name: `Ok(None)` is Personal.
pub fn find<'a>(profiles: &'a [Profile], wanted: &str) -> Result<Option<&'a Profile>, String> {
    if wanted == "person" || wanted.eq_ignore_ascii_case(PERSONAL) {
        return Ok(None);
    }
    let id = store_id(wanted);
    profiles
        .iter()
        .find(|p| Some(&p.id) == id.as_ref() || p.name.to_lowercase() == wanted.to_lowercase())
        .map(Some)
        .ok_or_else(|| "no browser profile with that name: the profiles are in settings.json, browser.profiles".to_owned())
}

/// A profile's name for its id; None is Personal. An id no longer listed has
/// no name, but its page still never opens on another profile's store.
pub fn name_of<'a>(profiles: &'a [Profile], id: Option<&str>) -> &'a str {
    match id {
        None => PERSONAL,
        Some(id) => profiles.iter().find(|p| p.id == id).map_or("a removed profile", |p| p.name.as_str()),
    }
}

/// Puts `page` where `browser` is among a browser block's pages, leaving every
/// other field. Returns the page it replaced, for Undo. None: the block doesn't hold it.
pub fn swap_block(content: &mut crate::layout::Content, browser: &str, page: &PageRef) -> Option<PageRef> {
    let mut pages = Pages::read(content)?;
    let old = pages.replace(browser, page.clone())?;
    pages.write(content);
    Some(old)
}

/// The shared value mods draw the profile menu from: `{ on, list: [{ id, name }] }`.
/// `on`: this engine and macOS keep named profiles.
pub const SHARED_KEY: &str = "browser.profiles";

/// The shared value with each profile's site count (`webkit_profiles.rs`).
pub const DATA_KEY: &str = "browser.profile_data";
pub const NEEDS_WEBKIT: &str = "named browser profiles need the WebKit engine and macOS 14 or later";

/// Shares the list with mods; nothing happens when it is as last shared.
pub fn share(on: bool, profiles: &[Profile]) {
    let list: Vec<Value> = profiles.iter().map(|p| serde_json::json!({ "id": p.id, "name": p.name })).collect();
    crate::mods::set_shared(SHARED_KEY.to_owned(), serde_json::json!({ "on": on, "list": list }));
}

/// A new store id: a version 4 uuid. std seeds each `RandomState` from the OS.
fn new_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let random = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    let (a, b) = (random(), random());
    format!("{:08X}-{:04X}-4{:03X}-{:04X}-{:012X}", a >> 32, (a >> 16) & 0xffff, a & 0xfff, (b >> 48) & 0x3fff | 0x8000, b & 0xffff_ffff_ffff)
}

/// `settings.json`'s text with one more profile. Everything else in it stays,
/// entries this build can't read included.
fn with_added(text: &str, profile: &Profile) -> Result<String, String> {
    const BROKEN: &str = "settings.json has errors: fix it first";
    let mut raw: Value = if text.trim().is_empty() { serde_json::json!({}) } else { serde_json::from_str(text).map_err(|_| BROKEN)? };
    // With a bad value there every browser setting reads as its default, so a
    // profile added now wouldn't be listed.
    if raw.get("browser").is_some_and(|b| super::prefs::section(b).is_none()) {
        return Err("a setting under \"browser\" in settings.json has a value Astrolabe can't read: fix it first".to_owned());
    }
    if raw.pointer("/browser/profiles").is_some_and(|l| find(&read(l), &profile.name).is_ok()) {
        return Err("a profile with that name was just added: pick it from the menu".to_owned());
    }
    let browser = raw.as_object_mut().ok_or(BROKEN)?.entry("browser").or_insert_with(|| serde_json::json!({}));
    let list = browser.as_object_mut().ok_or(BROKEN)?.entry("profiles").or_insert_with(|| serde_json::json!([]));
    list.as_array_mut().ok_or(BROKEN)?.push(serde_json::json!({ "id": profile.id, "name": profile.name }));
    Ok(serde_json::to_string_pretty(&raw).map_err(|e| e.to_string())? + "\n")
}

/// The profile called `name`, added to `settings.json` when there is none yet.
/// `Ok(None)`: Personal.
pub fn find_or_add(name: &str) -> Result<Option<Profile>, String> {
    // A cut name could be another profile's, signed in to another account.
    if name.trim().chars().count() > NAME_MAX {
        return Err(format!("a profile's name is at most {NAME_MAX} characters"));
    }
    super::prefs::forget(); // the file as it is now
    let profiles = super::prefs::get().profiles;
    if let Ok(found) = find(&profiles, name.trim()) {
        return Ok(found.cloned());
    }
    let name = clean_name(name).ok_or("a profile needs a name, and \"agent\" is taken")?;
    // Without its invisible characters it may be one that is listed.
    if let Ok(found) = find(&profiles, &name) {
        return Ok(found.cloned());
    }
    let profile = Profile { id: new_id(), name };
    crate::settings::edit_browser(|text| with_added(text, &profile)).map_err(|e| format!("not saved to settings.json: {e}"))?;
    super::prefs::forget();
    Ok(Some(profile))
}

/// Changes `id`'s entries in `settings.json`'s text; `change` says whether an entry stays.
fn with_changed(text: &str, id: &str, mut change: impl FnMut(&mut Value) -> bool) -> Result<String, String> {
    let mut raw: Value = serde_json::from_str(text).map_err(|_| "settings.json has errors: fix it first")?;
    let list = raw.pointer_mut("/browser/profiles").and_then(Value::as_array_mut).ok_or("that profile is no longer in settings.json")?;
    list.retain_mut(|p| p.get("id").and_then(Value::as_str).and_then(store_id).as_deref() != Some(id) || change(p));
    Ok(serde_json::to_string_pretty(&raw).map_err(|e| e.to_string())? + "\n")
}

/// Gives the profile `id` another name. Its id, and so its sign-ins, stay.
pub fn rename(id: &str, name: &str) -> Result<(), String> {
    if name.trim().chars().count() > NAME_MAX {
        return Err(format!("a profile's name is at most {NAME_MAX} characters"));
    }
    let name = clean_name(name).ok_or("a profile needs a name of its own")?;
    super::prefs::forget();
    if named(&super::prefs::get().profiles, &name, id) {
        return Err(taken(&name));
    }
    save(|text| with_name(text, id, &name))
}

/// Whether a profile other than `but` is called `name`.
fn named(list: &[Profile], name: &str, but: &str) -> bool {
    list.iter().any(|p| p.id != but && p.name.to_lowercase() == name.to_lowercase())
}

fn taken(name: &str) -> String {
    format!("there is a profile called {name} already")
}

/// `text` with `id` called `name`, unless another profile there got the name
/// since the check: one of the two would not be listed.
fn with_name(text: &str, id: &str, name: &str) -> Result<String, String> {
    let raw: Value = serde_json::from_str(text).unwrap_or_default(); // `with_changed` says what is wrong with it
    if raw.pointer("/browser/profiles").is_some_and(|l| named(&read(l), name, id)) {
        return Err(taken(name));
    }
    with_changed(text, id, |p| {
        p["name"] = name.into();
        true
    })
}

/// Takes the profile `id` off the list.
pub fn remove(id: &str) -> Result<(), String> {
    save(|text| with_changed(text, id, |_| false))
}

fn save(change: impl Fn(&str) -> Result<String, String>) -> Result<(), String> {
    crate::settings::edit_browser(change).map_err(|e| format!("not saved to settings.json: {e}"))?;
    super::prefs::forget();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::block;
    use serde_json::json;

    const HOUSE: &str = "0F6B1C52-1111-4A6E-9A53-6D6A3C1E0A02";
    const WORK: &str = "0F6B1C52-1111-4A6E-9A53-6D6A3C1E0A01";
    const HOME: &str = "0F6B1C52-2222-4A6E-9A53-6D6A3C1E0A02";

    #[test]
    fn a_store_id_is_a_uuid_and_never_the_agents() {
        assert_eq!(store_id(&WORK.to_lowercase()).as_deref(), Some(WORK));
        for bad in ["", "person", "agent", "Work", "0F6B1C52", "0F6B1C52-1111-4A6E-9A53-6D6A3C1E0A0Z", "00000000-0000-0000-0000-000000000000", crate::browser::privacy::AGENT_STORE_UUID, &crate::browser::privacy::AGENT_STORE_UUID.to_lowercase()] {
            assert_eq!(store_id(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn a_profile_no_one_can_read_never_opens_on_personal() {
        for personal in [None, Some(""), Some("person"), Some("agent")] {
            assert_eq!(block_store(personal), None, "{personal:?}");
        }
        assert_eq!(block_store(Some(&WORK.to_lowercase())).as_deref(), Some(WORK));
        for odd in ["Work", "Agent", crate::browser::privacy::AGENT_STORE_UUID] {
            assert_eq!(block_store(Some(odd)).as_deref(), Some(UNKNOWN), "{odd}");
        }
    }

    #[test]
    fn a_command_that_brings_a_named_block_is_seen_at_any_depth() {
        let split = |profile: Value| json!({ "direction": "right", "mod": "browser-prototype", "props": { "browser": "b9", "url": "https://a.test/", "profile": profile } });
        assert!(names_a_profile(&split(json!(WORK))) && names_a_profile(&split(json!("Work"))));
        assert!(names_a_profile(&json!({ "layout": { "root": { "children": [{ "content": split(json!(WORK)) }] } } })));
        let mut behind = split(Value::Null);
        behind["props"]["after"] = json!([{ "browser": "b10", "url": "https://a.test/", "profile": WORK }]);
        assert!(names_a_profile(&behind));
        // Spelled as a list it isn't seen, so it is no page either.
        behind["props"]["after"] = json!([["b10", "https://a.test/", WORK]]);
        assert_eq!(Pages::read(&crate::layout::Content::Mod { name: block::BROWSER_MOD.into(), props: behind["props"].clone() }).unwrap().list().len(), 1);
        for fine in [split(json!("agent")), split(json!("person")), split(Value::Null), json!({ "mod": "my-mod", "props": { "profile": "Work" } }), json!({})] {
            assert!(!names_a_profile(&fine), "{fine}");
        }
    }

    #[test]
    fn bad_entries_are_left_out_and_the_rest_stay() {
        let list = read(&json!([
            { "id": WORK.to_lowercase(), "name": "  Work\n" },
            { "id": WORK, "name": "Same store" },
            { "id": HOME, "name": "WORK" },
            { "id": HOME, "name": "personal" },
            { "id": "nope", "name": "Nope" },
            7,
            { "id": HOME, "name": "A name that goes on for far too long" },
        ]));
        assert_eq!(list.iter().map(|p| (p.id.as_str(), p.name.as_str())).collect::<Vec<_>>(), [(WORK, "Work"), (HOME, "A name that goes on for")]);
        assert!(read(&json!("Work")).is_empty() && read(&Value::Null).is_empty());
    }

    #[test]
    fn a_command_names_a_profile_by_id_or_name() {
        let list = read(&json!([{ "id": WORK, "name": "Work" }]));
        assert_eq!(find(&list, "work").unwrap().unwrap().id, WORK);
        assert_eq!(find(&list, &WORK.to_lowercase()).unwrap().unwrap().name, "Work");
        assert_eq!(find(&list, "Personal").unwrap(), None);
        assert_eq!(find(&list, "person").unwrap(), None);
        // The agent profile and an unlisted store are never found.
        assert!(find(&list, "agent").is_err() && find(&list, HOME).is_err());
        assert_eq!(name_of(&list, None), "Personal");
        assert_eq!(name_of(&list, Some(WORK)), "Work");
        assert_eq!(name_of(&list, Some(HOME)), "a removed profile");
    }

    #[test]
    fn a_rename_and_a_delete_change_only_that_profile() {
        let text = json!({ "theme": "x", "browser": { "links": 1, "profiles": [{ "id": WORK.to_lowercase(), "name": "Work", "note": "mine" }, { "id": HOUSE, "name": "House" }, 7] } }).to_string();
        let parse = |t: Result<String, String>| -> Value { serde_json::from_str(&t.unwrap()).unwrap() };
        let renamed = parse(with_name(&text, WORK, "Job"));
        assert_eq!(renamed["browser"]["profiles"], json!([{ "id": WORK.to_lowercase(), "name": "Job", "note": "mine" }, { "id": HOUSE, "name": "House" }, 7]));
        assert!(with_name(&text, WORK, "house").is_err_and(|e| e.contains("already")) && with_name(&text, WORK, "WORK").is_ok());
        let gone = parse(with_changed(&text, WORK, |_| false));
        assert_eq!(gone, json!({ "theme": "x", "browser": { "links": 1, "profiles": [{ "id": HOUSE, "name": "House" }, 7] } }));
        assert!(with_changed("{}", WORK, |_| false).is_err() && with_changed("{", WORK, |_| false).is_err());
        assert!(rename(WORK, "personal").is_err() && rename(WORK, " ").is_err() && rename(WORK, "Client Alpha Production West").is_err());
    }

    #[test]
    fn a_new_profile_joins_the_list_and_the_rest_of_the_file_stays() {
        let profile = Profile { id: new_id(), name: "Travel".into() };
        assert_eq!(store_id(&profile.id).as_deref(), Some(profile.id.as_str()));
        assert_ne!(new_id(), new_id());
        let text = json!({ "theme": "x", "browser": { "links": { "other": "web" }, "profiles": [{ "id": WORK, "name": "Work" }, 7] } }).to_string();
        let after: Value = serde_json::from_str(&with_added(&text, &profile).unwrap()).unwrap();
        assert_eq!((after["theme"].as_str(), after["browser"]["links"]["other"].as_str()), (Some("x"), Some("web")));
        assert_eq!(after["browser"]["profiles"][1], 7);
        assert_eq!(read(&after["browser"]["profiles"]).iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Work", "Travel"]);
        assert!(with_added("", &profile).is_ok());
        let twice = with_added(&with_added(&text, &profile).unwrap(), &Profile { id: new_id(), name: "travel".into() });
        assert!(twice.is_err(), "a name another writer added first");
        assert!(find_or_add("Client Alpha Production West").unwrap_err().contains("24"), "never cut to another profile's name");
        assert_eq!(find_or_add(" personal "), Ok(None));
        for broken in ["{", "[]", r#"{ "browser": 1 }"#, r#"{ "browser": { "profiles": {} } }"#, r#"{ "browser": { "agent_access": "always" } }"#] {
            assert!(with_added(broken, &profile).is_err(), "{broken}");
        }
    }

    #[test]
    fn a_switch_changes_only_the_page_and_undo_puts_it_back() {
        let mut content = block::content("b1", "https://shop.test/orders?x=1", None);
        let crate::layout::Content::Mod { props, .. } = &mut content else { unreachable!() };
        props["before"] = json!([{ "browser": "b9", "url": "https://a.test/" }]);
        let before = content.clone();
        let old = swap_block(&mut content, "b1", &PageRef { browser: "b2".into(), url: "https://shop.test/orders?x=1".into(), profile: Some(WORK.into()) }).unwrap();
        let now = block::block(&content).unwrap();
        assert_eq!((now.browser.as_str(), now.profile.as_deref()), ("b2", Some(WORK)));
        let undone = swap_block(&mut content, "b2", &old).unwrap();
        assert_eq!(undone.browser, "b2");
        assert_eq!(content, before);
        // A page behind the one on screen switches where it is.
        let other = PageRef { browser: "b3".into(), url: "https://a.test/".into(), profile: Some(WORK.into()) };
        assert_eq!(swap_block(&mut content, "b9", &other).unwrap().browser, "b9");
        assert_eq!(block::block(&content).unwrap().browser, "b1");
        assert_eq!(Pages::read(&content).unwrap().list()[0], other);
        assert!(swap_block(&mut content, "b9", &other).is_none());
    }
}
