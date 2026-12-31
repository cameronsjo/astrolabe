//! FORK(scenes): runs `scene.*` (docs/fork/scenes.md) and holds two rules after every change:
//! the pane with the keyboard is never off screen, and a tab always shows a pane. The tree work
//! is `crate::fork::scenes`. The `astrolabe-scenes` mod draws the pictures from the shared value
//! [`NOW`]; it is told what happened as its commands `shown` and `changed`.

use super::*;
use crate::browser::block;
use crate::fork::scenes::{self, Part, Scene, What};
use serde::{Deserialize, Serialize};

const MOD: &str = "astrolabe-scenes";
/// The shown tab's scenes, for the mod: `{ tab, project, scenes, at, changed, off }`.
const NOW: &str = "astrolabe.scenes.now";
/// Which scene each tab shows, kept over a restart: tab id → [`At`].
const PLACES: &str = "astrolabe.scenes.at";
/// Pane mods that report to an agent: a new one is tied to the tab's agent, as its button in the
/// tab row does it (`defaults/mods/astrolabe-tabs/toggles.js`).
const FOR_AGENT: [&str; 3] = ["astrolabe-doc", "astrolabe-timeline", "astrolabe-studio"];

/// The scene a tab shows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct At {
    scene: String,
    /// The pane that stays put.
    kept: String,
    /// The panes it put on screen.
    panes: Vec<String>,
    /// Panes that came on screen because something focused them: not a change to review.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    guests: Vec<String>,
}

#[derive(Default)]
pub(super) struct Scenes {
    at: Option<HashMap<String, At>>,
    /// Changes not kept yet: (tab, scene) → what it looked like when another scene was shown.
    drafts: HashMap<(String, String), Part>,
    /// The arrangement before the last scene, for `scene.back`.
    before: HashMap<String, (Node, Option<At>)>,
    /// A terminal on its way for a scene: tab → its pane.
    waiting: HashMap<String, String>,
    /// The scene removed last: its project, its place and it.
    removed: Option<(String, usize, Scene)>,
    /// The changed panes the mod was told about, so it asks once for each change.
    told: Option<(String, Vec<String>)>,
}

impl Scenes {
    fn at(&mut self) -> &mut HashMap<String, At> {
        self.at.get_or_insert_with(|| mods::shared(PLACES).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default())
    }
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

fn shown_ids(root: &Node) -> Vec<String> {
    scenes::on_screen(root).iter().map(|n| n.id.clone()).collect()
}

impl AppWindow {
    pub(super) fn fork_scenes(&mut self, name: &str, a: &Value, person: bool, window: &mut Window, cx: &mut Context<Self>) {
        // An agent may show a scene; changing the saved ones is the person's (the palette, a button).
        if !person && name != "scene.show" {
            return self.fail(format!("{name}: only the person can change the scenes; scene.show shows one"));
        }
        let r = self.run_scene(name, a, window, cx);
        if person && r.is_ok() && matches!(name, "scene.show" | "scene.new" | "scene.keep" | "scene.back") {
            // After the sync that follows: the mod reads what is shared then.
            cx.defer(|_| {
                mods::send_command(MOD, "shown");
            });
        }
        self.answer(r);
    }

