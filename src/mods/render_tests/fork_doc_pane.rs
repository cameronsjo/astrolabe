//! FORK(astrolabe-doc): the Doc pane (`defaults/mods/astrolabe-doc`, Linear CAM-2389, screen 7):
//! the doc's path and vault, Read, Edit and Split, the outline and the notes linking in, and a
//! comment box with Send (and Approve plan on a plan) that stays shut while the agent can't take
//! a message.

use super::fork_needs_you::{astrolabe_layout, draw_with};
use super::*;

const PLAN: &str = "# Fix the refresh race\\n\\n## Problem\\n\\nTwo refreshes can run at once. See [[session-tokens]].\\n\\n## Approach\\n\\nKeep one in-flight refresh.\\n\\n## Steps\\n\\n1. Add the promise.\\n2. Cover the logout path.\\n";

/// A Doc pane showing a plan in the Work vault, tied to agent `agent` (`t1` is blocked in the
/// fixture, `t2` is done).
fn doc(cx: &mut TestAppContext, agent: &str, extra: &str) -> String {
    doc_with(cx, json!({}), agent, extra)
}

fn doc_with(cx: &mut TestAppContext, props: Value, agent: &str, extra: &str) -> String {
    cx.update(herdr_shell::init);
    let setup = format!(
        "this.error = null; this.file = '/fixture/Work/plans/auth-fix.md'; this.tabs = ['/fixture/Notes/ideas.md', this.file]; this.active = 1; this.adopt('{PLAN}'); this.root = '/fixture/Work'; this.vault = 'Work'; this.agent = '{agent}'; \
         this.linksIn = ['/fixture/Work/notes/session-tokens.md', '/fixture/Work/adr/ADR-014 token storage.md']; {extra}"
    );
    let (tree, _, _) = draw_with(cx, "mods/astrolabe-doc", props, 268, &setup, |values| {
        astrolabe_layout(values);
    });
    tree
}

#[gpui::test]
fn the_doc_pane_shows_the_path_vault_agent_views_outline_and_links_in(cx: &mut TestAppContext) {
    let tree = doc(cx, "t2", "");
    for want in [
        "doc-tab-0", "\"ideas.md\"", "doc-tab-1", "\"auth-fix.md\"", "doc-tab-close-1", "doc-tab-add", "Vault: Work · linked from Done", "doc-mode-Read", "doc-mode-Edit", "doc-mode-Split",
        "doc-outline", "\"Outline\"", "\"Fix the refresh race\"", "\"Problem\"", "\"Approach\"", "\"Steps\"",
        "\"Links in\"", "\"session-tokens\"", "\"ADR-014 token storage\"", "doc-text", "doc-approve", "\"Approve plan\"", "doc-send", "Comment to Done",
    ] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    for gone in ["doc-close", "doc-status", "Unsaved"] {
        assert!(!tree.contains(gone), "{gone}: {tree}");
    }
}

/// A blocked agent shows a prompt: the Enter that ends a message would answer it. Send and
/// Approve plan stay drawn but take no click.
#[gpui::test]
fn the_doc_pane_will_not_send_to_an_agent_on_a_prompt(cx: &mut TestAppContext) {
    let tree = doc(cx, "t1", "");
    for id in ["doc-send", "doc-approve"] {
        let chip = subtree(&tree, id).join("\n");
        assert!(chip.contains(".opacity[Number(0.45)]"), "{id} is not dimmed: {chip}");
    }
    // The same buttons for an agent that is done are not dimmed.
    let ready = doc(cx, "t2", "");
    for id in ["doc-send", "doc-approve"] {
        let chip = subtree(&ready, id).join("\n");
        assert!(!chip.contains(".opacity[Number(0.45)]"), "{id} is dimmed for a ready agent: {chip}");
    }
}

/// The lines of the subtree that opens with element id `id`, up to the next sibling at its depth.
fn subtree<'a>(tree: &'a str, id: &str) -> Vec<&'a str> {
    let lines: Vec<&str> = tree.lines().collect();
    let at = lines.iter().position(|l| l.contains(&format!("\"{id}\""))).unwrap_or_else(|| panic!("no element {id}: {tree}"));
    let indent = |l: &str| l.len() - l.trim_start().len();
    let depth = indent(lines[at]);
    let mut out = vec![lines[at]];
    out.extend(lines[at + 1..].iter().take_while(|l| indent(l) > depth));
    out
}

