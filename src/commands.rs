//! Every command the app runs, defined once. Keys, menus, mods and
//! `herdr-app do` all run these; key checks, `herdr-app commands` and the docs come
//! from this list. Mods' own commands are `<mod>.<command>`.

use serde_json::{Value, json};

pub struct Arg {
    pub name: &'static str,
    pub required: bool,
}

pub struct Command {
    pub name: &'static str,
    pub args: &'static [Arg],
    pub about: &'static str,
}

const fn req(name: &'static str) -> Arg {
    Arg { name, required: true }
}

const fn opt(name: &'static str) -> Arg {
    Arg { name, required: false }
}

const fn cmd(name: &'static str, args: &'static [Arg], about: &'static str) -> Command {
    Command { name, args, about }
}

pub const COMMANDS: &[Command] = &[
    // What exists.
    cmd("space.new", &[opt("name"), opt("folder"), opt("tab"), opt("argv"), opt("task"), opt("machine"), opt("focus")],
        "Make a space: its name (default: none, so it's called after where its first terminal is), the folder its terminals start in (default: the focused terminal's), its first tab's name (default: none, so it's called by its number), optionally an agent (argv) and its first message (task), and the machine it lives on (`hc machine ls`; default the focused space's machine for keys and clicks, this computer for scripts; empty string: this computer; its terminals start in that machine's home unless folder). It is shown at once; focus false keeps the shown space and tab (with no space shown, the new space is shown)."),
    cmd("space.close", &[opt("id"), opt("confirmed")], "Close a space and end its terminals (asks first unless confirmed). When the person answers that question, the space is held instead: its terminals keep running for `hold_close_s` (default 10 minutes) and `held.reopen` brings it back; then they end. A close passing confirmed: true ends them now."), // FORK(held-close): held, not ended, for a person
    cmd("space.rename", &[opt("id"), opt("name")], "Rename a space (asks the person when no name; an empty name: called after where its first terminal is again)."),
    cmd("space.move", &[req("id"), req("index")], "Move a space to a position (1 = first)."),
    // FORK(caller): note caller-pane default for tab.new, pane.split, terminal.open, terminal.keep, browser.open.
    cmd("tab.new", &[opt("name"), opt("space"), opt("folder"), opt("argv"), opt("task"), opt("mod"), opt("props"), opt("focus")],
        "Make a tab in a space (default: the caller's space when run via `herdr-app do` from a Herdr terminal, else the selected one; name default: none, so it's called by its number) with a terminal in folder (default: the focused terminal's), optionally an agent (argv) and its first message (task); or with a mod as its only pane (`mod`, its `props`: a file, a board). It is shown at once; focus false adds it last in its space and keeps the shown space and the target space's selected tab. With no space open, a person's new tab starts a space (as space.new)."),
    cmd("tab.close", &[opt("id"), opt("confirmed"), opt("quiet")], "Close a tab; end its terminals. Closed by the person (a key, a click, a menu) without confirmed: true, the tab is held instead: its terminals keep running for `hold_close_s` (default 10 minutes) and `held.reopen` brings it back; then they end. `quiet: true` holds it with no notice. Agents and scripts, and any close passing confirmed: true, end them now."), // FORK(held-close): held, not ended, for a person
    cmd("tab.rename", &[opt("id"), opt("name")], "Rename a tab (asks the person when no name; an empty name: called by its number again)."),
    cmd("tab.move", &[opt("id"), opt("index"), opt("by")], "Move a tab (the active one if no id) to a position in its space (1 = first), or `by` places left (-) or right (+), wrapping."),
    // FORK(spaces): run by src/window/fork_spaces.rs.
    cmd("tab.move_to_space", &[req("space"), opt("id"), opt("index")], "Move a tab to another space. Moves a tab (the active one if no id) with its panes and terminals to another space on the same machine, at a position (1 = first; default: last). Moving a space's last tab takes the space away; its terminals keep running. A shown tab stays shown."),
    cmd("space.merge", &[req("into"), opt("id")], "Move every tab of a space (default: the shown one) to the end of another space on the same machine, in order, and take the emptied space away; its terminals keep running."),
    // FORK(arrange): run by src/window/fork_arrange.rs.
    cmd("tab.arrange", &[req("how"), opt("id"), opt("from")], "Arrange a tab's panes. `how` \"side-by-side\" puts every pane of a tab (the shown one if no id) in one row of equal widths, in their current order. \"equal\" evens out its splits and moves no pane: three columns are thirds however they were split. Refused for a tab with a stacked group; the zoom is cleared; focus and pane ids stay. With `from`, another tab's id, that tab joins this one instead: its panes go to the right of this tab's, both keep their shape, and its terminals keep running. `how` \"apart\" with the same `from` undoes that, for the last 40 joins, until the app restarts."),
    // FORK(scenes): run by src/window/fork_scenes.rs.
    cmd("scene.show", &[req("index"), opt("tab")], "Show a project's scene. That is a saved arrangement of a tab's panes; on screen it is called a pane setup. `index` is its number (1 to 9) or its name; `tab` defaults to the caller's tab when run via `herdr-app do` from a Herdr terminal, else the shown one. The agent stays where it is, the panes beside it change, and nothing closes: what a scene leaves out goes off screen and keeps running (`panes` in `herdr-app ls` say `hidden`). A pane it has and the tab hasn't is opened; `missing` names what couldn't be."),
    cmd("scene.keep", &[opt("tab")], "Save changes to this scene. The tab's panes as they are now become the scene it shows (with none shown: a new scene). Refused on the control socket."),
    cmd("scene.new", &[opt("name"), opt("tab")], "Save a new scene. The tab's panes as they are now, under the project's next number (at most 9). No name: named after what is beside the agent. Refused on the control socket."),
    cmd("scene.back", &[opt("tab")], "Undo the last scene step. A scene just removed comes back; else the changes to this scene since it was saved go; else the arrangement before the last switch returns. Refused on the control socket."),
    cmd("scene.name", &[req("name"), opt("index"), opt("tab")], "Name a scene (default: the one shown), in at most 32 characters. Refused on the control socket."),
    cmd("scene.remove", &[req("index"), opt("tab")], "Remove a scene from its project. Its panes stay as they are; `scene.back` brings it back. A project's only scene stays. Refused on the control socket."),
    // FORK(say): run by src/window/fork_say.rs.
    cmd("voice.listen", &[req("on"), opt("ear"), opt("words")], "Turn the microphone on or off for the bar you talk to. What is said goes to the astrolabe-say mod as `<ear>:heard:<words>`, `ear` being a number the bar makes up each time; `words` are names it may hear. macOS only, on this Mac's own speech recognition. Refused on the control socket."),
    // FORK(astrolabe-session): run by src/window/fork_session.rs.
    cmd("session.flip", &[opt("pane"), opt("session")], "Flip to Chat or back. Its terminal and its native Astrolabe session view (`astrolabe-session`) take each other's place (default: the focused pane)."),
    cmd("session.start", &[req("harness"), req("folder"), opt("model"), opt("permission_mode"), opt("preset"), opt("space_id"), opt("allow_folder")], "Start a Chat in a folder. Starts a new local Astrolabe relay session (`claude-code`, `pi`, `codex` or `acp`) in a new Chat (`astrolabe-session`) tab. `allow_folder` is the key of the app's own \"Allow chats in ...?\" question, sent when the person allows it. Palette-only: refused on the control socket and from other mods."), // FORK(astrolabe-session)
    cmd("pane.split", &[req("direction"), opt("pane"), opt("argv"), opt("mod"), opt("props")], "Split a pane (default: the caller's pane when run via `herdr-app do` from a Herdr terminal, else the focused one) \"right\" or \"down\" with a new terminal, or with a mod (`mod`, its `props`) beside it."),
    cmd("pane.close", &[opt("pane")], "Close a pane and end its terminal."),
    cmd("terminal.open", &[opt("argv"), opt("folder"), opt("place"), opt("name")], "Start a terminal: as a new tab (place \"tab\", default) in the caller's space (when run via `herdr-app do` from a Herdr terminal) or the selected space, or \"right\"/\"down\" of the caller's or focused pane."),
    cmd("terminal.keep", &[req("terminal"), opt("place")], "Give a running terminal without a pane (a sub-agent) a pane: a new tab, or \"right\"/\"down\" of the caller's pane (when run via `herdr-app do` from a Herdr terminal) or the focused pane."),
    cmd("terminal.park", &[req("terminal")], "Take a terminal's pane away and disable core keep; it keeps running (a sub-agent shows under its parent again)."),
    cmd("terminal.right_click", &[req("to"), opt("terminal")], "Where right-clicks in a terminal (default: the focused one) go when its program takes the mouse: \"program\" or \"menu\" (Herdr's, the default). Shift+right-click is always the menu."),
    cmd("terminal.pin", &[req("terminal"), req("pinned")], "Pin an agent to the top of the agent lists (pinned true) or unpin it (false). Pins are kept with the terminal, so every Herdr client shows them, and end with it."),
    cmd("terminal.kill", &[req("terminal")], "End a terminal and its sub-agents. Spare branches whose first sub-agent has a pane or a herdr.space label. Core still applies parent-lifetime rules."),
    // FORK(browser): browser commands, run by src/window/fork_browser.rs (to `browser.agent_access`).
    cmd("browser.open", &[req("url"), opt("place"), opt("pane"), opt("profile"), opt("chrome"), opt("focus")],
        "Open a web page. It (http, https or about:blank) goes in a browser pane (macOS builds with the browser feature): \"right\" (default) or \"down\" of a pane (default: the caller's pane when run via `herdr-app do` from a Herdr terminal, else the focused one), or as a new \"tab\" in its space. When opening a \"tab\" in the caller's space while another space is shown, `focus` defaults to false; otherwise true. Beside a pane, `focus` false leaves the keyboard where it is. profile \"agent\": a separate test profile, the only kind an agent can drive once the person allows it; from a mod or a key, also a name or id from settings.json's browser.profiles. chrome \"full\" (default); \"none\" (chromeless) is refused until a shipped surface needs it, and always with the person profile. Says its browser id and pane."),
    // FORK(browser-profiles)
    cmd("browser.new_profile", &[req("name"), opt("browser")],
        "Add a browser profile to settings.json's browser.profiles (a name of at most 24 characters; one already listed is used as it is) and open a browser's page (default: the focused browser) in it, as browser.switch_profile does. A new profile is signed out everywhere. Refused on the control socket."),
    cmd("browser.switch_profile", &[req("profile"), opt("browser"), opt("beside")],
        "Open a browser's page (default: the focused browser) at the same address in another of the person's browser profiles, each with its own logins: a name or id from settings.json's browser.profiles, or \"person\" for Personal. The old page stays open for 8 seconds, so browser.undo_profile brings it back as it was. beside true keeps this page and opens the other as a page beside it instead. WebKit engine on macOS 14 or later; refused on agent-profile pages. Says the new browser id. Refused on the control socket."),
    cmd("browser.undo_profile", &[opt("browser")],
        "Undo a profile switch. Within 8 seconds of browser.switch_profile, the page this browser (default: the focused one) replaced comes back with what was typed in it. Refused on the control socket."),
    cmd("browser.rename_profile", &[req("profile"), req("name")],
        "Rename a browser profile (a name or id from settings.json's browser.profiles) to a name of at most 24 characters. Its sign-ins stay. Refused on the control socket."),
    cmd("browser.sign_out_profile", &[req("profile")],
        "Sign one browser profile (a name or id, or \"person\" for Personal) out of every site: removes all its website data for good, then loads its open pages again. Asks nothing. Refused on the control socket."),
    cmd("browser.delete_profile", &[req("profile")],
        "Delete a browser profile (a name or id) for good: closes its pages, takes it off settings.json's browser.profiles and removes its website data. Asks nothing. Personal can't be deleted. Refused on the control socket."),
    cmd("browser.count_profile_data", &[], "Count the sites with saved data in each browser profile, for Settings > Browser (the shared value browser.profile_data). Refused on the control socket."),
    cmd("browser.open_link", &[req("url")], "Open a web link (http or https) where the person's link rules say (Settings > Browser): a browser pane or the default web browser. What $BROWSER runs in Herdr's terminals; the calling terminal's space gets the pane. To open a browser pane whatever the rules say, use browser.open."), // FORK(browser-links)
    cmd("browser.navigate", &[req("browser"), req("url"), opt("quiet")], "Show another page in a browser (an id from `herdr-app ls`). quiet: accepted so a batch run can pass it to every browser command; navigating shows no toast."),
    cmd("browser.back", &[req("browser")], "Go back a page in a browser."),
    cmd("browser.forward", &[req("browser")], "Go forward a page in a browser."),
    cmd("browser.reload", &[req("browser")], "Reload a browser's page."),
    cmd("browser.close", &[req("browser")], "Close a browser and its pane. In a pane with several pages, only that page."),
    // FORK(browser-tabs): the pages of one browser pane.
    cmd("browser.page_new", &[opt("url"), opt("pane"), opt("browser"), opt("focus")],
        "Open another page. It goes in a browser pane; default: the focused browser's pane, right of `browser` or of the page on screen, with that page's profile. No url: a blank page. focus false opens it without showing it. An agent-profile pane holds one page. Says its browser id."),
    cmd("browser.page_show", &[req("browser")], "Show a page of a browser pane."),
    cmd("browser.page_close", &[opt("browser")], "Close a page of a browser pane. No browser (not from the control socket): the page on screen in the focused pane, or the tab when it is the pane's only page."),
    cmd("browser.page_reopen", &[opt("pane"), opt("closed")], "Reopen a closed page. The page last closed in a browser pane (default: the focused one), or the one whose id was closed."),
    cmd("browser.page_move", &[req("browser"), req("index")], "Move a page in its pane's strip. Index 0 is the first."),
    cmd("browser.page_to_tab", &[req("browser"), opt("focus")], "Move a page to its own tab. The page keeps running."),
    cmd("browser.page_next", &[opt("by"), opt("pane")], "Show a browser pane's next page (by -1: the previous). A pane with one page: the next tab."),
    cmd("browser.agent_browser_setup", &[], "Set up agent-browser. Adds Herdr's provider to its user config (~/.agent-browser/config.json), so a terminal that started before this Herdr can drive a browser pane with: agent-browser -p herdr --session herdr-$HC_TERMINAL_ID. Other plugins and settings in the file are kept."),
    cmd("browser.open_external", &[opt("browser")], "Open a browser's page (default: the focused browser) in the default web browser: the page's own address, http or https only. For sign-ins Herdr's browser can't do, such as passkeys."),
    cmd("browser.copy_url", &[], "Copy the focused browser pane's page address to the clipboard, whole. Only from its key (cmd-shift-c while a page has the keyboard) or the palette. The control socket and another mod's plain run() are refused: a guard against accidents, not against a mod that replaces a shared builtin (docs/browser-prototype.md, the copy's R3)."),
    cmd("browser.devtools", &[req("browser"), opt("open"), opt("quiet")], "Open or close a browser's web inspector (no open: toggle): Chromium's DevTools window on the CEF engine; on the WebKit engine the page becomes inspectable from Safari's Develop menu, and a toast says so (quiet true: only the reply's note)."),
    cmd("browser.zoom", &[opt("step"), opt("browser"), opt("level")],
        "Zoom a browser's page (default: the focused browser): step \"in\" or \"out\" along Chromium's steps (25% to 500%), \"reset\" to 100%, or level, a percent from 25 to 500. The CEF engine keeps one zoom per host name (all its ports) in each profile, saved across restarts, so other pages on that host follow; the WebKit engine keeps it per pane. A number alone (browser.zoom:125) is a level. Says the zoom now, in percent."),
    cmd("browser.viewport", &[opt("preset"), opt("browser"), opt("width"), opt("height"), opt("mobile")],
        "Set a browser page's screen size. Default: the focused browser. Lays it out at preset \"phone\" (390x844), \"tablet\" (820x1180), both mobile with touch, or \"fit\" (the pane's own size again); or width and height in pixels, with mobile true or false. A size bigger than the pane is shrunk to fit it. The WebKit engine sets the size only: no mobile, touch or pixel ratio."),
    // FORK(browser): native find-in-page on WebKit.
    cmd("browser.find", &[opt("pane"), opt("browser"), opt("query"), opt("backwards"), opt("case_sensitive"), opt("clear")],
        "Find text in a browser's page. WebKit engine only (not CEF; default: the focused browser, or the browser in `pane`). Set `backwards` to search upward, `case_sensitive` to match case, or `clear` (or an empty `query`) to clear the selection."),
    // FORK(browser): WebExtension toolbar action + native popover on WebKit (person profile only).
    cmd("browser.extension_action", &[opt("pane"), opt("browser"), opt("extension")],
        "Press a browser extension's button. Invokes its toolbar action (and opens its native popover, if it has one) on a person-profile WebKit browser pane (default: the focused browser, or the browser in `pane`). Optional `extension` selects a loaded extension by id or display name (default: the first loaded extension). Refused on agent-profile panes."),
    // FORK(browser): native print dialog on WebKit (person profile only).
    cmd("browser.print", &[opt("pane"), opt("browser")],
        "Open a page's print dialog. The macOS one, for a person-profile WebKit browser pane (unsupported on CEF; default: the focused browser, or the browser in `pane`). Refused on agent-profile panes."),
    // FORK(browser): the page as markdown on the clipboard (CAM-2836).
    cmd("browser.markdown", &[opt("pane"), opt("browser"), opt("scope"), opt("to"), opt("path"), opt("project"), opt("grant"), opt("shown"), opt("quiet")],
        "Read a page as markdown. A browser's page with front matter (title, address, date), on the WebKit engine (default: the focused browser, or the browser in `pane`). scope \"main\" (default: the article, without the page's nav, footers and ads), \"page\" (everything visible) or \"selection\". to \"copy\" (default: the clipboard), \"file\" (a new file in settings.json's browser.clips_folder, default ~/Documents/Clips, or at `path`), \"doc\" (that file, opened in the Doc pane beside the page) or \"agent\" (that file, handed to a new agent in a projects.json project: `project`, `grant` and `shown` as the markdown menu's project row gives them; astrolabe-projects starts it; never on the control socket). `path` (only with to \"file\" or \"doc\"): an absolute or ~/… path ending in .md or .markdown; never overwrites an existing file. Over the control socket, waits for completion and returns `path` (for file/doc), `words`, and `truncated`. A toast says how many words; quiet true skips it for a batch run (an error still shows). The control socket converts only agent-profile (test) pages."),
    cmd("browser.agent_access", &[req("browser"), req("on")],
        "Turn agent access off. With on: false, a browser's agent's connection ends and the page reopens. Turning it on is only for the person: \"Allow agent…\" in an agent-profile browser's header opens a macOS dialog, and only its Allow turns it on; this command refuses on: true."),
    // What you see.
    cmd("space.select", &[opt("index"), opt("id")], "Show a space (by position or id)."),
    cmd("space.next", &[], "Show the next space."),
    cmd("space.prev", &[], "Show the previous space."),
    cmd("tab.select", &[opt("index"), opt("id")], "Show a tab (by position in the space, or id)."),
    cmd("tab.settle", &[opt("id")], "Put a tab away on this screen (default: the shown one): out of the lists, still running. It comes back when shown or when an agent in it needs you."),
    cmd("tab.unsettle", &[opt("id")], "Bring a settled tab back to the lists."),
    cmd("tab.next", &[], "Show the next tab."),
    cmd("tab.prev", &[], "Show the previous tab."),
    cmd("pane.zoom", &[opt("pane")], "Show only this pane of its tab, or all again."),
    cmd("pane.rename", &[opt("pane"), opt("name")], "Name a pane (default: the focused one; asks the person when no name; an empty name: unnamed again)."),
    cmd("pane.focus", &[opt("pane"), opt("terminal")], "Focus a pane (or the pane showing a terminal)."),
    cmd("pane.go", &[req("direction")], "Focus the pane or focusable mod to the \"left\", \"right\", \"up\" or \"down\"."),
    cmd("pane.resize", &[req("direction"), opt("pane"), opt("px")], "Move the border of a pane (default: the focused one) \"left\", \"right\", \"up\" or \"down\" by px (default 40), like dragging the divider."),
    cmd("pane.swap", &[opt("direction"), opt("pane"), opt("target")], "Swap a pane (default: the focused one) with its neighbor in a direction, or with another pane of its tab (target). Give exactly one of direction or target."),
    // FORK(astrolabe-actions): run by src/window/fork_stop.rs.
    cmd("pane.stop", &[], "Stop what the focused pane is doing: a run with a Stop button, or a Chat's agent, which also denies what it asked for. Never touches a terminal. Refused on the control socket."),
    // FORK(text-menu): run by src/window/fork_rows.rs.
    cmd("pane.menu", &[req("copy"), req("items"), opt("token"), opt("row")], "Open the app's right-click menu for a row of a mod's pane. A mod calls it through `rowkeys.js`: `copy` is its copyId(), `items` a list of {label, key?, off?, ends?} with null for a line, and the choice comes back as the command `row-pick`. Refused on the control socket."),
    cmd("pane.atmosphere", &[req("preset"), opt("pane"), opt("seconds")], "Glass atmosphere over a pane. Draws a pass-through particle overlay (\"embers\", \"shimmer\", \"frost\", \"snow\" or \"off\") over `pane` (default: the caller's or focused one, or \"all\" with \"off\") for `seconds` (0.5 to 120). Sweeps clear when you type or leave the window, and skips animation with Reduce motion on."), // FORK(atmosphere)
    cmd("terminal.peek", &[req("terminal")], "Peek at a running terminal over the tab, with keep-as-tab and close controls."),
    cmd("terminal.show", &[opt("terminal"), opt("pane")], "Show a terminal in a pane for now, in place of its own (no terminal: back)."),
    cmd("terminal.select_all", &[opt("terminal")], "Select a terminal's whole screen and scrollback (default: the focused one), ready to copy. On the alternate screen, select only that screen."),
    cmd("terminal.select", &[opt("terminal"), opt("at"), opt("to"), opt("mode")], "Start a terminal selection (default: the focused one), replacing the old selection. at defaults to \"cursor\" or takes {row, col}: zero-based cells, rows from the top of the history including the active screen. mode is \"cell\" (default), \"word\" or \"line\" (like double/triple click). With to: {row, col}, the endpoints are exact and the view follows to. Line mode with to selects whole screen rows. Mods read the inclusive endpoints from focused().selection or terminals(); selection.end is the moving end."),
    cmd("terminal.adjust_selection", &[opt("terminal"), req("direction")], "Move the selection's moving end: left, right, up, down, page_up, page_down, home, end, line_start or line_end. The view follows the moving end. Fails if there is no selection. Defaults to the focused terminal."),
    cmd("terminal.clear_selection", &[opt("terminal")], "Clear a terminal's selection (default: the focused one)."),
    // FORK(text-menu): `terminal` on copy, paste and search, for the terminal's right-click menu.
    cmd("terminal.copy", &[opt("terminal")], "Copy the focused terminal's selection. `terminal`: that one's instead. With nothing selected, that key goes to the program."),
    cmd("terminal.scroll", &[opt("lines"), opt("pages"), opt("to"), opt("terminal")], "Scroll a terminal's view of its history (default: the focused one). Give exactly one of: lines (a whole number; negative goes up, toward history), pages (a number, fractions allowed; one page is the terminal's rows), to: \"top\" (oldest history) or \"bottom\" (the live screen). This scrolls Herdr's view, not the program."),
    cmd("terminal.send_key", &[req("keys"), opt("terminal")], "Send one key in keys.json syntax, such as ctrl-b, to a terminal (default: the focused one). It uses the program's current keyboard mode and goes through the same connection as typing. The terminal must have a view."),
    cmd("terminal.paste", &[opt("terminal")], "Paste into the focused terminal (copied files as if dropped; an image alone as terminal.paste_image pastes it). `terminal`: into that one instead."),
    cmd("terminal.put_path", &[req("path"), req("pane"), opt("on")], "Type a file's path, or a list of them, at the prompt of the terminal a pane shows, quoted for its shell, without Enter, and focus it; in a Chat pane, as mentions in its message. `on` is the path's machine, null for this one, and must be the terminal's. Refused on the control socket."), // FORK(text-menu)
    cmd("terminal.paste_image", &[], "Ctrl+V: the clipboard's image as a file on the focused terminal's machine, when that's another one; on Windows, paste clipboard text; otherwise Ctrl+V goes to the terminal."),
    cmd("terminal.search", &[opt("terminal")], "Search the focused terminal's screen and scrollback; the find bar and query stay with that terminal. `terminal`: search that one instead."),
    // FORK(held-close): run by src/window/fork_held.rs.
    cmd("held.reopen", &[opt("id"), opt("ids")], "Reopen a closed space or tab that is still held (its tab tree and terminals, same addresses), or every hold in `ids`. No id: the newest; the person gets a list when several are held. `herdr-app ls` lists them under `held`."),
    cmd("tab.end", &[req("ids")], "Close the person's tabs together, after a dialog of a mod's own asked them: `ids` is a list of tab ids. They are held as `tab.close` holds one, a space losing every tab goes whole, and one toast undoes it all. Tabs on another machine, or with `hold_close_s` 0, end their terminals now. Agents and scripts use `tab.close`. Refused on the control socket."),
    // FORK(attention): run by src/window/fork_attention.rs.
    cmd("agent.dismiss", &[req("terminal"), opt("undo")], "Put away an agent's error. Or the note that it stopped waiting on you: it leaves Needs you for Idle; an error in a later turn needs you again. `terminal` may name several, with commas between. `undo` brings back what was put away last, while the agent is still in that turn. Approvals and questions are answered in the agent."),
    cmd("agent.focus", &[req("terminal")], "Show an agent (sub-agents too)."),
    cmd("agent.next", &[], "Show the next agent, in the order the agents list shows them."),
    cmd("agent.prev", &[], "Show the previous agent."),
    cmd("agent.select", &[req("index")], "Show an agent by position (1 = first), in the same navigation order as `agent.next`."),
    cmd("layout.switch", &[opt("name")], "Show a layout (layouts/<name>.json), or the next one."),
    cmd("layout.clone", &[req("name"), opt("as")], "Duplicate and show a layout, using the requested destination or the next available copy name."),
    cmd("mod.clone", &[req("name"), opt("as")], "Duplicate a mod as <name>-copy (or as)."),
    cmd("layout.set", &[req("layout")], "Replace a personal layout tree; shipped layouts accept only click/look fields (not structure)."),
    cmd("layout.toggle", &[req("id")], "Hide or show a layout node."),
    cmd("layout.show", &[req("id")], "Show a layout node."),
    cmd("layout.hide", &[req("id")], "Hide a layout node."),
    cmd("layout.resize", &[req("id"), opt("px"), opt("weight")], "Size a layout node."),
    cmd("layout.select", &[req("stack"), req("child")], "Show one child of a stack."),
    cmd("layout.reset", &[opt("name")], "Reset a shipped layout and its clicks (the old file is kept aside)."),
    cmd("mod.open", &[req("name"), opt("props")], "Toggle a mod as the overlay its mod.json describes; calling again closes it. `props` add to its mod.json props."),
    cmd("overlay.close", &[opt("id")], "Close an overlay (default: the top dialog or popup)."),
    // The app.
    cmd("app.help", &[], "Toggle the keys dialog."),
    cmd("app.welcome", &[], "Show the welcome again."),
    cmd("app.whats_new", &[], "Show what this release brought (it opens once by itself after an update)."),
    cmd("app.feedback", &[opt("message"), opt("from")], "Draft feedback for the person to review and send (from: person or agent)."),
    cmd("app.palette", &[], "Toggle the command palette: every command by name, with its key; calling again closes it."),
    cmd("app.settings", &[opt("section")], "Open Settings. Sections are look, machines, alerts, browser, updates, privacy, and keyboard (macOS only)."), // FORK(browser-links): browser
    cmd("app.check_updates", &[], "Look for a newer Herdr and herdr-core now, even when automatic checks are off."),
    cmd("app.download_update", &[], "Download an available Herdr update and stage it for restart."),
    cmd("app.test_notification", &[], "Send a test system notification now (macOS asks for permission the first time)."),
    // FORK(app-notify): run by src/window/fork_notify.rs.
    cmd("app.notify", &[req("title"), req("body"), opt("tag"), opt("terminal")], "Post a system notification as Herdr. A later one with the same tag (1 to 64 letters, digits, - or _) replaces it. A click shows `terminal` (an id from `herdr-app ls`), or just brings Herdr forward. Nothing is posted when macOS would not show it: the error starts with notifications_denied, notifications_not_asked, notifications_unavailable or notifications_unknown."),
    cmd("app.withdraw_notification", &[req("tag")], "Withdraw a notification. Takes down the system notification app.notify posted with this tag."),
    cmd("app.update_core", &[], "Update herdr-core to its latest release of this generation; terminals keep running."),
    cmd("app.reset", &[], "The escape hatch: set the shown layout and keys aside, back to the default screen."),
    cmd("app.theme", &[req("name")], "Use a theme (a preset or themes/<name>.json)."),
    cmd("app.zoom_in", &[], "Make everything bigger."),
    cmd("app.zoom_out", &[], "Make everything smaller."),
    cmd("app.zoom_reset", &[], "Back to normal size."),
    cmd("app.update", &[], "Restart into the update Herdr downloaded (your terminals keep running)."),
    cmd("app.restart", &[], "Restart Herdr without requiring a downloaded update (your terminals keep running)."),
    cmd("app.quit", &[], "Quit (macOS)."),
    cmd("app.hide", &[], "Hide the app (macOS)."),
    cmd("app.hide_others", &[], "Hide other apps (macOS)."),
    cmd("app.show_all", &[], "Show all apps (macOS)."),
    cmd("window.close", &[], "Close the window (on Linux, quits)."),
    cmd("window.minimize", &[], "Minimize the window."),
    cmd("window.maximize", &[], "Maximize the window, or back."),
];

