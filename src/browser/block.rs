//! FORK(browser): a browser block is a mod block named [`BROWSER_MOD`], in
//! memory as on disk: `{ "mod": "browser-prototype", "props": { "browser":
//! "b1", "url": "…", "profile"?: "agent" } }`. Upstream's `Content` enum and
//! its serde shape stay exactly upstream's (cameronsjo/herdr-app#18), and a
//! herdr-app without the browser shows that one pane as a mod that didn't
//! load and keeps it.
//!
//! The fork reads a browser block through [`block`] (or [`BrowserNode`]).
//! It is a real mod too (cameronsjo/herdr-app#4): the window starts the
//! shipped `defaults/mods/browser-prototype/` for it like any mod, which
//! draws the placeholder and places the page with `nativeView`
//! (`super::element`). Two places upstream treats a mod block as a mod
//! still check for a browser block first: the window's render arm (the
//! block's frame, agent header and page placement are the window's) and
//! the mods' `panes` list (a browser pane lists its page). Grep
//! `Content::Mod` in upstream files after a sync for new ones that draw or
//! list mods.
//!
//! `browser` is the app's id for the page (`b1`); `url` is where it was last,
//! so a block whose browser isn't open (a restart, another screen) opens
//! there again. `profile: "agent"`: a separate profile for test accounts;
//! only such a browser can be driven by an agent. A browser in a floating
//! block never opens: browsers open only from blocks in the tree.

use crate::layout::{Content, Kind, Node};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The mod name a browser block is saved under. A mod block by this name
/// whose props name a browser is a browser, not a mod. Not `browser`:
/// Herdr's own browser mod will likely take that name, and neither should
/// read the other's blocks.
pub const BROWSER_MOD: &str = "browser-prototype";

/// A browser block's fields: its mod block's props.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrowserBlock {
    pub browser: String,
    #[serde(default)]
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chrome: Option<String>,
}

/// Borrowed view of a browser block's fields for per-frame UI paths (zero `String` allocations
/// and no serde deserialization).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BrowserRef<'a> {
    pub browser: &'a str,
    pub url: &'a str,
    pub profile: Option<&'a str>,
    pub chrome: Option<&'a str>,
}

/// Zero-allocation variant of [`block`] for hot per-frame checks.
pub fn block_ref(content: &Content) -> Option<BrowserRef<'_>> {
    let Content::Mod { name, props } = content else { return None };
    if name != BROWSER_MOD {
        return None;
    }
    let obj = props.as_object()?;
    let browser = obj.get("browser")?.as_str().filter(|s| !s.is_empty())?;
    let url = match obj.get("url") {
        None | Some(Value::Null) => "",
        Some(v) => v.as_str()?,
    };
    let profile = match obj.get("profile") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str()?),
    };
    let chrome = match obj.get("chrome") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_str()?),
    };
    Some(BrowserRef { browser, url, profile, chrome })
}

/// FORK(browser-profiles): whether `node` holds a page of the named profile `id`,
/// on screen or behind it.
pub fn is_in_profile(node: &Node, id: &str) -> bool {
    let Kind::Block { content } = &node.kind else { return false };
    let is = |profile: Option<&str>| super::profiles::block_store(profile).is_some_and(|store| store == id);
    block_ref(content).is_some_and(|b| is(b.profile)) || super::pages::Pages::read(content).is_some_and(|p| p.list().iter().any(|p| is(p.profile.as_deref())))
}

/// The browser a block's content shows, if it is a browser block: a
/// [`BROWSER_MOD`] mod block whose props name a browser.
pub fn block(content: &Content) -> Option<BrowserBlock> {
    let Content::Mod { name, props } = content else { return None };
    of_mod(name, props)
}

/// [`block`] for a mod block's name and props.
pub fn of_mod(name: &str, props: &Value) -> Option<BrowserBlock> {
    // A props array would also deserialize (serde reads a struct from a
    // sequence): only an object is a browser block.
    if name != BROWSER_MOD || !props.is_object() {
        return None;
    }
    // `render_block` asks this of every mod block every frame: the name
    // check above comes first, and props are read in place, not cloned.
    BrowserBlock::deserialize(props).ok().filter(|b| !b.browser.is_empty())
}