    fn run_scene(&mut self, name: &str, a: &Value, window: &mut Window, cx: &mut Context<Self>) -> Result<Value, String> {
        let caller = self.caller_pane.as_deref().and_then(|p| self.model.tab_of(p)).map(|t| t.id.clone());
        let tab = Self::owned(a, "tab").or(caller).or_else(|| self.model.active_tab().map(|t| t.id.clone())).ok_or("no tab to show a pane setup in")?;
        let space = self.model.space_of(&tab).filter(|s| s.tab(&tab).is_some()).ok_or_else(|| format!("no tab {tab:?}"))?;
        let project = scenes::project(space.machine.as_deref(), &space.folder, &space.id);
        self.require_document(space.machine.as_deref())?;
        // A `terminal.keep` still in flight lands by the pane tree this replaces, as for `tab.arrange`.
        if self.pending_terminals.values().any(|p| matches!(&p.change, TerminalChange::Keep { tab: t, .. } if *t == tab)) {
            return Err("a terminal is still being given a pane here; try again in a moment".into());
        }
        let list = self.scenes_of(&project);
        let current = self.fork.scenes.at().get(&tab).cloned();
        match name {
            "scene.show" => {
                let i = pick(&list, a.get("index")).ok_or_else(|| no_scene(&list))?;
                if current.as_ref().is_some_and(|c| c.scene == list[i].name) {
                    return Ok(json!({ "ok": true, "scene": list[i].name, "changed": false }));
                }
                self.fork.scenes.removed = None;
                self.leave_scene(&tab, &project);
                let list = self.scenes_of(&project);
                self.remember(&tab);
                let missing = self.show_scene(&tab, &list[i], true, window, cx)?;
                Ok(json!({ "ok": true, "scene": list[i].name, "changed": true, "missing": missing }))
            }
            "scene.keep" => {
                let Some(at) = current else { return self.new_scene(&tab, &project, None) };
                let Some(i) = list.iter().position(|s| s.name == at.scene) else { return self.new_scene(&tab, &project, None) };
                let mut list = list;
                list[i].view = self.captured(&tab).ok_or("nothing to keep")?;
                let name = list[i].name.clone();
                self.save_scenes(&project, &list);
                self.settle_scene(&tab, &name);
                Ok(json!({ "ok": true, "scene": name }))
            }
            "scene.new" => self.new_scene(&tab, &project, Self::arg(a, "name")),
            "scene.back" => self.scene_back(&tab, &project, window, cx),
            "scene.name" => {
                let i = pick(&list, a.get("index")).or_else(|| list.iter().position(|s| Some(&s.name) == current.as_ref().map(|c| &c.scene))).ok_or_else(|| no_scene(&list))?;
                let want: String = Self::arg(a, "name").unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ").chars().take(32).collect();
                if want.is_empty() {
                    return Err("scene.name needs name".into());
                }
                let mut list = list;
                let was = list[i].name.clone();
                let others: Vec<Scene> = list.iter().enumerate().filter(|(k, _)| *k != i).map(|(_, s)| s.clone()).collect();
                let name = scenes::free_name(&want, &others);
                list[i].name = name.clone();
                self.save_scenes(&project, &list);
                for t in self.tabs_of(&project) {
                    if let Some(at) = self.fork.scenes.at().get_mut(&t).filter(|at| at.scene == was) {
                        at.scene = name.clone();
                    }
                    if let Some(draft) = self.fork.scenes.drafts.remove(&(t.clone(), was.clone())) {
                        self.fork.scenes.drafts.insert((t, name.clone()), draft);
                    }
                }
                Ok(json!({ "ok": true, "scene": name }))
            }
            "scene.remove" => {
                let i = pick(&list, a.get("index")).ok_or_else(|| no_scene(&list))?;
                if list.len() == 1 {
                    return Err("this is the project's only pane setup".into());
                }
                let mut list = list;
                let gone = list.remove(i);
                self.save_scenes(&project, &list);
                for t in self.tabs_of(&project) {
                    self.fork.scenes.at().retain(|k, at| *k != t || at.scene != gone.name);
                    self.fork.scenes.drafts.remove(&(t, gone.name.clone()));
                }
                let name = gone.name.clone();
                self.fork.scenes.removed = Some((project, i, gone));
                Ok(json!({ "ok": true, "removed": name }))
            }
            _ => Err(format!("unknown command {name:?}")),
        }
    }

    /// The project's scenes: its own, else the starters.
    fn scenes_of(&self, project: &str) -> Vec<Scene> {
        scenes::stored(mods::shared(scenes::STORE).as_ref(), project).unwrap_or_else(|| scenes::starters(crate::browser::AVAILABLE))
    }

    fn save_scenes(&self, project: &str, list: &[Scene]) {
        mods::set_shared(scenes::STORE.into(), scenes::store_with(mods::shared(scenes::STORE), project, list));
    }

    fn tabs_of(&self, project: &str) -> Vec<String> {
        self.model.spaces.iter().filter(|s| scenes::project(s.machine.as_deref(), &s.folder, &s.id) == project).flat_map(|s| s.tabs.iter().map(|t| t.id.clone())).collect()
    }

