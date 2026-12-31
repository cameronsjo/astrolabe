//! FORK(scenes): the pure part of `scene.*` (docs/fork/scenes.md). A scene is
//! a saved arrangement of one tab's panes: the agent on the left, and what is
//! beside it. Showing one never closes or parks anything. Panes the scene
//! doesn't use stay in the tab's tree as `hidden` children of its root, so
//! their terminals, pages and mods keep running (upstream draws no hidden node
//! and keeps its copy). `src/window/fork_scenes.rs` runs the commands.

use crate::browser::block::block_ref;
use crate::layout::{Axis, Content, Kind, Node, Size};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// How many scenes a project keeps: one for each number key.
pub const MOST: usize = 9;

/// The shared value the scenes are kept under: project key → its scenes.
pub const STORE: &str = "astrolabe.scenes";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scene {
    pub name: String,
    pub view: Part,
}

/// One piece of a scene: a pane, or a row or column of pieces.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    /// Its share of the row or column it is in.
    #[serde(default = "one")]
    pub weight: f32,
    /// The pane it was saved from: that one is taken first while it exists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pane: Option<String>,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Row(Vec<Part>),
    Column(Vec<Part>),
    /// The pane that stays put: the tab's agent, else its first terminal.
    Agent,
    /// Any other terminal.
    Terminal,
    /// A web page. `url` is where a new one opens: scheme and host only.
    Web { url: String },
    Mod { name: String, props: Value },
}

fn one() -> f32 {
    1.0
}

impl Part {
    pub fn new(what: What) -> Part {
        Part { weight: 1.0, pane: None, what }
    }

    fn parts(&self) -> &[Part] {
        match &self.what {
            What::Row(c) | What::Column(c) => c,
            _ => &[],
        }
    }

    /// Its panes, in reading order.
    pub fn leaves(&self) -> Vec<&Part> {
        match &self.what {
            What::Row(c) | What::Column(c) => c.iter().flat_map(Part::leaves).collect(),
            _ => vec![self],
        }
    }
}

/// What a project starts with: the agent beside a terminal, its changes, or a document.
pub fn starters(web: bool) -> Vec<Scene> {
    let pane = |name: &str| Part::new(What::Mod { name: name.into(), props: json!({}) });
    let review = if web {
        Part::new(What::Column(vec![pane("astrolabe-diff"), Part::new(What::Web { url: "about:blank".into() })]))
    } else {
        pane("astrolabe-diff")
    };
    [("Build", Part::new(What::Terminal)), ("Review", review), ("Write", pane("astrolabe-doc"))]
        .into_iter()
        .map(|(name, beside)| Scene { name: name.into(), view: Part::new(What::Row(vec![Part::new(What::Agent), beside])) })
        .collect()
}

/// Whose scenes a space uses: its machine and folder, so a space made again for the same
/// project has them. A space with no folder keeps its own.
pub fn project(machine: Option<&str>, folder: &str, space: &str) -> String {
    let place = folder.trim_end_matches('/');
    format!("{}:{}", machine.unwrap_or_default(), if place.is_empty() { space } else { place })
}

/// The panes on screen (a zoomed tab's too: the zoom is only for now).
pub fn on_screen(root: &Node) -> Vec<&Node> {
    root.visible_blocks().into_iter().filter(|n| n.is_pane()).collect()
}

fn ids(nodes: &[&Node]) -> Vec<String> {
    nodes.iter().map(|n| n.id.clone()).collect()
}

/// The panes the keyboard may go to when one closes: the ones on screen, else any.
pub fn after_close(root: &Node) -> Vec<String> {
    let shown = ids(&on_screen(root));
    if shown.is_empty() { ids(&root.panes()) } else { shown }
}

/// Whether a pane is in the tab and off screen.
pub fn is_off(root: &Node, pane: &str) -> bool {
    root.find(pane).is_some_and(Node::is_pane) && !on_screen(root).iter().any(|n| n.id == pane)
}