pub fn find(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.name == name)
}

/// A key's `name:value` shorthand: the value fills the first argument (a
/// number fills `index` when there is one).
pub fn shorthand(c: &Command, value: &str) -> Value {
    let index = value.parse::<u64>().ok().filter(|_| c.args.iter().any(|a| a.name == "index"));
    match (index, c.args.first()) {
        (Some(i), _) => json!({ "index": i }),
        (None, Some(a)) => json!({ a.name: value }),
        (None, None) => Value::Null,
    }
}

/// Reject misspelled arguments before a command can use its current-target default.
/// Null is the argument-free form used by keys and mods.
pub fn validate_args(c: &Command, args: &Value) -> Result<(), String> {
    let valid = if c.args.is_empty() { "none".into() } else { c.args.iter().map(|a| a.name).collect::<Vec<_>>().join(", ") };
    match args {
        Value::Null => Ok(()),
        Value::Object(args) => {
            let unknown: Vec<_> = args.keys().filter(|key| !c.args.iter().any(|a| a.name == key.as_str())).map(String::as_str).collect();
            if !unknown.is_empty() {
                return Err(format!("{}: unknown argument(s): {}; valid arguments: {valid}", c.name, unknown.join(", ")));
            }
            for (key, value) in args {
                if matches!(key.as_str(), "id" | "pane" | "space" | "terminal" | "target") && !value.is_string() && !value.is_null() {
                    return Err(format!("{}: argument {key} must be a string (or null to omit it)", c.name));
                }
            }
            Ok(())
        }
        _ => Err(format!("{}: arguments must be an object; valid arguments: {valid}", c.name)),
    }
}