/// No plan, no Approve plan; with no file, the pane lists the folder's docs.
#[gpui::test]
fn the_doc_pane_offers_approve_only_on_a_plan_and_lists_docs_when_bare(cx: &mut TestAppContext) {
    let tree = doc(cx, "t2", "this.file = '/fixture/Work/notes/ideas.md';");
    assert!(!tree.contains("doc-approve"), "{tree}");
    let bare = doc(cx, "t2", "this.file = null; this.tabs = []; this.active = -1; this.folder = '/fixture/Work'; this.picker.folder = this.folder; this.picker.reads.drop(); const doc = (name, title, dir) => ({ file: `/fixture/Work/${name}`, title, where: dir, time: 1, isNew: name === 'plans/b.md' }); this.picker.docs = [doc('a.md', null, '~/Work'), doc('plans/b.md', 'Retry plan', 'plans')]; this.picker.wrote = [this.picker.docs[1]]; this.picker.folio = [{ file: '/fixture/.local/state/astrolabe/folio/one.md', title: 'Harbor brief', where: 'Brief, version 2', about: 'x', folio: true, time: 1, isNew: false }];");
    // The list set here stands: its own look, which finds nothing in the fixture, is dropped first.
    // A doc goes by its title; one with none goes by its file's name.
    for want in ["\"Open a doc\"", "This session wrote", "\"Retry plan\"", "\"plans\"", "\"New\"", "From Folio", "\"Harbor brief\"", "\"Brief, version 2\"", "astrolabe-doc/folio.svg", "All of Folio", "Changed lately", "\"a.md\"", "All 2 docs, by folder"] {
        assert!(bare.contains(want), "missing {want}: {bare}");
    }
}

/// Review reads the person's own doc back: what it points out, the note box and the button that
/// saves the notes, with the agent told only while it can take a message.
#[gpui::test]
fn the_doc_pane_reviews_the_persons_own_draft(cx: &mut TestAppContext) {
    let open = "this.adopt('# Three\\n\\nThe harbor was a testament to patience.\\n'); this.setMode('Review', cx);";
    let tree = doc(cx, "t2", open);
    for want in ["doc-mode-Review", "doc-draft-phrases", "\"Stock phrases 1\"", "\"Long sentences 0\"", "doc-draft-next", ":mark_phrases", "doc-note-on", "\"Save and tell Done\""] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    for gone in ["doc-level-Full", "\"doc-send\"", "doc-approve"] {
        assert!(!tree.contains(gone), "{gone}: {tree}");
    }
    let blocked = doc(cx, "t1", open);
    assert!(blocked.contains("\"Save notes\"") && !blocked.contains("Save and tell"), "{blocked}");
}

/// The rail button folds the outline and links-in column away; the doc keeps the width.
#[gpui::test]
fn the_doc_pane_rail_folds_away(cx: &mut TestAppContext) {
    let open = doc(cx, "t2", "");
    assert!(open.contains("doc-rail") && open.contains("doc-outline"), "{open}");
    let shut = doc(cx, "t2", "this.railOpen = false;");
    assert!(shut.contains("doc-rail"), "{shut}");
    // The second row's rail button and its zoom levels name an Outline of their own.
    let row = subtree(&shut, "doc-bar").join("\n");
    assert!(row.contains("\"Outline\""), "{row}");
    let shut = shut.replace(&row, "");
    for gone in ["doc-outline", "\"Outline\"", "\"Links in\""] {
        assert!(!shut.contains(gone), "{gone}: {shut}");
    }
    assert!(shut.contains("doc-text"), "{shut}");
    // The vault and agent line moves to the row.
    assert!(shut.contains("Vault: Work · linked from Done"), "{shut}");
}