/// The props a mod block's copy gets. A browser block's lose `url`: it
/// follows every navigation, so with it each new page would be a new mod
/// instance (the copy reloads and the page blinks), and the whole url
/// (sign-in codes, magic links) would reach mod JS, which sees the
/// address only through `panes()` and `browsers()`, as scheme and host
/// (`public_url`). The tab document keeps it. Every place
/// that builds a mod copy's instance (blocks, stack headers, floats) calls
/// this, so `visible` and `owned_mods` agree.
/// Every other block's props are unchanged. A block with several pages
/// (`super::pages`) gives its mod one lasting id (`pages::handle`), and the mod
/// reads which page shows from `panes()`; a page's `profile` stays out of the
/// props too, but for `"agent"`, whose block holds one page.
pub fn mod_props(name: &str, props: &Value) -> Value {
    match (of_mod(name, props), props) {
        (Some(_), Value::Object(o)) => {
            let mut seen: serde_json::Map<String, Value> =
                o.iter().filter(|(k, _)| !matches!(k.as_str(), "url" | "before" | "after" | "handle")).map(|(k, v)| (k.clone(), v.clone())).collect();
            // FORK(browser-tabs): showing or closing a page of the block keeps the copy.
            if let Some(handle) = super::pages::handle_of(props) {
                seen.insert("browser".into(), handle.into());
            }
            if o.get("profile").and_then(Value::as_str) != Some("agent") {
                seen.remove("profile");
            }
            Value::Object(seen)
        }
        _ => props.clone(),
    }
}

/// Whether a block's content is a browser block (not a mod to load).
pub fn is_browser(content: &Content) -> bool {
    block(content).is_some()
}

/// `chrome: "none"`; anything else (absent, `"full"`) keeps full browser chrome.
pub fn is_chromeless_requested(chrome: Option<&str>) -> bool {
    chrome == Some("none")
}

/// Why a `chrome: "none"` request with this `profile` is refused, or `None`
/// when it would be honored (CAM-2564). Two rules, in order:
///
/// 1. A person-profile page (`profile` absent or anything but `"agent"`)
///    always keeps its URL bar, for good.
/// 2. Chromeless panes are refused until a shipped surface needs them. No
///    shipped mod, layout or Rust caller asks for one; a surface that does
///    needs its own trust check here, beyond the URL's shape
///    ([`is_trusted_chromeless_url`]).
///
/// `browser.open` answers with this text; a saved or mod-written block
/// asking for it opens with full chrome ([`is_chromeless_honored`]).
pub fn chromeless_refusal(profile: Option<&str>) -> Option<&'static str> {
    if profile != Some("agent") {
        return Some("browser.open chrome \"none\" is not available for a person's browser: it always shows its URL bar");
    }
    Some("browser.open chrome \"none\" is not available: chromeless panes are refused until a shipped surface needs them")
}

/// Whether a block's `chrome` asks for chromeless AND [`chromeless_refusal`]
/// lets it through. Every place that reads a block's `chrome` (the registry,
/// the pane header, `panes`) asks this, so a refused block loads with full
/// chrome instead of failing its layout.
pub fn is_chromeless_honored(chrome: Option<&str>, profile: Option<&str>) -> bool {
    is_chromeless_requested(chrome) && chromeless_refusal(profile).is_none()
}