    /// The pane that stays put in a tab: the one its scene kept while it is there, else its
    /// agent (the focused one first), else a terminal, else its first pane.
    fn kept_pane(&mut self, tab: &str) -> Option<String> {
        let was = self.fork.scenes.at().get(tab).map(|at| at.kept.clone());
        let t = self.model.tab(tab)?;
        if let Some(was) = was.filter(|p| t.root.find(p).is_some_and(Node::is_pane)) {
            return Some(was);
        }
        let focused = t.focused_pane();
        let mut panes = t.root.panes();
        panes.sort_by_key(|n| (Some(&n.id) != focused.as_ref(), n.hidden));
        let address = |n: &Node| n.terminal().or_else(|| crate::fork::astrolabe_session::backing_terminal(n)).map(str::to_owned);
        let agent = |n: &&&Node| {
            matches!(n.content(), Some(Content::Mod { name, .. }) if name == "astrolabe-session")
                || address(n).is_some_and(|a| self.model.status(&a).is_some() || self.program(&a).get("agent").is_some_and(|v| !v.is_null() && v != &json!(false)))
        };
        panes.iter().find(agent).or_else(|| panes.iter().find(|n| n.terminal().is_some())).or(panes.first()).map(|n| n.id.clone())
    }

    fn captured(&mut self, tab: &str) -> Option<Part> {
        let kept = self.kept_pane(tab)?;
        Some(scenes::capture(&self.model.tab(tab)?.root, &kept))
    }

    /// The panes on screen now, when they aren't the ones the tab's scene put there.
    fn scene_change(&mut self, tab: &str) -> Option<Vec<String>> {
        if self.fork.scenes.waiting.contains_key(tab) {
            return None;
        }
        let at = self.fork.scenes.at().get(tab)?.clone();
        let now: Vec<String> = shown_ids(&self.model.tab(tab)?.root).into_iter().filter(|p| !at.guests.contains(p)).collect();
        let now = sorted(now);
        (now != sorted(at.panes)).then_some(now)
    }

    /// The tab's scene as it is on screen is how it is saved from here.
    fn settle_scene(&mut self, tab: &str, scene: &str) {
        let (Some(kept), Some(t)) = (self.kept_pane(tab), self.model.tab(tab)) else { return };
        let panes = shown_ids(&t.root);
        self.fork.scenes.drafts.remove(&(tab.to_owned(), scene.to_owned()));
        self.fork.scenes.at().insert(tab.to_owned(), At { scene: scene.to_owned(), kept, panes, guests: vec![] });
    }

    /// Before another scene: a change waits as this tab's draft, and a moved divider is just kept.
    fn leave_scene(&mut self, tab: &str, project: &str) {
        let Some(at) = self.fork.scenes.at().get(tab).cloned() else { return };
        let changed = self.scene_change(tab).is_some();
        let Some(view) = self.captured(tab) else { return };
        if changed {
            self.fork.scenes.drafts.insert((tab.to_owned(), at.scene), view);
        } else if at.guests.is_empty() && !self.fork.scenes.waiting.contains_key(tab) {
            let mut list = self.scenes_of(project);
            // A piece it couldn't show here (no browser in this build) stays in the saved scene.
            if let Some(s) = list.iter_mut().find(|s| s.name == at.scene).filter(|s| s.view != view && scenes::same_shape(&s.view, &view)) {
                s.view = view;
                self.save_scenes(project, &list);
            }
        }
    }

    /// The arrangement now, for `scene.back`.
    fn remember(&mut self, tab: &str) {
        let at = self.fork.scenes.at().get(tab).cloned();
        if let Some(t) = self.model.tab(tab) {
            self.fork.scenes.before.insert(tab.to_owned(), (t.root.clone(), at));
        }
    }