/// A press on an outline row sends the drawn text to that heading, at every width (the narrow and
/// medium outlines close over it).
#[gpui::test]
fn the_doc_pane_outline_scrolls_to_a_heading(cx: &mut TestAppContext) {
    for layout in ["narrow", "medium", "wide"] {
        let still = doc(cx, "t2", &format!("this.layout = '{layout}'; this.railOver = true;"));
        assert!(subtree(&still, "doc-h-2").join("\n").contains("cursor_pointer"), "{layout}: {still}");
        assert!(!still.contains("scroll_to_offset"), "{layout}: nothing scrolls by itself: {still}");
        let gone = doc(cx, "t2", &format!("this.layout = '{layout}'; this.railOver = true; this.outlineOpen = true; this.goToHeading(2, cx);"));
        assert!(gone.contains("scroll_to_offset"), "{layout}: {gone}");
        assert!(!gone.contains(":open[Bool(true)]"), "{layout}: the outline menu stays open: {gone}");
        assert_eq!(gone.contains("doc-outline"), layout != "medium", "{layout}: {gone}");
    }
}

/// The + button lists the folder's docs in place of the doc; the tabs stay.
#[gpui::test]
fn the_doc_pane_plus_lists_docs_and_keeps_the_tabs(cx: &mut TestAppContext) {
    let tree = doc(cx, "t2", "this.picking = true; this.picker.reads.drop(); this.picker.docs = [{ file: '/fixture/Work/a.md', title: null, where: '~/Work', time: 1, isNew: false }];");
    for want in ["doc-tab-0", "doc-tab-1", "doc-tab-pick-close", "doc-pick", "\"a.md\""] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    for gone in ["doc-text", "doc-outline", "doc-mode-Read", "doc-tab-add"] {
        assert!(!tree.contains(gone), "{gone}: {tree}");
    }
}

/// The session's journal is the first tab, named Journal, with no close mark.
#[gpui::test]
fn the_doc_pane_pins_the_session_journal_first(cx: &mut TestAppContext) {
    let tree = doc(cx, "t2", "this.journal = '/fixture/.claude/cadence/sessions/s1/journal.md'; this.tabs = [this.journal, this.file]; this.active = 1;");
    for want in ["doc-tab-0", "\"Journal\"", "journal.svg", "doc-tab-1", "doc-tab-close-1"] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    assert!(!tree.contains("doc-tab-close-0"), "{tree}");
}

/// Front matter shows as chips above the doc, not as text in it.
#[gpui::test]
fn the_doc_pane_shows_front_matter_as_chips(cx: &mut TestAppContext) {
    let tree = doc(cx, "t2", "this.adopt('---\\nstatus: draft\\nowner: cam\\n---\\n# Title\\n\\n> [!note] Heads up\\n> body\\n');");
    for want in ["doc-props", "doc-prop-0", "\"status\"", "\"draft\"", "doc-prop-1", "\"owner\""] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    let plain = doc(cx, "t2", "");
    assert!(!plain.contains("doc-props"), "{plain}");
}

/// A right-click on a tab opens its menu: Open beside, Copy path, and Close (not on the journal).
#[gpui::test]
fn the_doc_pane_tab_menu_offers_open_beside(cx: &mut TestAppContext) {
    let tree = doc(cx, "t2", "this.menuTab = 0;");
    for want in ["doc-tab-menu-0", "\"Open beside\"", "\"Copy path\"", "doc-tab-menu-0-close"] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    assert!(tree.contains(":open[Bool(true)]"), "{tree}");
    // The menu's content is always in the tree; the popover shows it only while open.
    let shut = doc(cx, "t2", "");
    assert!(!shut.contains(":open[Bool(true)]"), "{shut}");
    let journal = doc(cx, "t2", "this.journal = '/fixture/j/journal.md'; this.tabs = [this.journal, this.file]; this.active = 1; this.menuTab = 0;");
    assert!(journal.contains("doc-tab-menu-0-beside") && !journal.contains("doc-tab-menu-0-close"), "{journal}");
}

/// The ⋯ menu's copies: markdown, formatted text and HTML source.
#[gpui::test]
fn the_doc_pane_copy_menu_offers_three_forms(cx: &mut TestAppContext) {
    let shut = doc(cx, "t2", "");
    // The menu's content is always in the tree; the popover shows it only while open.
    assert!(shut.contains("doc-more-pop") && !shut.contains(":open[Bool(true)]"), "{shut}");
    let open = doc(cx, "t2", "this.moreOpen = true;");
    for want in ["doc-copy-markdown", "\"Copy as markdown\"", "doc-copy-formatted", "\"Copy as formatted text\"", "doc-copy-html", "\"Copy as HTML source\""] {
        assert!(open.contains(want), "missing {want}: {open}");
    }
    assert!(open.contains(":open[Bool(true)]"), "{open}");
}