/// Whether `url` is a trusted loopback Astrolabe surface eligible for chromeless
/// mode (`chrome: "none"`): strictly `http://127.0.0.1:<port>/session/*` or
/// `http://127.0.0.1:<port>/doc/*`.
///
/// Any external host, non-`http` scheme, missing/invalid port, userinfo (`@`),
/// path traversal (`..`, `.`, `\`, encoded `%2e`/`%2f`/`%5c`), or other path
/// returns `false` so arbitrary URLs can NEVER strip the browser toolbar or
/// agent/test-profile banner.
pub fn is_trusted_chromeless_url(url: &str) -> bool {
    if url.is_empty() || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    if !scheme.eq_ignore_ascii_case("http") {
        return false;
    }
    let Some((authority, tail)) = rest.split_once('/') else { return false };
    if authority.contains('@') || authority.contains('?') || authority.contains('#') || authority.contains('\\') {
        return false;
    }
    let Some(port_str) = authority.strip_prefix("127.0.0.1:") else { return false };
    if port_str.is_empty() || port_str.starts_with('0') || !port_str.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    if port_str.parse::<u16>().ok().filter(|&p| p > 0).is_none() {
        return false;
    }
    let path_without_fragment = tail.split('#').next().unwrap_or_default();
    let path_without_query = path_without_fragment.split('?').next().unwrap_or_default();
    let path = format!("/{path_without_query}");
    if !(path.starts_with("/session/") || path.starts_with("/doc/")) {
        return false;
    }
    if path.contains('\\') {
        return false;
    }
    if path.split('/').any(|seg| seg == "." || seg == "..") {
        return false;
    }
    let lower = path.to_ascii_lowercase();
    if lower.contains("%2e") || lower.contains("%2f") || lower.contains("%5c") {
        return false;
    }
    true
}

/// A browser block's content.
#[cfg(test)]
pub fn content(browser: &str, url: &str, profile: Option<&str>) -> Content {
    content_with_chrome(browser, url, profile, None)
}

/// A browser block's content with an optional `chrome` mode (`"none"`).
pub fn content_with_chrome(browser: &str, url: &str, profile: Option<&str>, chrome: Option<&str>) -> Content {
    let b = BrowserBlock {
        browser: browser.to_owned(),
        url: url.to_owned(),
        profile: profile.map(str::to_owned),
        chrome: chrome.map(str::to_owned),
    };
    // A struct of strings always converts.
    Content::Mod { name: BROWSER_MOD.to_owned(), props: serde_json::to_value(b).unwrap_or_default() }
}

/// Points a browser block at a new url (what it reopens at). False if
/// `content` is no browser block.
pub fn set_url(content: &mut Content, url: &str) -> bool {
    let Content::Mod { name, props } = content else { return false };
    if of_mod(name, props).is_none() {
        return false;
    }
    props["url"] = Value::String(url.to_owned());
    true
}

/// The copy of a tab's tree mirrored to herdr-core (`doc.set`, Linear
/// CAM-2530): each browser block's url, in the tree and its floats, cut to
/// scheme, host and path (`super::mirror_url`), so the core holds no query
/// or fragment and a restore reopens the page's path. Only the mirrored
/// copy: the live tree keeps the whole url. Every other block is untouched.
pub fn mirror_urls(node: &mut Node) {
    if let Kind::Block { content } = &mut node.kind {
        mirror_url_of(content);
    }
    for float in &mut node.floating {
        mirror_url_of(&mut float.content);
    }
    if let Some(children) = node.children_mut() {
        children.iter_mut().for_each(mirror_urls);
    }
}

fn mirror_url_of(content: &mut Content) {
    let Some(b) = block_ref(content) else { return };
    let url = super::mirror_url(b.url);
    if url != b.url {
        set_url(content, &url);
    }
    if matches!(content, Content::Mod { props, .. } if super::pages::has_more(props))
        && let Some(mut pages) = super::pages::Pages::read(content)
    {
        pages.map_urls(super::mirror_url);
        pages.write(content);
    }
}

/// Reading a node's browser.
pub trait BrowserNode {
    /// The browser a block shows (its id), if it is a browser block.
    fn browser(&self) -> Option<&str>;
}

