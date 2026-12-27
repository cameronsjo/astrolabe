//! FORK(arrange): `tab.arrange`'s pure part (Linear CAM-2384). Puts every pane
//! of a tab in one row, equal widths. `src/window/fork_arrange.rs` runs the
//! command and swaps the tree in. It also joins one tab to another, side by
//! side, and takes it apart again (Cameron, 2026-12-27).

use crate::layout::{Axis, Kind, Node, Size};
use crate::model::{Model, Tab};

/// The weight a pane counts for: none set is weight 1, a pixel size is none.
fn weight(n: &Node) -> Option<f32> {
    match n.size {
        None => Some(1.0),
        Some(Size::Weight { weight }) => Some(weight),
        Some(Size::Px { .. }) => None,
    }
}

/// `root` as one row of its panes, in `panes()` order, each pane with weight 1
/// and every other field kept; the row keeps the root's id.
///
/// `Err` when the tree holds a stack or a hidden node, so a flatten never
/// shows a pane that was hidden. `Ok(None)` when there is nothing to change:
/// fewer than two panes, or the root is already one row of them with equal weights.
pub fn side_by_side(root: &Node) -> Result<Option<Node>, &'static str> {
    if root
        .walk()
        .iter()
        .any(|n| n.hidden || matches!(n.kind, Kind::Stack { .. }))
    {
        return Err("a stacked or hidden pane group can't be arranged");
    }
    let panes = root.panes();
    if panes.len() < 2 {
        return Ok(None);
    }
    if let Kind::Row { children } = &root.kind
        && children.len() == panes.len()
        && children.iter().all(Node::is_pane)
    {
        let first = weight(&children[0]);
        if first.is_some() && children.iter().all(|c| weight(c) == first) {
            return Ok(None);
        }
    }
    let row = panes
        .into_iter()
        .map(|p| {
            let mut p = p.clone();
            p.size = Some(Size::Weight { weight: 1.0 });
            p
        })
        .collect();
    Ok(Some(Node::container(root.id.clone(), Axis::Row, row)))
}

/// A tab that was put beside another's panes: what taking it apart puts back.
#[derive(Clone, Debug)]
pub struct Joined {
    pub into: String,
    /// The tab as it was, its panes' places too.
    pub tab: Tab,
    pub space: String,
    /// Its place there, 0 first.
    pub index: usize,
    /// Whether it was its space's last tab, so the space went too.
    pub closed: bool,
}

/// How many panes wide a tree is, so a joined tab of one pane beside a row of two gets a third.
fn columns(n: &Node) -> f32 {
    match &n.kind {
        Kind::Row { children } => children.iter().map(columns).sum::<f32>().max(1.0),
        Kind::Column { children } => children.iter().map(columns).fold(1.0, f32::max),
        _ => 1.0,
    }
}

/// A tab's tree as one cell of a row, with container id `id`.
fn cell(root: &Node, id: String) -> Node {
    let mut n = match root.children() {
        [only] if root.floating.is_empty() && !matches!(root.kind, Kind::Stack { .. }) => only.clone(),
        _ => Node { id, ..root.clone() },
    };
    n.size = Some(Size::Weight { weight: columns(root) });
    n
}

/// Puts tab `from`'s panes to the right of tab `into`'s, each side keeping its own shape, and takes
/// `from` away; every pane keeps its id. `into` is shown.
pub fn join(m: &mut Model, from: &str, into: &str) -> Result<Joined, String> {
    if from == into {
        return Err("a tab can't join itself".into());
    }
    let Some(source) = m.space_of(from).filter(|s| s.tab(from).is_some()) else {
        return Err(format!("no tab {from:?}"));
    };
    let Some(target) = m.space_of(into).filter(|s| s.tab(into).is_some()) else {
        return Err(format!("no tab {into:?}"));
    };
    if source.machine != target.machine {
        return Err("a tab's terminals run on its space's machine: join it to a tab on the same machine".into());
    }
    let machine = source.machine.clone();
    let (left, right) = (m.fresh_id_on("s", machine.as_deref()), m.fresh_id_on("s", machine.as_deref()));
    let at = m.spaces.iter().position(|s| s.tab(from).is_some()).unwrap_or_default();
    let space = &mut m.spaces[at];
    let index = space.tabs.iter().position(|c| c.id == from).unwrap_or_default();
    let tab = space.tabs.remove(index);
    if space.active.as_deref() == Some(from) {
        space.active = space.tabs.get(index).or(space.tabs.last()).map(|c| c.id.clone());
    }
    let (id, closed) = (space.id.clone(), space.tabs.is_empty());
    // A pane with no name of its own reads its tab's, so without this it would read the other tab's.
    let mut root = tab.root.clone();
    for p in tab.root.panes().iter().filter(|p| p.title.is_none() && !tab.name.is_empty()) {
        if let Some(n) = root.find_mut(&p.id) {
            n.title = Some(tab.name.clone());
        }
    }
    if closed {
        super::spaces::drop_space(m, at);
    }
    if let Some(t) = m.tab_mut(into) {
        t.root = Node::container(into, Axis::Row, vec![cell(&t.root, left), cell(&root, right)]);
        t.zoomed = None;
    }
    m.select_tab(into);
    Ok(Joined { into: into.to_owned(), tab, space: id, index, closed })
}