/// The Aa menu: code colors start on and reach the text; Edit has no such menu.
#[gpui::test]
fn the_doc_pane_aa_menu_turns_code_colors_on_and_off(cx: &mut TestAppContext) {
    let tree = doc(cx, "t2", "this.lookOpen = true;");
    for want in ["doc-look-pop", "doc-look-code", "\"Code colors\"", ":code_color[Str(\"keyword\")"] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    assert!(subtree(&tree, "doc-look-code").join("\n").contains("\"✓\""), "{tree}");
    assert!(tree.contains(":open[Bool(true)]"), "{tree}");
    let off = doc(cx, "t2", "setShared('astrolabe.doc.look', { code: false });");
    assert!(!off.contains(":code_color"), "{off}");
    assert!(!subtree(&off, "doc-look-code").join("\n").contains("\"✓\""), "{off}");
    let narrow = doc(cx, "t2", "this.layout = 'narrow';");
    assert!(!narrow.contains("doc-look-pop") && subtree(&narrow, "doc-more-pop").join("\n").contains("doc-look-code"), "{narrow}");
    let edit = doc(cx, "t2", "this.setMode('Edit', cx);");
    assert!(!edit.contains("doc-look-pop"), "{edit}");
}

/// The size row (CAM-3218): the text, its code and the source follow the size; the ends stop.
#[gpui::test]
fn the_doc_pane_text_size_follows_the_aa_menu(cx: &mut TestAppContext) {
    let start = doc(cx, "t2", "");
    assert!(subtree(&start, "doc-body")[0].contains("text_size[Number(13.0)]"), "{start}");
    assert!(start.contains(":text_part[Str(\"code\"), Str(\"size\"), Number(13.0)]"), "code follows the app's zoom too: {start}");
    assert!(subtree(&start, "doc-look-size").join("\n").contains("\"13\""), "{start}");
    let big = doc(cx, "t2", "setShared('astrolabe.doc.look', { size: 22 });");
    assert!(subtree(&big, "doc-body")[0].contains("text_size[Number(22.0)]"), "{big}");
    assert!(big.contains(":text_part[Str(\"code\"), Str(\"size\"), Number(22.0)]"), "{big}");
    let step = |tree: &str, id: &str| subtree(tree, id).join("\n").contains("cursor_pointer");
    assert!(step(&start, "doc-look-smaller") && step(&start, "doc-look-bigger"), "{start}");
    assert!(step(&big, "doc-look-smaller") && !step(&big, "doc-look-bigger"), "{big}");
    let edit = doc(cx, "t2", "setShared('astrolabe.doc.look', { size: 18 }); this.setMode('Edit', cx);");
    assert!(subtree(&edit, "doc-edit").join("\n").contains("text_size[Number(18.0)]"), "{edit}");
}

/// The styles (CAM-3517): a style reaches the text and its tile is the lit one; Customize shows
/// what the style chose, and a change to it leaves no tile lit.
#[gpui::test]
fn the_doc_pane_styles_reach_the_text(cx: &mut TestAppContext) {
    let start = doc(cx, "t2", "");
    for tile in ["Standard", "Compact", "Book", "Strong"] {
        assert!(start.contains(&format!("\"doc-look-style-{tile}\"")), "{start}");
    }
    assert!(!subtree(&start, "doc-body")[0].contains("font_family") && !start.contains("Str(\"heading"), "{start}");
    let book = doc(cx, "t2", "setShared('astrolabe.doc.look', { size: 16, font: 'Serif', line: 'Loose', table: 'Lines' });");
    let body = subtree(&book, "doc-body")[0];
    for want in ["text_size[Number(16.0)]", "font_family[Str(\"Georgia\")]", "line_height[Str(\"185%\")]"] {
        assert!(body.contains(want), "missing {want}: {body}");
    }
    assert!(book.contains(":text_part[Str(\"table\"), Str(\"lines\")"), "{book}");
    assert!(!subtree(&book, "doc-look-customize").join("\n").contains("Changed"), "{book}");
    assert!(subtree(&book, "doc-look-chat").join("\n").contains("\"✓\""), "chat follows until told not to: {book}");
    let changed = "setShared('astrolabe.doc.look', { size: 16, font: 'Serif', line: 'Loose', table: 'Lines', quote: 'Filled' });";
    let main = doc(cx, "t2", changed);
    assert!(subtree(&main, "doc-look-customize").join("\n").contains("\"Changed ›\""), "{main}");
    let page = doc(cx, "t2", &format!("this.lookPage = 'customize'; {changed}"));
    let lit = |id: &str| subtree(&page, id)[0].contains("font_semibold");
    assert!(lit("doc-look-font-Serif") && !lit("doc-look-font-Geist") && lit("doc-look-quote-Filled"), "{page}");
    assert!(page.contains("doc-look-reset") && !page.contains("doc-look-styles"), "{page}");
}