impl BrowserNode for Node {
    fn browser(&self) -> Option<&str> {
        let Content::Mod { name, props } = self.content()? else { return None };
        of_mod(name, props)?;
        props.get("browser").and_then(Value::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_blocks_round_trip_as_mod_panes() {
        let json = r#"{ "id": "p1", "type": "block", "content": { "mod": "browser-prototype", "props": { "browser": "b1", "url": "https://example.com/" } } }"#;
        let n: Node = serde_json::from_str(json).unwrap();
        let b = block(n.content().unwrap()).unwrap();
        assert_eq!(b, BrowserBlock { browser: "b1".into(), url: "https://example.com/".into(), profile: None, chrome: None });
        assert!(n.is_pane());
        assert_eq!(n.browser(), Some("b1"));
        let back: Node = serde_json::from_str(&serde_json::to_string(&n).unwrap()).unwrap();
        assert_eq!(back, n);
        // Props the window adds (`float_mod`'s `float`, `overlay_layout`'s
        // `overlay`) don't stop it being a browser.
        for extra in ["float", "overlay"] {
            let props = serde_json::json!({ "browser": "b1", "url": "https://example.com/", (extra): "x" });
            assert_eq!(of_mod(BROWSER_MOD, &props).map(|b| b.browser), Some("b1".into()), "{extra}");
        }
        // A block saved without a url still reads (it opens on a blank page).
        let bare: Node = serde_json::from_str(r#"{ "id": "p2", "type": "block", "content": { "mod": "browser-prototype", "props": { "browser": "b2" } } }"#).unwrap();
        assert_eq!(block(bare.content().unwrap()).map(|b| b.url), Some(String::new()));
        // The other kinds are no browsers.
        let t: Node = serde_json::from_str(r#"{ "id": "t", "type": "block", "content": { "terminal": "x" } }"#).unwrap();
        assert_eq!(t.terminal(), Some("x"));
        assert_eq!(t.browser(), None);
    }

    #[test]
    fn browser_blocks_are_saved_under_a_name_herdr_s_own_browser_mod_wont_use() {
        let n = Node::block("p1", content("b1", "https://example.com/", Some("agent")));
        let saved = serde_json::to_value(&n).unwrap();
        // The shape a herdr-app without the browser reads as one mod pane.
        assert_eq!(
            saved["content"],
            serde_json::json!({ "mod": "browser-prototype", "props": { "browser": "b1", "url": "https://example.com/", "profile": "agent" } })
        );
        assert_eq!(serde_json::from_value::<Node>(saved).unwrap(), n);
        // A `browser` mod block, however its props look, is a mod: a
        // future official browser mod's blocks are never taken over.
        for props in [serde_json::json!(null), serde_json::json!({ "browser": "b1", "url": "https://example.com/" })] {
            let c: Content = serde_json::from_value(serde_json::json!({ "mod": "browser", "props": props })).unwrap();
            assert!(!is_browser(&c), "{props}");
        }
        // A prototype block that names no browser is a mod by that name, and
        // so is one whose props aren't an object.
        for props in [serde_json::json!({ "browser": "" }), serde_json::json!(["b1", "https://example.com/"])] {
            let c: Content = serde_json::from_value(serde_json::json!({ "mod": "browser-prototype", "props": props })).unwrap();
            assert!(!is_browser(&c), "{props}");
            let n = Node::block("p", c.clone());
            assert_eq!(n.browser(), None);
            let mut c = c;
            assert!(!set_url(&mut c, "https://b.test/"));
        }
    }

    #[test]
    fn a_browser_blocks_mod_never_sees_its_url_so_navigating_keeps_the_copy() {
        let mut page = content("b1", "https://example.test/cb?code=42", Some("agent"));
        let Content::Mod { name, props } = &page else { unreachable!() };
        let seen = mod_props(name, props);
        assert_eq!(seen, serde_json::json!({ "browser": "b1", "profile": "agent" }));
        assert!(set_url(&mut page, "https://example.test/next"));
        let Content::Mod { name, props } = &page else { unreachable!() };
        assert_eq!(mod_props(name, props), seen, "a navigation must not make a new mod instance");
        // Any other mod block keeps every prop, url included.
        let other = serde_json::json!({ "url": "https://example.test/?q=1", "x": 1 });
        assert_eq!(mod_props("files", &other), other);
        assert_eq!(mod_props(BROWSER_MOD, &serde_json::json!([1])), serde_json::json!([1]));
    }

    #[test]
    fn the_mirrored_tree_drops_query_and_fragment_from_browser_urls_only() {
        use crate::layout::Axis;
        let secret = "https://a.test/cb?code=MADEUPSECRET#access_token=MADEUPTOKEN";
        let other = serde_json::json!({ "url": secret });
        let mut root = Node::container("r", Axis::Row, vec![
            Node::block("p1", content("b1", secret, Some("agent"))),
            Node::block("p2", Content::Mod { name: "notes".into(), props: other.clone() }),
            Node::block("p3", Content::Terminal { terminal: "t1".into() }),
            Node::container("s", Axis::Column, vec![Node::block("p4", content("b2", "https://b.test/x?y=1", None))]),
        ]);
        root.floating = serde_json::from_value(serde_json::json!([
            { "id": "f", "content": { "mod": "browser-prototype", "props": { "browser": "b3", "url": "https://c.test/#t" } } },
            { "id": "g", "content": { "mod": "team" } }
        ])).unwrap();
        // A bare block (no url) keeps its shape.
        let bare: Node = serde_json::from_str(r#"{ "id": "p5", "type": "block", "content": { "mod": "browser-prototype", "props": { "browser": "b4" } } }"#).unwrap();
        root.children_mut().unwrap().push(bare.clone());
        let live = root.clone();
        let mut mirrored = root;
        mirror_urls(&mut mirrored);
        let url = |n: &Node, id: &str| block(n.find(id).unwrap().content().unwrap()).map(|b| b.url);
        assert_eq!(url(&mirrored, "p1"), Some("https://a.test/cb".into()));
        assert_eq!(url(&mirrored, "p4"), Some("https://b.test/x".into()));
        assert_eq!(block(&mirrored.floating[0].content).map(|b| b.url), Some("https://c.test/".into()));
        // Both tokens remain only in the notes mod's own props.
        assert_eq!(serde_json::to_string(&mirrored).unwrap().matches("MADEUP").count(), 2);
        // Non-browser blocks, the profile and a bare block are untouched.
        assert_eq!(mirrored.find("p2").unwrap(), live.find("p2").unwrap());
        assert_eq!(mirrored.find("p3").unwrap(), live.find("p3").unwrap());
        assert_eq!(mirrored.find("p5").unwrap(), &bare);
        assert_eq!(mirrored.floating[1], live.floating[1]);
        assert_eq!(block(mirrored.find("p1").unwrap().content().unwrap()).and_then(|b| b.profile), Some("agent".into()));
        // A restore reads the same record: the block opens at the path.
        assert_eq!(url(&live, "p1"), Some(secret.into()), "the live tree is a separate copy");
        let restored: Node = serde_json::from_value(serde_json::to_value(&mirrored).unwrap()).unwrap();
        assert_eq!(url(&restored, "p1"), Some("https://a.test/cb".into()));
        // Mirroring again changes nothing (the sync compares projections).
        let mut again = mirrored.clone();
        mirror_urls(&mut again);
        assert_eq!(again, mirrored);
    }

    #[test]
    fn set_url_moves_only_a_browser_block() {
        let mut c = content("b1", "https://a.test/", None);
        assert!(set_url(&mut c, "https://b.test/"));
        assert_eq!(block(&c).map(|b| b.url), Some("https://b.test/".into()));
        let mut m = Content::Mod { name: "notes".into(), props: serde_json::json!({ "url": "x" }) };
        assert!(!set_url(&mut m, "https://b.test/"));
        assert_eq!(m, Content::Mod { name: "notes".into(), props: serde_json::json!({ "url": "x" }) });
    }

    #[test]
    fn a_browser_in_a_floating_block_never_fails_the_layout() {
        let json = r#"{ "id": "root", "type": "block", "content": {"agent": "focused"},
          "floating": [ { "id": "f", "content": { "mod": "browser-prototype", "props": { "browser": "b1" } } },
                        { "id": "g", "content": { "mod": "team" } } ] }"#;
        let n: Node = serde_json::from_str(json).unwrap();
        assert_eq!(n.floating.len(), 2);
        // Browsers open only from blocks in the tree, which never includes floats.
        assert!(n.walk().iter().all(|x| x.browser().is_none()));
    }

    #[test]
    fn chromeless_url_allowlist_permits_only_trusted_loopback_astrolabe_paths() {
        for ok in [
            "http://127.0.0.1:48110/session/pi-live",
            "http://127.0.0.1:48110/doc/readme.md",
            "http://127.0.0.1:1/session/a/b?k=v#top",
            "HTTP://127.0.0.1:65535/doc/notes/plan.md?view=edit",
            "http://127.0.0.1:48110/session/",
            "http://127.0.0.1:48110/doc/",
        ] {
            assert!(is_trusted_chromeless_url(ok), "expected trusted loopback URL to be allowed: {ok}");
        }
        for bad in [
            "",
            "about:blank",
            "https://example.com/",
            "https://example.com/session/pi-live",
            "http://example.com:48110/session/pi-live",
            "https://127.0.0.1:48110/session/pi-live",
            "http://localhost:48110/session/pi-live",
            "http://[::1]:48110/session/pi-live",
            "http://127.0.0.1/session/pi-live",
            "http://127.0.0.1:0/session/pi-live",
            "http://127.0.0.1:048110/session/pi-live",
            "http://127.0.0.1:65536/session/pi-live",
            "http://127.0.0.1:48110@evil.com/session/pi-live",
            "http://user@127.0.0.1:48110/session/pi-live",
            "http://127.0.0.1:48110/",
            "http://127.0.0.1:48110/other",
            "http://127.0.0.1:48110/session",
            "http://127.0.0.1:48110/doc",
            "http://127.0.0.1:48110/session-evil/foo",
            "http://127.0.0.1:48110/doc2/foo",
            "http://127.0.0.1:48110/session/../admin",
            "http://127.0.0.1:48110/doc/./secret",
            "http://127.0.0.1:48110/session/%2e%2e/admin",
            "http://127.0.0.1:48110/doc/%2E%2E/admin",
            "http://127.0.0.1:48110/session/a%2fb",
            "http://127.0.0.1:48110/session/a\\b",
            "http://127.0.0.1:48110/session/a%5cb",
            " http://127.0.0.1:48110/session/pi-live",
            "http://127.0.0.1:48110/session/pi live",
            "file:///session/pi-live",
            "javascript:alert(1)",
        ] {
            assert!(!is_trusted_chromeless_url(bad), "expected untrusted URL to be rejected: {bad}");
        }
    }

    /// CAM-2564: no profile and no URL makes a chromeless pane today, and a
    /// person-profile one is refused by its own rule, ahead of the blanket
    /// one, so lifting the blanket refusal later keeps it.
    #[test]
    fn chromeless_is_refused_for_every_profile_and_first_for_the_person() {
        let person = chromeless_refusal(None).expect("person profile refused");
        assert!(person.contains("person's browser"), "{person}");
        assert_eq!(chromeless_refusal(Some("person")), Some(person));
        assert_eq!(chromeless_refusal(Some("Agent")), Some(person), "only the exact agent profile reaches the next rule");
        let agent = chromeless_refusal(Some("agent")).expect("agent profile refused until a shipped surface needs it");
        assert_ne!(agent, person);
        for profile in [None, Some("person"), Some("agent")] {
            assert!(!is_chromeless_honored(Some("none"), profile), "{profile:?}");
            assert!(!is_chromeless_honored(Some("full"), profile));
            assert!(!is_chromeless_honored(None, profile));
        }
    }

    #[test]
    fn chromeless_block_round_trips_and_omits_default_chrome() {
        let chromeless = Node::block("p1", content_with_chrome("b1", "http://127.0.0.1:48110/session/pi-live", Some("agent"), Some("none")));
        let saved = serde_json::to_value(&chromeless).unwrap();
        assert_eq!(
            saved["content"],
            serde_json::json!({
                "mod": "browser-prototype",
                "props": {
                    "browser": "b1",
                    "url": "http://127.0.0.1:48110/session/pi-live",
                    "profile": "agent",
                    "chrome": "none"
                }
            })
        );
        assert_eq!(serde_json::from_value::<Node>(saved).unwrap(), chromeless);

        let full = Node::block("p2", content("b2", "https://example.com/", None));
        let saved_full = serde_json::to_value(&full).unwrap();
        assert!(saved_full["content"]["props"].get("chrome").is_none());
    }
}