/// Brings a pane that is off screen back, at the right end. True when it was.
pub fn bring_back(root: &mut Node, pane: &str) -> bool {
    if !is_off(root, pane) {
        return false;
    }
    let Some(n) = root.find_mut(pane) else { return false };
    n.hidden = false;
    n.size = Some(Size::Weight { weight: 1.0 });
    !is_off(root, pane)
}

/// Puts panes that are off screen directly under the root (a tab that joined another brings its
/// own along), so what is on screen never holds an empty row for them.
pub fn lift(root: &mut Node) {
    let direct: Vec<String> = root.children().iter().map(|n| n.id.clone()).collect();
    let deep: Vec<String> = root.panes().into_iter().filter(|n| n.hidden && !direct.contains(&n.id)).map(|n| n.id.clone()).collect();
    for id in deep {
        if let Some(n) = root.remove(&id)
            && let Some(c) = root.children_mut()
        {
            c.push(n);
        }
    }
}

fn what_of(n: &Node, kept: &str) -> What {
    if n.id == kept {
        return What::Agent;
    }
    match n.content() {
        Some(c) if block_ref(c).is_some() => What::Web { url: block_ref(c).map(|b| crate::browser::public_url(b.url)).unwrap_or_default() },
        Some(Content::Mod { name, props }) => What::Mod { name: name.clone(), props: without_place(props) },
        _ => What::Terminal,
    }
}

/// A pane mod's props less what ties it to one tab: a new pane gets its own.
fn without_place(props: &Value) -> Value {
    let mut props = props.clone();
    if let Some(p) = props.as_object_mut() {
        for k in ["agent", "folder", "on", "overlay"] {
            p.remove(k);
        }
    }
    props
}

/// The arrangement on screen, as a scene. `kept` is the pane that stays put.
pub fn capture(root: &Node, kept: &str) -> Part {
    fn part(n: &Node, kept: &str) -> Option<Part> {
        if n.hidden {
            return None;
        }
        let weight = match n.size {
            Some(Size::Weight { weight }) if weight > 0.0 => weight,
            _ => 1.0,
        };
        let inside = |c: &[Node]| c.iter().filter_map(|n| part(n, kept)).collect::<Vec<_>>();
        let mut parts: Vec<Part> = match &n.kind {
            Kind::Stack { .. } => n.active_child().and_then(|c| part(c, kept)).into_iter().collect(),
            Kind::Row { children } | Kind::Column { children } => inside(children),
            Kind::Block { .. } => return n.is_pane().then(|| Part { weight, pane: Some(n.id.clone()), what: what_of(n, kept) }),
        };
        match parts.len() {
            0 => None,
            1 => Some(Part { weight, ..parts.remove(0) }),
            _ => Some(Part { weight, pane: None, what: if matches!(n.kind, Kind::Column { .. }) { What::Column(parts) } else { What::Row(parts) } }),
        }
    }
    let view = part(root, kept).unwrap_or_else(|| Part::new(What::Agent));
    Part { weight: 1.0, ..view }
}