/// Word colors start off, and only the picked kinds reach the text.
#[gpui::test]
fn the_doc_pane_aa_menu_colors_the_kinds_picked(cx: &mut TestAppContext) {
    let off = doc(cx, "t2", "");
    assert!(!off.contains(":word_color"), "{off}");
    assert!(subtree(&off, "doc-look-word-page").join("\n").contains("\"Off ›\"") && !off.contains("doc-look-noun"), "{off}");
    let on = doc(cx, "t2", "this.lookPage = 'words'; setShared('astrolabe.doc.look', { words: true, kinds: ['verb', 'noun'] });");
    for want in [":word_color[Str(\"noun\")", ":word_color[Str(\"verb\")"] {
        assert!(on.contains(want), "missing {want}: {on}");
    }
    assert!(!on.contains(":word_color[Str(\"adverb\")"), "{on}");
    assert!(subtree(&on, "doc-look-noun").join("\n").contains("\"✓\"") && !subtree(&on, "doc-look-adverb").join("\n").contains("\"✓\""), "{on}");
}

/// Stock phrases start plain; the menu's row underlines them.
#[gpui::test]
fn the_doc_pane_aa_menu_underlines_stock_phrases(cx: &mut TestAppContext) {
    let off = doc(cx, "t2", "");
    assert!(off.contains("\"Underline stock phrases\"") && !off.contains(":mark_phrases"), "{off}");
    let on = doc(cx, "t2", "setShared('astrolabe.doc.look', { stock: true });");
    assert!(on.contains(":mark_phrases[Str(\"") && !on.contains(":word_color"), "{on}");
    assert!(subtree(&on, "doc-look-stock").join("\n").contains("\"✓\""), "{on}");
}

/// Narrow (CAM-3211): the rail folds into the outline menu, the tabs into one switcher, the view
/// and the rest under ⋯; the comment box is one row with ↑, and Approve plan gets a
/// line of its own.
#[gpui::test]
fn the_doc_pane_folds_its_rail_and_row_when_narrow(cx: &mut TestAppContext) {
    let tree = doc(cx, "t2", "this.layout = 'narrow';");
    for want in [
        "doc-outline-pop", "doc-rail", "doc-tab-switch", "\"auth-fix.md\"", "doc-tab-list", "doc-tab-add", "\"Open another doc\"",
        "doc-more-pop", "doc-more-mode-Read", "doc-more-mode-Edit", "doc-more-beside", "doc-more-path", "doc-copy-markdown", "doc-send", "\"↑\"", "doc-approve", "\"Approve plan\"",
    ] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    // The outline sits in its menu, never docked beside the doc; the wide row's links are gone.
    assert!(subtree(&tree, "doc-outline-pop").join("\n").contains("\"Fix the refresh race\""), "{tree}");
    for gone in ["doc-modes", "\"Send\""] {
        assert!(!tree.contains(gone), "{gone}: {tree}");
    }
    assert!(!tree.contains(":open[Bool(true)]"), "no menu opens by itself: {tree}");
}

