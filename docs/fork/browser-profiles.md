# Browser profiles

How named browser profiles work (`src/browser/profiles.rs`). The person's default store and the agent profile are in `docs/browser-dev.md` § Profiles.

The person can keep several
accounts of one site: each entry of `settings.json`'s `browser.profiles`
(`{ "id": <uuid>, "name": "Work" }`) has its own WebKit store
(`dataStoreForIdentifier:`, macOS 14+). Personal is the person's default store
and isn't listed. A browser block's `profile` holds the id, so a rename
moves nothing, and a block whose profile left the list still opens on its
own store, never on another account's. A page keeps the store it was made
with, so `browser.switch_profile` puts a new page in the block and holds the
old one for 8 seconds (`Registry::hold`) for `browser.undo_profile`. Named
profiles are the person's: `profile` in the listing says `person`, an agent
can't attach to or read one, and the control socket can't open or pick one,
as `browser.open`, as a block, or as a page beside or after one (`browser.page_new`, `browser.page_reopen`). Commands such as `browser.reload` work on
them from the socket as on Personal's pages. A `profile` that can't be read
opens a store that forgets. While the old page is held it plays nothing and
opens no dialog, download or popup; a download or camera use it had started
ends when it closes.
Terminal links reuse and open Personal pages only. On CEF, and
before macOS 14, choosing one is refused. One extension controller serves
every profile and is tied to the default store, so an extension's own
requests and cookies are Personal's; whether a password manager fills in a
named profile's pages has not been tried.

## The menu

`defaults/mods/browser-profiles/` is the browser bar's profile menu; the bar
draws its button (`BrowserBar.profileButton`, `defaults/mods/sheet-pane/browser.js`)
only when the engine keeps named profiles, and never on an agent's page. Both
read the shared value `browser.profiles` (`{ on, list: [{ id, name }] }`),
which `profiles::share` keeps current. A row runs `browser.switch_profile`;
its "New tab" adds `beside: true`, which keeps the page and opens the other as
a page right of it in the same pane. "New profile…" runs `browser.new_profile`, which adds the
name to `settings.json` and leaves every other entry as it was.
A profile shows as its letter (`badge.js`, one file and its copies): in the bar,
the menu, Settings, and on each page tab that isn't in Personal. The bar shows the
letter alone; the name is in its tooltip and its menu.

## Settings

Settings > Browser lists the profiles (`defaults/frame/settings/fork-profiles.js`).
Rename changes the name in `settings.json` only. `src/browser/webkit_profiles.rs`
does the rest on WebKit's own calls: it counts the sites with data, and it
signs out by blanking the profile's open pages and closing their popups,
removing every kind of website data twice, the saved session cookies and the
passwords typed into the browser's own prompt too, then loading the pages again
from their addresses. Nothing
loads in them until WebKit says the data is gone. Going back in such a page
passes the blank one. An extension's own storage, and its background page, are
not touched when Personal signs out: extensions keep theirs in Personal's store,
so there site storage goes by WebKit's list of origins, without theirs. What an
extension keeps inside a website goes with that website.
Delete closes the pages (a tab or space with nothing else in it goes along), takes the profile off the list, removes the data
twice (before and after the pages are gone), then removes the store. WebKit
refuses that last step while it still holds the store, so it is tried again a
few times; a store left after that is empty. Quitting in the middle can leave
data of a profile that is no longer listed. Counts and progress go to mods as
the shared value `browser.profile_data`.

Going back to a build from before profiles (2026-12-25): it knows only the agent profile, so a pane saved in a named profile opens in Personal. Close those panes first if that matters.
