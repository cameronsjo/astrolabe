# Saved pages for `browser.markdown`

`browser-markdown-pages.test.ts` runs each `<name>.html` through the main-scope script that ships and compares the answer with `<name>.md`, the accepted one. `pages.json` gives each page its address (Defuddle picks a site extractor by host; nothing is loaded from it) and says what shape it covers.

The pages here are hand-written in the shapes of the pages the Defuddle comparison used (a guide in plain divs, a Hacker News and a Reddit thread, a news story with a "Trending now" rail, and so on). Their text is invented. They are not copies of the real pages.

## Accept a change

```sh
bun install --frozen-lockfile --cwd scripts/fork
BLESS_PAGES=1 bun test scripts/fork/browser-markdown-pages.test.ts
git diff scripts/fork/browser-markdown-pages
```

Read the diff before committing it: a lost section, new navigation, or `via: builtin` where it was `via: defuddle` is a regression to explain in the PR. With `CI` set, nothing is written and the test fails.

## Add a page

1. Save the page's HTML signed out, from a private window, with no personal data: this repository is public. Check that its licence allows a copy; if not, write a page of the same shape.
2. Put it here as `<name>.html`, add its entry to `pages.json`, and accept its answer as above.
3. Read the new `.md` against the page in the app.

The test runs on happy-dom, not WebKit, and loads no stylesheet: text a site hides with an external stylesheet counts as visible, and a table inside a `<figure>` is dropped where a browser keeps it. If the answer differs from the app's for a reason like that, trim the page until they agree.

## Known gaps in the accepted answers

Accepted because they are what the clipper gives today (Chromium answers the same), not because they are right. A change that fixes one is an improvement to accept.

- `readme-github`: the task list is dropped, and the shell code block loses its language.
- `encyclopedia-wikipedia`: the infobox is dropped. With merged header cells unmerged, "Spring" and "Neap" sit one column to the left of their numbers.
- `docs-code-blocks`: the admonition's "Note" label appears twice.