/// The comment box names the highlighted words it will quote, with a ✕ to let them go, at every
/// width; with nothing highlighted there is no ✕.
#[gpui::test]
fn the_doc_pane_names_the_highlight_a_comment_quotes(cx: &mut TestAppContext) {
    for layout in ["narrow", "medium", "wide"] {
        let none = doc(cx, "t2", &format!("this.layout = '{layout}';"));
        assert!(!none.contains("doc-comment-off"), "{layout}: {none}");
        let tree = doc(cx, "t2", &format!("this.layout = '{layout}'; this.selected({{ text: 'the refresh\\nrace', range: {{ start: 4, end: 20 }} }}, cx); this.selected(null, cx);"));
        assert!(tree.contains("· on “the refresh race”") && tree.contains("doc-comment-off"), "{layout}: {tree}");
    }
}

/// Narrow keeps Unsaved as a dot on the switcher, not a word in the row.
#[gpui::test]
fn the_doc_pane_marks_unsaved_with_a_dot_when_narrow(cx: &mut TestAppContext) {
    let tree = doc(cx, "t2", "this.layout = 'narrow'; this.dirty = true;");
    assert!(tree.contains("doc-unsaved-dot"), "{tree}");
    let wide = doc(cx, "t2", "this.dirty = true;");
    assert!(wide.contains("\"Unsaved\"") && !wide.contains("doc-unsaved-dot"), "{wide}");
}

/// Medium: the rail never docks; the rail button opens it over the text instead.
#[gpui::test]
fn the_doc_pane_opens_its_rail_over_the_text_when_medium(cx: &mut TestAppContext) {
    let shut = doc(cx, "t2", "this.layout = 'medium';");
    assert!(shut.contains("doc-rail") && shut.contains("doc-mode-Read") && !shut.contains("doc-outline"), "{shut}");
    let over = doc(cx, "t2", "this.layout = 'medium'; this.railOver = true;");
    let rail = subtree(&over, "doc-outline").join("\n");
    assert!(rail.contains(".absolute") && rail.contains("Vault: Work · linked from Done"), "{rail}");
}

/// Split shows Read while there's no room for it, and is offered dimmed with the reason.
#[gpui::test]
fn the_doc_pane_folds_split_to_read_without_room(cx: &mut TestAppContext) {
    let tree = doc(cx, "t2", "this.layout = 'medium'; this.splitRoom = false; this.mode = 'Split'; this.editor = this.makeEditor();");
    let split = subtree(&tree, "doc-mode-Split").join("\n");
    assert!(split.contains(".opacity[Number(0.45)]") && split.contains("Split needs a wider pane"), "{split}");
    let read = subtree(&tree, "doc-mode-Read").join("\n");
    assert!(read.contains(".bg["), "Read shows as the current view: {read}");
    assert!(tree.contains("doc-text") && !tree.contains("doc-edit"), "{tree}");
    // With room, the same pane draws Split: the editor and the drawing side by side.
    let room = doc(cx, "t2", "this.layout = 'medium'; this.mode = 'Split'; this.editor = this.makeEditor();");
    assert!(room.contains("doc-edit") && room.contains("doc-text"), "{room}");
}

/// Wide caps the text column so lines stay readable.
#[gpui::test]
fn the_doc_pane_caps_the_text_column_when_wide(cx: &mut TestAppContext) {
    let tree = doc(cx, "t2", "");
    assert!(subtree(&tree, "doc-read").join("\n").contains(".max_w[Number(680"), "{tree}");
    let narrow = doc(cx, "t2", "this.layout = 'narrow';");
    assert!(!subtree(&narrow, "doc-read").join("\n").contains(".max_w["), "{narrow}");
}

/// A pane opened on a review item. The host stand-ins read nothing, so the setup drops the read
/// `init` began (`reads`) and gives the item its state and hash.
/// A doc an agent changed since it was last read: a strip counts the changes, and Show changes lists
/// the old text over the new. Edit shows neither.
#[gpui::test]
fn the_doc_pane_shows_what_changed_since_it_was_read(cx: &mut TestAppContext) {
    let setup = "this.marks = this.newMarks(this.file); this.marks.read = { text: this.text.replace('logout', 'login') }; this.marks.compare(this.text, this.plain);";
    let read = doc(cx, "t2", setup);
    for want in ["\"doc-marks\"", "\"1 change\"", "\"since you last read\"", "doc-marks-next", "\"Show changes\"", "\"Mark read\"", "doc-text"] {
        assert!(read.contains(want), "missing {want}: {read}");
    }
    let list = doc(cx, "t2", &format!("{setup} this.marks.showing = true;"));
    for want in ["doc-changes", "\"Show doc\"", "\"2. Cover the login path.\"", "\"2. Cover the logout path.\""] {
        assert!(list.contains(want), "missing {want}: {list}");
    }
    assert!(!list.contains("doc-text") && !list.contains("doc-marks-next"), "{list}");
    let unread = doc(cx, "t2", "this.marks = this.newMarks(this.file);");
    assert!(!unread.contains("\"doc-marks\""), "{unread}");
}