/// The terminals [`apart`] would take back: what the joined panes show now, not what they showed then.
pub fn returning(m: &Model, joined: &Joined) -> Vec<String> {
    joined.tab.root.panes().iter().filter_map(|p| target_pane(m, &joined.into, &p.id)).flat_map(|p| crate::model::addresses(&p)).collect()
}

/// Gives every container in `n` whose id `taken` holds a new one.
fn rename_taken(n: &mut Node, taken: &[String], fresh: &mut impl FnMut() -> String) {
    if n.axis().is_some() && taken.contains(&n.id) {
        n.id = fresh();
    }
    for c in n.children_mut().into_iter().flatten() {
        rename_taken(c, taken, fresh);
    }
}

/// Undoes a [`join`]: the panes that came along go back to a tab of their own, with its id, name, shape
/// and place. One closed since stays closed, and one opened since stays where it is. A space that went
/// with its last tab is not made again: the tab goes to the end of the space of the tab it joined.
/// The space it went to. [`returning`] says which terminals it takes along.
pub fn apart(m: &mut Model, joined: &Joined) -> Result<String, String> {
    let Some(target) = m.tab(&joined.into) else {
        return Err("the tab it joined is gone".into());
    };
    let here: Vec<String> = joined.tab.root.panes().iter().map(|p| p.id.clone()).filter(|p| target.root.find(p).is_some()).collect();
    if here.is_empty() {
        return Err("its panes closed or moved since".into());
    }
    if target.root.panes().len() == here.len() {
        return Err("nothing else is left in the tab".into());
    }
    if m.tab(&joined.tab.id).is_some() {
        return Err("it is a tab again already".into());
    }
    let home = m.space_of(&joined.into).map(|s| (s.id.clone(), s.machine.clone()));
    let space = match (m.space(&joined.space), home) {
        (Some(s), Some((_, machine))) if s.machine == machine => s.id.clone(),
        (_, Some((id, _))) => id,
        _ => return Err("the tab it joined is gone".into()),
    };
    let mut tab = joined.tab.clone();
    for pane in joined.tab.root.panes() {
        // The pane as it is now: its terminal's status is in it.
        match target_pane(m, &joined.into, &pane.id) {
            Some(now) => {
                // The name the join gave it goes; one the person gave it since stays.
                let title = now.title.clone().filter(|t| pane.title.is_some() || *t != joined.tab.name);
                if let Some(n) = tab.root.find_mut(&pane.id) {
                    *n = Node { size: n.size, title, ..now };
                }
                m.remove_pane(&pane.id);
            }
            None => {
                tab.root.remove(&pane.id);
            }
        }
    }
    let kept = |p: &String| here.contains(p);
    tab.focused = tab.focused.filter(kept);
    tab.before.retain(|p| here.contains(p));
    tab.zoomed = tab.zoomed.filter(|p| kept(p) && here.len() > 1);
    if let Some(t) = m.tab_mut(&joined.into)
        && let [only] = t.root.children()
        && only.axis().is_some()
    {
        // What is left was one cell of the row: it is the whole tab again.
        t.root = Node { id: t.root.id.clone(), size: None, ..only.clone() };
    }
    // A pane opened inside one of its rows since keeps that row where it is: this tab's gets another id.
    let machine = m.space(&space).and_then(|s| s.machine.clone());
    let taken: Vec<String> = m.tab(&joined.into).map(|t| t.root.walk().iter().map(|n| n.id.clone()).collect()).unwrap_or_default();
    rename_taken(&mut tab.root, &taken, &mut || m.fresh_id_on("s", machine.as_deref()));
    if let Some(s) = m.space_mut(&space) {
        let index = if s.id == joined.space { joined.index.min(s.tabs.len()) } else { s.tabs.len() };
        s.tabs.insert(index, tab);
    }
    Ok(space)
}