    /// Puts `scene` on screen in `tab`, opening the panes it has and the tab hasn't. Says which it
    /// couldn't open.
    fn show_scene(&mut self, tab: &str, scene: &Scene, drafts: bool, window: &mut Window, cx: &mut Context<Self>) -> Result<Vec<String>, String> {
        let kept = self.kept_pane(tab).ok_or("this tab has no pane")?;
        let key = (tab.to_owned(), scene.name.clone());
        let view = self.fork.scenes.drafts.get(&key).filter(|_| drafts).cloned().unwrap_or_else(|| scene.view.clone());
        let root = self.model.tab(tab).ok_or("no such tab")?.root.clone();
        let panes = scenes::find_panes(&root, &kept, &view);
        let space = self.model.space_of(tab).cloned().ok_or("no such tab")?;
        let address = self.model.address_of(&kept);
        let folder = address.as_ref().and_then(|a| self.cwds.get(a).cloned()).filter(|f| !f.is_empty()).unwrap_or_else(|| space.folder.clone());
        let (mut made, mut missing, mut terminal) = (Vec::new(), Vec::new(), false);
        for (i, leaf) in view.leaves().into_iter().enumerate().filter(|(i, _)| panes[*i].is_none()) {
            match &leaf.what {
                What::Agent => {}
                What::Terminal if !terminal => terminal = true,
                What::Terminal => missing.push("terminal".to_owned()),
                // A Chat is a conversation, not a view: a scene never starts one.
                What::Mod { name, props } if name != "astrolabe-session" && self.view_mod(name).is_some() => {
                    let mut props = if props.is_object() { props.clone() } else { json!({}) };
                    props["bare"] = json!(true);
                    props["folder"] = json!((!folder.is_empty()).then_some(&folder));
                    props["on"] = json!(space.machine);
                    if FOR_AGENT.contains(&name.as_str()) {
                        props["agent"] = json!(address);
                    }
                    let id = self.model.fresh_id_on("p", space.machine.as_deref());
                    made.push((i, Node::block(id, Content::Mod { name: name.clone(), props })));
                }
                What::Mod { name, .. } => missing.push(scenes::mod_word(name).to_lowercase()),
                What::Web { url } => {
                    let url = if url.is_empty() { "about:blank" } else { url.as_str() };
                    match self.fork.browsers.prepare_open_for(url, false, &self.model, &self.chrome) {
                        Ok((browser, url)) => {
                            let id = self.model.fresh_id_on("p", space.machine.as_deref());
                            made.push((i, Node::block(id, block::content_with_chrome(&browser, &url, None, None))));
                        }
                        Err(_) => missing.push("web page".into()),
                    }
                }
                What::Row(_) | What::Column(_) => {}
            }
        }
        let machine = space.machine.clone();
        let mut fresh: Vec<String> = Vec::new();
        for _ in 0..view.leaves().len() + 1 {
            fresh.push(self.model.fresh_id_on("s", machine.as_deref()));
        }
        let root = scenes::arrange(&root, &kept, &view, &panes, made, || fresh.pop().unwrap_or_default());
        let on = shown_ids(&root);
        let t = self.model.tab_mut(tab).ok_or("no such tab")?;
        t.root = root;
        t.zoomed = None;
        if t.focused.as_ref().is_none_or(|p| !on.contains(p)) {
            t.focus(&kept);
        }
        let saved = self.scene_panes(tab, scene, &kept, &on);
        self.fork.scenes.at().insert(tab.to_owned(), At { scene: scene.name.clone(), kept: kept.clone(), panes: saved, guests: vec![] });
        if terminal {
            match self.prepare_split(Some(kept), Axis::Row, None, None, window) {
                Ok(mut launch) => {
                    launch.focus = false;
                    self.fork.scenes.waiting.insert(tab.to_owned(), launch.pane.clone());
                    self.start_launch(launch, "scene.show", false, None, window, cx);
                }
                Err(_) => missing.push("terminal".into()),
            }
        }
        Ok(missing)
    }

    /// What the saved scene would have on screen: with a draft shown, that is not what is there.
    fn scene_panes(&self, tab: &str, scene: &Scene, kept: &str, on: &[String]) -> Vec<String> {
        if !self.fork.scenes.drafts.contains_key(&(tab.to_owned(), scene.name.clone())) {
            return on.to_vec();
        }
        let Some(t) = self.model.tab(tab) else { return on.to_vec() };
        scenes::find_panes(&t.root, kept, &scene.view).into_iter().enumerate().map(|(i, p)| p.unwrap_or_else(|| format!("gone-{i}"))).collect()
    }

    fn new_scene(&mut self, tab: &str, project: &str, name: Option<&str>) -> Result<Value, String> {
        let mut list = self.scenes_of(project);
        if list.len() >= scenes::MOST {
            return Err(format!("this project has {} pane setups, one for each number key; remove one first", scenes::MOST));
        }
        let view = self.captured(tab).ok_or("nothing to keep")?;
        let name = match name.map(str::trim).filter(|n| !n.is_empty()) {
            Some(n) => scenes::free_name(&n.chars().take(32).collect::<String>(), &list),
            None => scenes::name_for(&view, &list),
        };
        list.push(Scene { name: name.clone(), view });
        self.save_scenes(project, &list);
        if let Some(old) = self.fork.scenes.at().get(tab).map(|at| at.scene.clone()) {
            self.fork.scenes.drafts.remove(&(tab.to_owned(), old));
        }
        self.settle_scene(tab, &name);
        Ok(json!({ "ok": true, "scene": name, "index": list.len() }))
    }