fn review(cx: &mut TestAppContext, extra: &str) -> String {
    let props = json!({ "file": "/fixture/Work/plans/auth-fix.md", "untrusted": true, "review_dir": "/fixture/r", "review_id": "plan-1", "agent": "t2" });
    doc_with(cx, props, "t2", &format!("this.reads++; this.review.state = 'open'; this.review.sha = 'abc'; {extra}"))
}

/// A review item: the strip, one box for notes, and the answer buttons in place of the comment box
/// and the view links.
#[gpui::test]
fn the_doc_pane_answers_a_review_item(cx: &mut TestAppContext) {
    let tree = review(cx, "");
    for want in ["\"doc-review\"", "Waiting for your answer", "just now", "doc-review-foot", "doc-note-on", "doc-review-back", "\"Keep planning\"", "doc-review-go", "\"Approve\"", "doc-mode-Read", "doc-mode-Source"] {
        assert!(tree.contains(want), "missing {want}: {tree}");
    }
    let source = review(cx, "this.setMode('Source', { notify() {} });");
    assert!(source.contains("doc-text") && source.contains("doc-review-go"), "{source}");
    for gone in ["doc-foot", "doc-send", "\"Approve plan\"", "doc-mode-Edit", "doc-note-0"] {
        assert!(!tree.contains(gone), "{gone}: {tree}");
    }
    let notes = review(cx, "this.review.notes = [{ quote: 'Two refreshes', text: 'Say which.', range: { start: 34, end: 47 } }, { text: 'Smaller steps.' }]; this.layout = 'narrow';");
    for want in ["doc-note-0", "\"“Two refreshes”\"", "\"Say which.\"", "doc-note-drop-1", "\"Approve with 2 notes\"", "\"Send feedback\""] {
        assert!(notes.contains(want), "missing {want}: {notes}");
    }
    let sent = review(cx, "this.review.state = 'answered'; this.review.choice = 'approve'; this.review.sent = 2;");
    assert!(sent.contains("Approved · 2 notes") && !sent.contains("doc-review-foot"), "{sent}");
    // Another tab in the same pane is a plain doc.
    let other = review(cx, "this.file = '/fixture/Notes/ideas.md'; this.active = 0;");
    assert!(!other.contains("\"doc-review\"") && other.contains("doc-foot"), "{other}");
}

/// A revised plan: the strip counts what changed, and Show changes lists it with the notes sent before.
#[gpui::test]
fn the_doc_pane_shows_what_changed_in_a_revised_plan(cx: &mut TestAppContext) {
    // The stand-ins read no files, so the pane doesn't look up or store what was read.
    let setup = "this.review.remember = async () => {}; this.review.text = '# P\\n\\nRetry once.\\n'; this.review.setBefore({ id: 'plan-0', text: '# P\\n\\nRetry three times.\\n', notes: [{ quote: 'three times', text: 'Once is enough.' }] });";
    let read = review(cx, setup);
    for want in ["Revised plan", "1 change since you read it", "\"Show changes\"", "doc-text"] {
        assert!(read.contains(want), "missing {want}: {read}");
    }
    let changes = review(cx, &format!("{setup} this.review.showing = true;"));
    for want in ["doc-changes", "\"Show plan\"", "\"Once is enough.\"", "\"changed\"", "\"Retry three times.\"", "\"Retry once.\"", "doc-review-go"] {
        assert!(changes.contains(want), "missing {want}: {changes}");
    }
    assert!(!changes.contains("doc-text"), "{changes}");
}