/// Whether two arrangements hold the same kinds of panes the same way, sizes and pane ids aside.
pub fn same_shape(a: &Part, b: &Part) -> bool {
    match (&a.what, &b.what) {
        (What::Row(x), What::Row(y)) | (What::Column(x), What::Column(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same_shape(a, b)),
        (What::Web { .. }, What::Web { .. }) => true,
        (What::Mod { name: a, .. }, What::Mod { name: b, .. }) => a == b,
        (a, b) => std::mem::discriminant(a) == std::mem::discriminant(b),
    }
}

/// The tab's pane for each of the scene's (`leaves` order); None where the tab has none.
/// The very pane a piece was saved from comes first, then one of its kind, on screen before off.
pub fn find_panes(root: &Node, kept: &str, view: &Part) -> Vec<Option<String>> {
    let shown = ids(&on_screen(root));
    let mut panes = root.panes();
    panes.sort_by_key(|n| !shown.contains(&n.id));
    let leaves = view.leaves();
    let fits = |leaf: &Part, n: &Node| match (&leaf.what, what_of(n, kept)) {
        (What::Mod { name, .. }, What::Mod { name: has, .. }) => *name == has,
        // An agent's test page is that agent's, not a page of the person's.
        (What::Web { .. }, What::Web { .. }) => n.content().and_then(block_ref).is_some_and(|b| b.profile != Some("agent")) || leaf.pane.as_deref() == Some(n.id.as_str()),
        (a, b) => std::mem::discriminant(a) == std::mem::discriminant(&b),
    };
    let mut out: Vec<Option<String>> = vec![None; leaves.len()];
    for exact in [true, false] {
        for (i, leaf) in leaves.iter().enumerate() {
            if out[i].is_some() {
                continue;
            }
            let found = panes.iter().find(|n| {
                !out.iter().flatten().any(|taken| *taken == n.id) && fits(leaf, n) && (!exact || leaf.pane.as_deref() == Some(n.id.as_str()))
            });
            out[i] = found.map(|n| n.id.clone());
        }
    }
    out
}

/// The share of the tab's width the kept pane has now, when it is a column of its own beside others.
fn share(root: &Node, kept: &str) -> Option<f32> {
    let Kind::Row { children } = &root.kind else { return None };
    let weight = |n: &Node| match n.size {
        Some(Size::Weight { weight }) => weight,
        _ => 1.0,
    };
    let shown: Vec<&Node> = children.iter().filter(|n| !n.visible_blocks().is_empty()).collect();
    let all: f32 = shown.iter().map(|n| weight(n)).sum();
    let mine = shown.iter().find(|n| n.id == kept).map(|n| weight(n))?;
    (shown.len() > 1 && mine > 0.0 && mine < all).then(|| mine / all)
}

/// `root` showing `view`: `panes` are the panes it uses (`find_panes`), `made` new ones for
/// pieces that had none (by place in `leaves`). Every other pane goes off screen, at the end of
/// the root. A piece with no pane is left out. The kept pane keeps the width it has.
pub fn arrange(root: &Node, kept: &str, view: &Part, panes: &[Option<String>], mut made: Vec<(usize, Node)>, mut fresh: impl FnMut() -> String) -> Node {
    fn build(root: &Node, part: &Part, panes: &[Option<String>], made: &mut Vec<(usize, Node)>, at: &mut usize, fresh: &mut dyn FnMut() -> String) -> Option<Node> {
        let mut node = if matches!(part.what, What::Row(_) | What::Column(_)) {
            let mut inside: Vec<Node> = part.parts().iter().filter_map(|p| build(root, p, panes, made, at, fresh)).collect();
            match inside.len() {
                0 => return None,
                1 => inside.remove(0),
                _ => Node::container(fresh(), if matches!(part.what, What::Row(_)) { Axis::Row } else { Axis::Column }, inside),
            }
        } else {
            let i = *at;
            *at += 1;
            let new = made.iter().position(|(n, _)| *n == i).map(|k| made.remove(k).1);
            new.or_else(|| panes.get(i)?.as_deref().and_then(|id| root.find(id)).cloned())?
        };
        node.hidden = false;
        node.size = Some(Size::Weight { weight: if part.weight > 0.0 { part.weight } else { 1.0 } });
        Some(node)
    }
    let held = share(root, kept);
    let mut at = 0;
    let top = build(root, view, panes, &mut made, &mut at, &mut fresh);
    let mut children = match top {
        Some(Node { kind: Kind::Row { children }, .. }) => children,
        Some(other) => vec![other],
        None => vec![],
    };
    if !children.iter().any(|n| n.find(kept).is_some())
        && let Some(mut n) = root.find(kept).cloned()
    {
        n.hidden = false;
        n.size = Some(Size::Weight { weight: 1.0 });
        children.insert(0, n);
    }
    if let Some(held) = held
        && children.len() > 1
        && let Some(i) = children.iter().position(|n| n.id == kept)
    {
        let rest: f32 = children.iter().enumerate().filter(|(k, _)| *k != i).map(|(_, n)| if let Some(Size::Weight { weight }) = n.size { weight } else { 1.0 }).sum();
        children[i].size = Some(Size::Weight { weight: held / (1.0 - held) * rest });
    }
    for pane in root.panes() {
        if !children.iter().any(|n| n.find(&pane.id).is_some()) {
            let mut off = pane.clone();
            off.hidden = true;
            off.size = Some(Size::Weight { weight: 1.0 });
            children.push(off);
        }
    }
    let mut out = root.clone();
    out.kind = Kind::Row { children };
    out
}

/// `was`, an arrangement from before, with the panes there are now: one that closed since is
/// gone, one that came since is off screen, and each is as it is now. None when nothing would show.
pub fn put_back(was: &Node, now: &Node) -> Option<Node> {
    let mut out = was.clone();
    for id in ids(&was.panes()) {
        if let Some(new) = now.find(&id).cloned() {
            if let Some(old) = out.find_mut(&id) {
                *old = Node { size: old.size, hidden: old.hidden, ..new };
            }
        } else {
            out.remove(&id);
        }
    }
    let here = ids(&out.panes());
    let new: Vec<Node> = now.panes().into_iter().filter(|p| !here.contains(&p.id)).cloned().collect();
    out.children_mut()?.extend(new.into_iter().map(|mut p| {
        p.hidden = true;
        p
    }));
    (!on_screen(&out).is_empty()).then_some(out)
}

/// A pane mod's name as the pane buttons word it. Four folders keep the pane's first name
/// (docs/fork/CHANGES.md, "Plain names on screen"); the words are their `mod.json` titles.
pub fn mod_word(name: &str) -> String {
    match name {
        "astrolabe-studio" => return "Diagram".into(),
        "astrolabe-folio" => return "Results".into(),
        "astrolabe-range" => return "Guard test".into(),
        "astrolabe-xray" => return "Skill editor".into(),
        _ => {}
    }
    let word = name.strip_prefix("astrolabe-").unwrap_or(name).replace('-', " ");
    let mut c = word.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// A command as a failure's title says it: its id, but a scene is a pane setup on screen.
pub fn said(command: &str) -> &str {
    if command.starts_with("scene.") { "Pane setup" } else { command }
}

fn word(p: &Part) -> Option<String> {
    match &p.what {
        What::Terminal => Some("Terminal".into()),
        What::Web { .. } => Some("Web".into()),
        What::Mod { name, .. } => Some(mod_word(name)),
        _ => None,
    }
}

/// A name for a new scene from what is beside the agent, unlike the names `taken`.
pub fn name_for(view: &Part, taken: &[Scene]) -> String {
    let mut words: Vec<String> = Vec::new();
    for w in view.leaves().into_iter().filter_map(word) {
        if !words.contains(&w) {
            words.push(w);
        }
    }
    let base = match words.as_slice() {
        [] => "Agent".to_owned(),
        [a] => a.clone(),
        [a, b] => format!("{a} and {}", b.to_lowercase()),
        [a, rest @ ..] => format!("{a} and {} more", rest.len()),
    };
    free_name(&base, taken)
}

/// `name`, or with a number when a scene has it.
pub fn free_name(name: &str, taken: &[Scene]) -> String {
    let has = |n: &str| taken.iter().any(|s| s.name.eq_ignore_ascii_case(n));
    if !has(name) {
        return name.to_owned();
    }
    (2..).map(|i| format!("{name} {i}")).find(|n| !has(n)).unwrap_or_default()
}

/// The project's scenes from the shared store; None before it has its own.
pub fn stored(store: Option<&Value>, project: &str) -> Option<Vec<Scene>> {
    let list: Vec<Scene> = store?.get(project)?.as_array()?.iter().filter_map(|s| serde_json::from_value(s.clone()).ok()).take(MOST).collect();
    (!list.is_empty()).then_some(list)
}

/// The store with a project's scenes in it.
pub fn store_with(store: Option<Value>, project: &str, scenes: &[Scene]) -> Value {
    let mut store = store.filter(Value::is_object).unwrap_or_else(|| json!({}));
    store[project] = json!(scenes);
    store
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::pane;

    fn mod_pane(id: &str, name: &str) -> Node {
        Node::block(id, Content::Mod { name: name.into(), props: json!({ "agent": "t1", "folder": "/x", "bare": true }) })
    }

    fn weighted(mut n: Node, weight: f32) -> Node {
        n.size = Some(Size::Weight { weight });
        n
    }

    fn tab(children: Vec<Node>) -> Node {
        Node::container("tb1", Axis::Row, children)
    }

    fn counter() -> impl FnMut() -> String {
        let mut n = 0;
        move || {
            n += 1;
            format!("s{n}")
        }
    }

    fn shown(root: &Node) -> Vec<String> {
        ids(&on_screen(root))
    }

    fn show(root: &Node, scene: &Scene) -> Node {
        let panes = find_panes(root, "a", &scene.view);
        arrange(root, "a", &scene.view, &panes, vec![], counter())
    }

    #[test]
    fn a_scene_hides_the_rest_and_keeps_every_pane() {
        let root = tab(vec![pane("a", "t1"), pane("b", "t2"), mod_pane("d", "astrolabe-diff"), mod_pane("w", "astrolabe-doc")]);
        let all = starters(false);
        let build = show(&root, &all[0]);
        assert_eq!(shown(&build), ["a", "b"]);
        let review = show(&build, &all[1]);
        assert_eq!(shown(&review), ["a", "d"]);
        let write = show(&review, &all[2]);
        assert_eq!(shown(&write), ["a", "w"]);
        assert_eq!(show(&write, &all[0]).panes().len(), 4, "nothing closes");
        assert_eq!(write.id, "tb1", "the tab's root keeps its id");
        // What is off screen sits directly under the root, so closing a pane never folds one into a shown row.
        assert!(write.children().iter().filter(|n| n.hidden).all(Node::is_pane));
    }

    #[test]
    fn the_agent_keeps_its_width() {
        let root = tab(vec![weighted(pane("a", "t1"), 3.0), weighted(pane("b", "t2"), 1.0), mod_pane("d", "astrolabe-diff")]);
        let mut hidden = root.clone();
        hidden.find_mut("d").unwrap().hidden = true;
        assert_eq!(share(&hidden, "a"), Some(0.75));
        let review = show(&hidden, &starters(false)[1]);
        assert_eq!(share(&review, "a"), Some(0.75));
        // Alone on screen it has no width of its own to keep.
        assert_eq!(share(&tab(vec![pane("a", "t1")]), "a"), None);
    }

    #[test]
    fn a_missing_pane_is_named_and_left_out() {
        let root = tab(vec![pane("a", "t1")]);
        let all = starters(true);
        assert_eq!(find_panes(&root, "a", &all[1].view), [Some("a".to_owned()), None, None]);
        assert_eq!(shown(&show(&root, &all[1])), ["a"]);
        let out = arrange(&root, "a", &all[1].view, &find_panes(&root, "a", &all[1].view), vec![(1, mod_pane("n", "astrolabe-diff"))], counter());
        assert_eq!(shown(&out), ["a", "n"]);
        assert_eq!(out.children().len(), 2, "a column of one is that one");
    }

    #[test]
    fn capture_and_show_come_back_the_same() {
        let col = weighted(Node::container("c", Axis::Column, vec![weighted(mod_pane("d", "astrolabe-diff"), 2.0), pane("b", "t2")]), 1.5);
        let root = tab(vec![pane("a", "t1"), col, mod_pane("w", "files")]);
        let mut root = root;
        root.find_mut("w").unwrap().hidden = true;
        let view = capture(&root, "a");
        let kinds: Vec<_> = view.leaves().iter().map(|p| p.pane.clone().unwrap()).collect();
        assert_eq!(kinds, ["a", "d", "b"]);
        assert!(matches!(&view.leaves()[1].what, What::Mod { props, .. } if props == &json!({ "bare": true })), "what ties it to a tab is left out");
        let elsewhere = arrange(&root, "a", &starters(false)[0].view, &find_panes(&root, "a", &starters(false)[0].view), vec![], counter());
        let again = arrange(&elsewhere, "a", &view, &find_panes(&elsewhere, "a", &view), vec![], counter());
        assert_eq!(shown(&again), ["a", "d", "b"]);
        assert!(same_shape(&capture(&again, "a"), &view));
        // Through the store as well.
        let kept = store_with(None, "p", &[Scene { name: "Mine".into(), view: view.clone() }]);
        assert_eq!(stored(Some(&kept), "p").unwrap()[0].view, view);
        assert_eq!(stored(Some(&kept), "other"), None);
    }

    #[test]
    fn the_same_pane_comes_back_before_another_of_its_kind() {
        let root = tab(vec![pane("a", "t1"), pane("b", "t2"), pane("c", "t3")]);
        let mut only_c = root.clone();
        only_c.find_mut("b").unwrap().hidden = true;
        let view = capture(&only_c, "a");
        let mut only_b = root.clone();
        only_b.find_mut("c").unwrap().hidden = true;
        assert_eq!(find_panes(&only_b, "a", &view), [Some("a".to_owned()), Some("c".to_owned())]);
        // Saved in another tab: the one on screen.
        let mut far = view.clone();
        if let What::Row(parts) = &mut far.what {
            parts[1].pane = Some("gone".into());
        }
        assert_eq!(find_panes(&only_b, "a", &far)[1].as_deref(), Some("b"));
    }

    #[test]
    fn put_back_drops_what_closed_and_hides_what_came() {
        let was = tab(vec![pane("a", "t1"), pane("b", "t2"), pane("c", "t3")]);
        let now = tab(vec![pane("a", "t1"), pane("c", "t3"), pane("n", "t9")]);
        let out = put_back(&was, &now).unwrap();
        assert_eq!(shown(&out), ["a", "c"]);
        assert!(is_off(&out, "n"));
        assert!(put_back(&tab(vec![pane("x", "t")]), &now).is_none());
    }

    #[test]
    fn a_pane_off_screen_comes_back_when_it_is_wanted() {
        let mut root = show(&tab(vec![pane("a", "t1"), pane("b", "t2"), mod_pane("d", "astrolabe-diff")]), &starters(false)[1]);
        assert!(is_off(&root, "b") && !is_off(&root, "a") && !is_off(&root, "nothing"));
        assert_eq!(after_close(&root), ["a", "d"]);
        assert!(bring_back(&mut root, "b"));
        assert!(!bring_back(&mut root, "b"));
        assert_eq!(shown(&root), ["a", "d", "b"]);
        let gone = tab(vec![{ let mut n = pane("b", "t2"); n.hidden = true; n }]);
        assert_eq!(after_close(&gone), ["b"], "a tab never shows nothing");
    }

    #[test]
    fn panes_off_screen_sit_under_the_root() {
        let mut deep = tab(vec![pane("a", "t1"), Node::container("s", Axis::Column, vec![pane("b", "t2"), pane("c", "t3")])]);
        deep.find_mut("c").unwrap().hidden = true;
        lift(&mut deep);
        assert_eq!(deep.children().iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert!(is_off(&deep, "c"));
    }

    #[test]
    fn names_say_what_is_beside_the_agent() {
        let all = starters(true);
        assert_eq!(name_for(&all[0].view, &[]), "Terminal");
        assert_eq!(name_for(&all[1].view, &[]), "Diff and web");
        assert_eq!(name_for(&Part::new(What::Agent), &[]), "Agent");
        assert_eq!(["astrolabe-studio", "astrolabe-folio", "astrolabe-diff", "files"].map(mod_word), ["Diagram", "Results", "Diff", "Files"]);
        assert_eq!([said("scene.show"), said("tab.close")], ["Pane setup", "tab.close"]);
        assert_eq!(free_name("build", &all), "build 2");
        assert_eq!(project(None, "/code/kiln/", "s1"), ":/code/kiln");
        assert_eq!(project(Some("mini"), "", "s1"), "mini:s1");
    }
}