/// The first required argument that's missing (an empty string counts as missing).
pub fn missing(c: &Command, args: &Value) -> Option<&'static str> {
    c.args.iter().filter(|a| a.required).map(|a| a.name).find(|k| match args.get(k) {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.trim().is_empty(),
        _ => false,
    })
}

/// The list as data, for `herdr-app commands` and mods.
pub fn listing() -> Value {
    Value::Array(
        COMMANDS
            .iter()
            .map(|c| {
                let args: Vec<Value> = c.args.iter().map(|a| json!({ "name": a.name, "required": a.required })).collect();
                json!({ "name": c.name, "args": args, "about": c.about })
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The guide agents read (written to the home folder) names every command.
    #[test]
    fn the_guide_names_every_command() {
        let guide = include_str!("../defaults/AGENTS.md");
        let missing: Vec<&str> = COMMANDS.iter().map(|c| c.name).filter(|n| !guide.contains(&format!("`{n}"))).collect();
        assert!(missing.is_empty(), "defaults/AGENTS.md (## Commands) doesn't name: {missing:?}");
    }

    #[test]
    fn unknown_arguments_are_rejected_for_every_command() {
        for c in COMMANDS {
            let error = validate_args(c, &json!({ "typo": "target" })).unwrap_err();
            assert!(error.contains(c.name), "{error}");
            assert!(error.contains("unknown argument(s): typo"), "{error}");
            assert!(error.contains("valid arguments:"), "{error}");
            assert!(validate_args(c, &Value::Null).is_ok());
            assert!(validate_args(c, &json!({})).is_ok());
            assert!(validate_args(c, &json!(["target"])).is_err());
            let args: serde_json::Map<String, Value> = c.args.iter().map(|a| (a.name.into(), json!("target"))).collect();
            assert!(validate_args(c, &Value::Object(args)).is_ok());
        }
        let close = find("space.close").unwrap();
        assert_eq!(validate_args(close, &json!({"space": "X", "confirmed": true})),
            Err("space.close: unknown argument(s): space; valid arguments: id, confirmed".into()));
        assert!(validate_args(close, &json!({"id": "X", "confirmed": true})).is_ok());
    }

    #[test]
    fn malformed_targets_cannot_fall_back_to_the_current_work() {
        for (name, arg) in [("tab.close", "id"), ("pane.close", "pane"), ("space.close", "id"), ("tab.new", "space"), ("terminal.show", "terminal"), ("pane.swap", "pane"), ("pane.swap", "target")] {
            let c = find(name).unwrap();
            for value in [json!(123), json!(false), json!([]), json!({"id": "target"})] {
                let error = validate_args(c, &json!({arg: value})).unwrap_err();
                assert!(error.contains(name) && error.contains(arg), "{error}");
            }
            // Null keeps its existing omitted-argument meaning for optional targets.
            for value in [Value::Null, json!("target")] {
                assert!(validate_args(c, &json!({arg: value})).is_ok());
            }
        }
    }

    #[test]
    fn names_are_unique_and_shorthand_fills_the_first_argument() {
        let mut names: Vec<&str> = COMMANDS.iter().map(|c| c.name).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), COMMANDS.len());
        assert_eq!(shorthand(find("tab.select").unwrap(), "3"), json!({ "index": 3 }));
        assert_eq!(shorthand(find("agent.select").unwrap(), "3"), json!({ "index": 3 }));
        assert_eq!(shorthand(find("pane.split").unwrap(), "right"), json!({ "direction": "right" }));
        let move_ = find("space.move").unwrap();
        assert_eq!(missing(move_, &json!({ "id": " ", "index": 1 })), Some("id"));
        assert_eq!(missing(move_, &json!({ "id": "sp1", "index": 1 })), None);
        // Names are optional: none is Herdr's automatic one.
        assert_eq!(missing(find("space.new").unwrap(), &json!({})), None);
    }
}