fn target_pane(m: &Model, tab: &str, pane: &str) -> Option<Node> {
    m.tab(tab)?.root.find(pane).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::pane;

    fn weights(n: &Node) -> Vec<Option<f32>> {
        n.children().iter().map(weight).collect()
    }

    /// Space p1 with tab t1, Row(a, Column(b, c)), and t2 (d); p2 with t3 (e). t2 is shown.
    fn model() -> Model {
        let mut m = Model::default();
        m.add_space("p1", "", "/a", Tab::new("t1", "one", "a", "ta"));
        m.split("a", Axis::Row, "b", "tb");
        m.split("b", Axis::Column, "c", "tc");
        m.add_tab("p1", Tab::new("t2", "two", "d", "td"));
        m.add_space("p2", "", "/b", Tab::new("t3", "", "e", "te"));
        m.select_tab("t2");
        m
    }

    #[test]
    fn a_tab_joins_another_and_comes_apart_as_it_was() {
        let mut m = model();
        let before = (m.tab("t1").unwrap().root.clone(), m.tab("t2").unwrap().root.clone());
        let j = join(&mut m, "t1", "t2").unwrap();
        assert!(m.tab("t1").is_none() && !j.closed);
        let t = m.tab("t2").unwrap();
        // d on the left, then a beside b over c, which keep their shape and get a share for each column.
        assert_eq!((t.root.id.as_str(), ids(&t.root)), ("t2", vec!["d".to_owned(), "a".into(), "b".into(), "c".into()]));
        assert_eq!(weights(&t.root), [Some(1.0), Some(2.0)]);
        assert_eq!((t.name.as_str(), t.focused.as_deref()), ("two", Some("d")));
        // What came along keeps reading its old tab's name; the tab's own pane still reads the tab's.
        let titles = |m: &Model, tab: &str| m.tab(tab).unwrap().root.panes().iter().map(|p| p.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(&m, "t2"), [None, Some("one".into()), Some("one".into()), Some("one".into())]);
        assert_eq!(m.active_tab().unwrap().id, "t2");
        assert_eq!(apart(&mut m, &j).unwrap(), "p1");
        assert_eq!(ids(&m.tab("t1").unwrap().root), ids(&before.0));
        assert_eq!(m.tab("t1").unwrap().root, before.0);
        assert_eq!(ids(&m.tab("t2").unwrap().root), ids(&before.1));
        assert_eq!(m.space("p1").unwrap().tabs.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["t1", "t2"]);
        assert!(apart(&mut m, &j).is_err(), "only once");
        // Renamed while joined: that name is the person's.
        let j = join(&mut m, "t1", "t2").unwrap();
        m.tab_mut("t2").unwrap().root.find_mut("b").unwrap().title = Some("mine".into());
        apart(&mut m, &j).unwrap();
        assert_eq!(titles(&m, "t1"), [None, Some("mine".into()), None]);
    }

    #[test]
    fn the_joined_tab_gets_its_own_shape_back() {
        let mut m = model();
        let before = m.tab("t1").unwrap().root.clone();
        let j = join(&mut m, "t2", "t1").unwrap();
        assert_eq!(ids(&m.tab("t1").unwrap().root), ["a", "b", "c", "d"]);
        apart(&mut m, &j).unwrap();
        assert_eq!(m.tab("t1").unwrap().root, before);
    }

    #[test]
    fn a_join_and_its_undo_take_what_is_there() {
        let mut m = model();
        for (from, into) in [("t1", "t1"), ("nope", "t1"), ("t1", "nope"), ("t1", "a")] {
            assert!(join(&mut m, from, into).is_err(), "{from} {into}");
        }
        // The last tab of a space takes it away, and comes back at the end of the other one.
        let j = join(&mut m, "t3", "t1").unwrap();
        assert!(j.closed && m.space("p2").is_none());
        assert_eq!(apart(&mut m, &j).unwrap(), "p1");
        assert_eq!(m.space("p1").unwrap().tabs.last().unwrap().id, "t3");
        // One pane closed since: the other comes back alone.
        let j = join(&mut m, "t1", "t2").unwrap();
        m.remove_pane("a");
        apart(&mut m, &j).unwrap();
        assert_eq!(ids(&m.tab("t1").unwrap().root), ["b", "c"]);
        assert_eq!(m.tab("t1").unwrap().focused_pane().as_deref(), Some("c"));
        // A pane opened in the joined tab's own column stays, and its column's id is in one tab only. The
        // terminals that go along are the ones shown now.
        let mut n = model();
        let j = join(&mut n, "t1", "t2").unwrap();
        n.split("b", Axis::Column, "x", "tx");
        n.split("x", Axis::Column, "y", "ty");
        assert_eq!(returning(&n, &j), ["ta", "tb", "tc"]);
        n.remove_pane("c");
        assert_eq!(returning(&n, &j), ["ta", "tb"]);
        apart(&mut n, &j).unwrap();
        let mut all: Vec<String> = ["t1", "t2"].iter().flat_map(|t| n.tab(t).unwrap().root.walk().iter().map(|n| n.id.clone()).collect::<Vec<_>>()).collect();
        let count = all.len();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), count, "{all:?}");
        // Everything else closed: there is nothing to come apart from.
        let j = join(&mut m, "t3", "t2").unwrap();
        m.remove_pane("d");
        assert!(apart(&mut m, &j).is_err());
        assert_eq!(ids(&m.tab("t2").unwrap().root), ["e"]);
        // Another machine's tab can't join.
        m.add_space("vps/p9", "", "/", Tab::new("vps/t9", "", "vps/x", "vps/tx"));
        m.space_mut("vps/p9").unwrap().machine = Some("vps".into());
        assert!(join(&mut m, "vps/t9", "t2").is_err());
    }

    /// Row(a, Column(b, Row(c, d))) with ids r, k, m on the containers.
    fn nested() -> Node {
        let inner = Node::container("m", Axis::Row, vec![pane("c", "tc"), pane("d", "td")]);
        let col = Node::container("k", Axis::Column, vec![pane("b", "tb"), inner]);
        Node::container("r", Axis::Row, vec![pane("a", "ta"), col])
    }

    fn ids(n: &Node) -> Vec<String> {
        n.panes().iter().map(|p| p.id.clone()).collect()
    }

    #[test]
    fn side_by_side_flattens_rows_and_columns_in_order() {
        let root = nested();
        let out = side_by_side(&root).unwrap().expect("changes");
        assert_eq!(ids(&out), ["a", "b", "c", "d"]);
        let Kind::Row { children } = &out.kind else {
            panic!("not a row")
        };
        assert_eq!(children.len(), 4);
        assert!(children.iter().all(Node::is_pane));
        assert!(
            children
                .iter()
                .all(|c| c.size == Some(Size::Weight { weight: 1.0 }))
        );
        // Arranging the result again changes nothing.
        assert_eq!(side_by_side(&out), Ok(None));
    }

    #[test]
    fn side_by_side_keeps_ids_and_fields() {
        let mut root = nested();
        {
            let b = root.find_mut("b").unwrap();
            b.title = Some("build".into());
            b.min = Some(120.0);
            b.max = Some(900.0);
            b.size = Some(Size::Px { px: 300.0 });
        }
        let out = side_by_side(&root).unwrap().unwrap();
        assert_eq!(out.id, "r");
        let mut want = root.find("b").unwrap().clone();
        want.size = Some(Size::Weight { weight: 1.0 });
        assert_eq!(out.find("b"), Some(&want));
        assert_eq!(out.find("d").unwrap().terminal(), root.find("d").unwrap().terminal());
    }

    #[test]
    fn side_by_side_none_for_one_pane_or_already_arranged() {
        let one = Node::container("r", Axis::Row, vec![pane("a", "ta")]);
        assert_eq!(side_by_side(&one), Ok(None));
        let two = |wa: Option<f32>, wb: Option<f32>| {
            let mut a = pane("a", "ta");
            let mut b = pane("b", "tb");
            a.size = wa.map(|weight| Size::Weight { weight });
            b.size = wb.map(|weight| Size::Weight { weight });
            Node::container("r", Axis::Row, vec![a, b])
        };
        assert_eq!(side_by_side(&two(None, None)), Ok(None));
        assert_eq!(side_by_side(&two(Some(2.0), Some(2.0))), Ok(None));
        assert!(side_by_side(&two(Some(1.0), Some(3.0))).unwrap().is_some());
        // A column of two is not a row.
        let col = Node::container("r", Axis::Column, vec![pane("a", "ta"), pane("b", "tb")]);
        assert!(side_by_side(&col).unwrap().is_some());
        // Unequal pixel sizes are not equal weights.
        let mut px = two(None, None);
        px.find_mut("a").unwrap().size = Some(Size::Px { px: 100.0 });
        assert!(side_by_side(&px).unwrap().is_some());
    }

    #[test]
    fn side_by_side_refuses_a_stack_or_hidden_node() {
        let stack = Node::new(
            "s",
            Kind::Stack {
                children: vec![pane("b", "tb"), pane("c", "tc")],
                active: None,
                header: None,
            },
        );
        let root = Node::container("r", Axis::Row, vec![pane("a", "ta"), stack]);
        assert!(side_by_side(&root).is_err());
        let mut root = nested();
        root.find_mut("c").unwrap().hidden = true;
        assert!(side_by_side(&root).is_err());
        let mut root = nested();
        root.find_mut("k").unwrap().hidden = true;
        assert!(side_by_side(&root).is_err());
    }
}