    /// Takes back the last thing: a removed scene, a change to this one, else the last switch.
    fn scene_back(&mut self, tab: &str, project: &str, window: &mut Window, cx: &mut Context<Self>) -> Result<Value, String> {
        if let Some((from, i, scene)) = self.fork.scenes.removed.take_if(|r| r.0 == project) {
            let mut list = self.scenes_of(&from);
            if list.len() < scenes::MOST {
                let name = scene.name.clone();
                list.insert(i.min(list.len()), scene);
                self.save_scenes(&from, &list);
                return Ok(json!({ "ok": true, "scene": name }));
            }
        }
        let at = self.fork.scenes.at().get(tab).cloned();
        if let Some(at) = &at
            && self.scene_change(tab).is_some()
            && let Some(scene) = self.scenes_of(project).into_iter().find(|s| s.name == at.scene)
        {
            self.fork.scenes.drafts.remove(&(tab.to_owned(), at.scene.clone()));
            let missing = self.show_scene(tab, &scene, false, window, cx)?;
            return Ok(json!({ "ok": true, "scene": scene.name, "missing": missing }));
        }
        let (was, was_at) = self.fork.scenes.before.remove(tab).ok_or("nothing to put back")?;
        self.leave_scene(tab, project);
        self.remember(tab);
        let t = self.model.tab_mut(tab).ok_or("no such tab")?;
        t.root = scenes::put_back(&was, &t.root).ok_or("the panes that were here have closed")?;
        t.zoomed = None;
        let on = shown_ids(&t.root);
        if t.focused.as_ref().is_none_or(|p| !on.contains(p))
            && let Some(first) = on.first()
        {
            t.focus(first);
        }
        let scene = was_at.as_ref().map(|at| at.scene.clone());
        match was_at {
            Some(at) => self.fork.scenes.at().insert(tab.to_owned(), at),
            None => self.fork.scenes.at().remove(tab),
        };
        Ok(json!({ "ok": true, "scene": scene }))
    }

    /// At the start of every sync, before copies are started for what is on screen.
    pub(super) fn fork_scenes_settle(&mut self) {
        // A scene's new terminal has its pane: put it where the scene has it.
        for (tab, pane) in self.fork.scenes.waiting.clone() {
            let landed = self.model.tab(&tab).is_some_and(|t| t.root.find(&pane).is_some());
            if landed || !self.pending_launches.contains(&pane) {
                self.fork.scenes.waiting.remove(&tab);
            }
            if landed {
                self.place_again(&tab);
            }
        }
        for t in self.model.spaces.iter_mut().flat_map(|s| s.tabs.iter_mut()) {
            if !t.root.panes().iter().any(|n| n.hidden) {
                continue;
            }
            scenes::lift(&mut t.root);
            // The keyboard went to a pane that is off screen (its agent was chosen in a list, or
            // the last pane beside it closed): it comes back.
            let Some(pane) = t.focused_pane() else { continue };
            let nothing = scenes::on_screen(&t.root).is_empty();
            if scenes::bring_back(&mut t.root, &pane)
                && !nothing
                && let Some(at) = self.fork.scenes.at().get_mut(&t.id)
            {
                at.guests.push(pane);
            }
        }
    }

    /// Before what mods read is published: the scenes too, and what is gone is forgotten.
    pub(super) fn fork_scenes_publish(&mut self) {
        let live: HashSet<String> = self.model.tabs().map(|t| t.id.clone()).collect();
        // A machine that isn't connected yet has no tabs to show: its scenes wait.
        let ready: HashSet<String> = self.documents.iter().filter(|(_, slot)| slot.available).map(|(m, _)| m.clone()).collect();
        let keep = |t: &String| live.contains(t) || !ready.contains(t.split_once('/').map_or("", |(m, _)| m));
        let scenes = &mut self.fork.scenes;
        scenes.at().retain(|t, _| keep(t));
        scenes.before.retain(|t, _| keep(t));
        scenes.drafts.retain(|(t, _), _| keep(t));
        let places = json!(scenes.at());
        if mods::shared(PLACES).unwrap_or_else(|| json!({})) != places {
            mods::set_shared(PLACES.into(), places);
        }
        self.publish_scenes();
    }

    fn place_again(&mut self, tab: &str) {
        let (Some(at), Some(space)) = (self.fork.scenes.at().get(tab).cloned(), self.model.space_of(tab)) else { return };
        let project = scenes::project(space.machine.as_deref(), &space.folder, &space.id);
        let machine = space.machine.clone();
        let Some(scene) = self.scenes_of(&project).into_iter().find(|s| s.name == at.scene) else { return };
        let view = self.fork.scenes.drafts.get(&(tab.to_owned(), at.scene.clone())).cloned().unwrap_or_else(|| scene.view.clone());
        let Some(root) = self.model.tab(tab).map(|t| t.root.clone()) else { return };
        let panes = scenes::find_panes(&root, &at.kept, &view);
        let mut fresh: Vec<String> = (0..=view.leaves().len()).map(|_| self.model.fresh_id_on("s", machine.as_deref())).collect();
        let root = scenes::arrange(&root, &at.kept, &view, &panes, vec![], || fresh.pop().unwrap_or_default());
        let on = shown_ids(&root);
        if let Some(t) = self.model.tab_mut(tab) {
            t.root = root;
        }
        let panes = self.scene_panes(tab, &scene, &at.kept, &on);
        self.fork.scenes.at().insert(tab.to_owned(), At { panes, ..at });
    }

    /// The shown tab's scenes, as [`NOW`]; and one `changed` for each change to look at.
    fn publish_scenes(&mut self) {
        let Some(tab) = self.model.active_tab().map(|t| t.id.clone()) else { return };
        let Some(space) = self.model.space_of(&tab) else { return };
        let project = scenes::project(space.machine.as_deref(), &space.folder, &space.id);
        let list = self.scenes_of(&project);
        let at = self.fork.scenes.at().get(&tab).map(|at| at.scene.clone()).filter(|n| list.iter().any(|s| s.name == *n));
        let changed = if at.is_some() { self.scene_change(&tab) } else { None };
        let Some(t) = self.model.tab(&tab) else { return };
        let on = shown_ids(&t.root);
        let off: Vec<Value> = t
            .root
            .panes()
            .into_iter()
            .filter(|n| !on.contains(&n.id))
            .map(|n| match n.content() {
                Some(c) if block::block_ref(c).is_some() => json!({ "pane": n.id, "kind": "web" }),
                Some(Content::Mod { name, .. }) => json!({ "pane": n.id, "kind": "mod", "word": scenes::mod_word(name) }),
                _ => json!({ "pane": n.id, "kind": "terminal" }),
            })
            .collect();
        let now = json!({ "tab": tab, "project": project, "scenes": list, "at": at, "changed": changed.is_some(), "off": off });
        if mods::shared(NOW).as_ref() != Some(&now) {
            mods::set_shared(NOW.into(), now);
        }
        let told = changed.map(|c| (tab, c));
        if told.is_some() && told != self.fork.scenes.told {
            mods::send_command(MOD, "changed");
        }
        self.fork.scenes.told = told;
    }

    /// Marks the panes that are off screen, for mods (`hidden: true` in `panes()`).
    pub(super) fn fork_mark_hidden(&self, panes: &mut [Value]) {
        let off: HashSet<&str> = self
            .model
            .tabs()
            .flat_map(|t| {
                let on = scenes::on_screen(&t.root);
                t.root.panes().into_iter().filter(move |n| !on.iter().any(|o| o.id == n.id)).map(|n| n.id.as_str())
            })
            .collect();
        for p in panes {
            if p.get("pane").and_then(Value::as_str).is_some_and(|id| off.contains(id)) {
                p["hidden"] = json!(true);
            }
        }
    }
}

/// The scene an `index` names: its number from 1, or its name.
fn pick(list: &[Scene], index: Option<&Value>) -> Option<usize> {
    let index = index?;
    let n = index.as_u64().or_else(|| index.as_str().and_then(|s| s.trim().parse().ok()));
    match (n, index.as_str()) {
        (Some(n), _) => (n as usize).checked_sub(1).filter(|i| *i < list.len()),
        (None, Some(name)) => list.iter().position(|s| s.name.eq_ignore_ascii_case(name.trim())),
        _ => None,
    }
}

fn no_scene(list: &[Scene]) -> String {
    let names: Vec<String> = list.iter().enumerate().map(|(i, s)| format!("{} {}", i + 1, s.name)).collect();
    format!("this project's pane setups are {}", names.join(", "))
}

#[cfg(test)]
mod tests {
    // By name: `super::*` also brings gpui's `test`, which would expand into itself.
    use super::{AppWindow, Axis, Content, NOW, Node, Scene, Tab, Value, block, json, mods, scenes};
    use crate::window::fork_mods::tests::{in_own_process, running_alone};

    const HERE: &str = "window::fork_scenes::tests";

    /// Space s1 (/code/kiln), tab t1: agent a, terminal b, a diff pane d and a doc pane w, in a row.
    fn open(cx: &mut gpui::TestAppContext) -> (gpui::Entity<AppWindow>, &mut gpui::VisualTestContext) {
        let (view, cx) = crate::window::tests::open_window(cx, "unused", "", json!({ "id": "context", "type": "block", "content": { "tab": "active" } }));
        view.update_in(cx, |this, window, cx| {
            this.model.add_space("s1", "kiln", "/code/kiln", Tab::new("t1", "", "b", "term-b"));
            assert!(this.model.split("b", Axis::Row, "a", "term-a"));
            for (pane, name) in [("d", "astrolabe-diff"), ("w", "astrolabe-doc")] {
                assert!(this.model.split_with("a", Axis::Row, Node::block(pane, Content::Mod { name: name.into(), props: json!({}) })));
            }
            for t in ["term-a", "term-b"] {
                this.live.insert(t.into(), json!({ "state": "live" }));
            }
            this.model.set_word("term-a", Some("working".into()), Some("claude-code".into()), false);
            this.model.focus_pane("a");
            this.documents.entry(String::new()).or_default().available = true;
            this.sync(window, cx);
        });
        (view, cx)
    }

    /// The panes on screen but for a web page, which only a build with browser panes opens.
    fn on(this: &AppWindow) -> Vec<String> {
        let t = this.model.tab("t1").unwrap();
        scenes::on_screen(&t.root).iter().filter(|n| n.content().and_then(block::block_ref).is_none()).map(|n| n.id.clone()).collect()
    }

    fn now() -> Value {
        mods::shared(NOW).unwrap_or_default()
    }

    #[test]
    fn a_scene_moves_panes_and_ends_nothing() {
        in_own_process(HERE, "show_and_back");
    }

    #[gpui::test]
    fn show_and_back(cx: &mut gpui::TestAppContext) {
        if !running_alone("show_and_back") {
            return;
        }
        let (view, cx) = open(cx);
        view.update_in(cx, |this, window, cx| {
            assert_eq!(now()["at"], Value::Null, "no scene until one is chosen");
            assert_eq!(now()["scenes"].as_array().unwrap().len(), 3);
            let out = this.run_as("scene.show:2", Value::Null, true, window, cx);
            assert_eq!((&out["scene"], &out["missing"]), (&json!("Review"), &json!([])), "{out}");
            // The agent is first though the terminal was, and the terminal is only off screen.
            assert_eq!(on(this), ["a", "d"]);
            assert_eq!(this.model.address_of("b").as_deref(), Some("term-b"));
            assert_eq!(this.model.tab("t1").unwrap().focused.as_deref(), Some("a"));
            assert_eq!(now()["at"], "Review");
            assert!(now()["off"].as_array().unwrap().contains(&json!({ "pane": "b", "kind": "terminal" })));
            this.run_as("scene.show", json!({ "index": "write" }), false, window, cx);
            assert_eq!(on(this), ["a", "w"]);
            assert_eq!(this.run_as("scene.show:3", Value::Null, false, window, cx)["changed"], false);
            this.run_as("scene.back", Value::Null, true, window, cx);
            assert_eq!(on(this), ["a", "d"]);
            assert_eq!(now()["at"], "Review");
            for bad in ["scene.show:0", "scene.show:4", "scene.show:nothing"] {
                let out = this.run_as(bad, Value::Null, false, window, cx);
                assert!(out["error"].as_str().unwrap().contains("1 Build, 2 Review, 3 Write"), "{bad}: {out}");
            }
        });
    }

    #[test]
    fn the_keyboard_never_goes_off_screen() {
        in_own_process(HERE, "focus_comes_back");
    }

    #[gpui::test]
    fn focus_comes_back(cx: &mut gpui::TestAppContext) {
        if !running_alone("focus_comes_back") {
            return;
        }
        let (view, cx) = open(cx);
        view.update_in(cx, |this, window, cx| {
            this.run_as("scene.show:2", Value::Null, false, window, cx);
            this.run_as("pane.focus", json!({ "pane": "b" }), false, window, cx);
            assert!(on(this).contains(&"b".to_owned()));
            assert_eq!(now()["changed"], false, "a visit isn't a change to review");
            // Closing what is on screen goes to a pane on screen, and the last one brings one back.
            this.run_as("scene.show:3", Value::Null, false, window, cx);
            this.model.focus_pane("w");
            this.model.remove_pane("w");
            this.sync(window, cx);
            assert_eq!(on(this), ["a"]);
            this.model.remove_pane("a");
            this.sync(window, cx);
            assert_eq!(on(this).len(), 1, "a tab always shows a pane");
        });
    }

    #[test]
    fn a_change_waits_for_an_answer() {
        in_own_process(HERE, "review_change");
    }

    #[gpui::test]
    fn review_change(cx: &mut gpui::TestAppContext) {
        if !running_alone("review_change") {
            return;
        }
        let (view, cx) = open(cx);
        view.update_in(cx, |this, window, cx| {
            this.run_as("scene.show:1", Value::Null, false, window, cx);
            assert_eq!((on(this), now()["changed"].clone()), (vec!["a".to_owned(), "b".into()], json!(false)));
            let add = |this: &mut AppWindow, pane: &str| {
                let block = Node::block(pane, Content::Mod { name: "files".into(), props: json!({}) });
                assert!(this.model.split_with("b", Axis::Column, block));
            };
            add(this, "f");
            this.sync(window, cx);
            assert_eq!(now()["changed"], true);
            // Left without an answer, the change is still there on the way back.
            this.run_as("scene.show:3", Value::Null, false, window, cx);
            this.run_as("scene.show:1", Value::Null, false, window, cx);
            assert_eq!((on(this).len(), now()["changed"].clone()), (3, json!(true)));
            this.run_as("scene.back", Value::Null, true, window, cx);
            assert_eq!((on(this), now()["changed"].clone()), (vec!["a".to_owned(), "b".into()], json!(false)));
            // Kept, it is the scene from then on, for every tab of the project.
            this.run_as("pane.focus", json!({ "pane": "b" }), false, window, cx);
            add(this, "g");
            this.sync(window, cx);
            this.run_as("scene.keep", Value::Null, true, window, cx);
            assert_eq!(now()["changed"], false);
            let kept: Vec<Scene> = serde_json::from_value(now()["scenes"].clone()).unwrap();
            assert_eq!(kept[0].view.leaves().len(), 3);
        });
    }

    #[test]
    fn scenes_are_added_named_and_removed() {
        in_own_process(HERE, "edit_list");
    }

    #[gpui::test]
    fn edit_list(cx: &mut gpui::TestAppContext) {
        if !running_alone("edit_list") {
            return;
        }
        let (view, cx) = open(cx);
        let names = || now()["scenes"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
        view.update_in(cx, |this, window, cx| {
            let out = this.run_as("scene.new", Value::Null, true, window, cx);
            assert_eq!(out["index"], 4, "{out}");
            for name in ["scene.new", "scene.keep", "scene.back"] {
                assert!(this.run_as(name, Value::Null, false, window, cx)["error"].as_str().unwrap().contains("only the person"));
            }
            this.run_as("scene.name", json!({ "name": "  Every  pane " }), true, window, cx);
            assert_eq!(names(), ["Build", "Review", "Write", "Every pane"]);
            assert_eq!(now()["at"], "Every pane");
            this.run_as("scene.remove", json!({ "index": 1 }), true, window, cx);
            assert_eq!(names(), ["Review", "Write", "Every pane"]);
            this.run_as("scene.back", Value::Null, true, window, cx);
            assert_eq!(names(), ["Build", "Review", "Write", "Every pane"]);
            // Another project keeps its own; the same one opened again has these.
            this.model.add_space("s2", "glaze", "/code/glaze", Tab::new("t2", "", "x", "term-x"));
            this.sync(window, cx);
            assert_eq!(names(), ["Build", "Review", "Write"]);
            this.model.add_space("s3", "kiln", "/code/kiln/", Tab::new("t3", "", "y", "term-y"));
            this.sync(window, cx);
            assert_eq!(names().len(), 4);
            for _ in 0..5 {
                assert!(this.run_as("scene.new", Value::Null, true, window, cx).get("error").is_none());
            }
            assert!(this.run_as("scene.new", Value::Null, true, window, cx)["error"].as_str().unwrap().contains("9 pane setups"));
        });
    }
}
