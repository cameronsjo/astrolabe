// FORK(astrolabe-studio): where the Studio page is, and the boards this app saved before Studio was that page.
// Studio is one web page, Cadence Studio, on the person's own claude.ai account. Astrolabe opens it and draws no
// board itself. Pure: the host's calls come in as `io`, so the tests run it on a pretend disk.
//   io: { home, appHome, read(path) → text or null, write(path, text, expected), names(folder) → its .json files, list(folder, kind, like) }

const PAGE = /^https:\/\/claude\.ai\/(?:code\/)?artifact\/([A-Za-z0-9_-]{8,100})\/?(?:[?#].*)?$/;
const PROFILE = /^\.claude(?:-([A-Za-z0-9._-]{1,40}))?$/;
const BOARD = /^([A-Za-z0-9_-]{1,64})\.json$/;
const MOST = 200;

// A Studio page's address in its plain form, or null: nothing else is ever opened from a file or a paste.
export const pageLink = (text) => { const id = PAGE.exec(typeof text === "string" ? text.trim() : "")?.[1]; return id ? `https://claude.ai/artifact/${id}` : null; };

// The host's calls as `io`. `list` names what is right in a folder, files (f) or folders (d); nothing when it isn't there.
export function hostIo({ home, appHome, readTextFile, writeTextFile, exec, window }) {
  const list = async (folder, kind, like) => {
    const windows = window()?.platform === "windows";
    const out = await (windows ? exec("cmd", ["/d", "/c", "dir", "/b", kind === "d" ? "/ad-l" : "/a-d-l", folder.replace(/\//g, "\\")]) // raw-exec: lists one folder and answers at once
      : exec("find", [folder, "-mindepth", "1", "-maxdepth", "1", "-type", kind, "-name", like])).catch(() => null); // raw-exec: as above
    return out?.code === 0 ? out.stdout.split(/\r?\n/).filter(Boolean).map((p) => p.slice(p.lastIndexOf("/") + 1)) : [];
  };
  return { home: home(), appHome: appHome(), read: (path) => readTextFile(path), write: writeTextFile, list, names: (folder) => list(folder, "f", "*.json") };
}

const parsed = (text) => { try { const v = JSON.parse(text); return v && typeof v === "object" && !Array.isArray(v) ? v : {}; } catch { return {}; } };
const folder = (io) => `${io.appHome}/astrolabe/studio`;
const keptAt = (io) => `${folder(io)}/page.json`;
const read = (io, path) => Promise.resolve(io.read(path)).catch(() => null);

// What the person chose here: { url, moved }. `moved`: the old boards are dealt with.
async function kept(io) { const raw = parsed(await read(io, keptAt(io)) ?? ""); return { url: pageLink(raw.url), moved: raw.moved === true }; }

// The page Claude Code's `studio` skill opened for one Claude profile (its folder in the home folder), or null.
const pointer = async (io, profile) => pageLink(parsed(await read(io, `${io.home}/${profile}/cadence/studio.json`) ?? "").url);

// Every profile's page, the usual one first: [{ name, url }], one row per page.
export async function pages(io) {
  const folders = await io.list(io.home, "d", ".claude*");
  const profiles = [...new Set([".claude", ...folders])].filter((f) => PROFILE.test(f)).slice(0, 20);
  const all = await Promise.all(profiles.map(async (f) => ({ name: PROFILE.exec(f)[1] ?? "default", url: await pointer(io, f) })));
  return all.filter((p, i) => p.url && all.findIndex((o) => o.url === p.url) === i);
}

// The boards saved here before: [{ file, title }], by title. Their files are never changed.
export async function oldBoards(io) {
  const names = await Promise.resolve(io.names(`${folder(io)}/boards`)).catch(() => []);
  const files = names.map((n) => BOARD.exec(n)?.[1]).filter(Boolean).slice(0, MOST);
  const all = await Promise.all(files.map(async (file) => {
    const raw = parsed(await read(io, `${folder(io)}/boards/${file}.json`) ?? "");
    const title = typeof raw.board?.title === "string" ? raw.board.title.replace(/[\p{Cc}\p{Cf}]+/gu, " ").trim().slice(0, 120) : "";
    return Array.isArray(raw.nodes) && raw.nodes.length ? { file, title: title || file } : null;
  }));
  return all.filter(Boolean).sort((a, b) => (a.title.toLowerCase() < b.title.toLowerCase() ? -1 : 1));
}
export const boardText = (io, file) => (BOARD.test(`${file}.json`) ? read(io, `${folder(io)}/boards/${file}.json`) : Promise.resolve(null));

// What the Studio chip needs to know: the page to open, or null; and the old boards still to bring over.
export async function studio(io) {
  const mine = await kept(io), url = mine.url ?? await pointer(io, ".claude");
  return { url, old: mine.moved ? [] : await oldBoards(io) };
}

// Keeps a choice, over what is there now.
export async function keep(io, change) {
  const was = await read(io, keptAt(io)), now = { ...await kept(io), ...change };
  await io.write(keptAt(io), `${JSON.stringify({ ...(now.url ? { url: now.url } : {}), ...(now.moved ? { moved: true } : {}) })}\n`, was);
}

// The command that opens the page: a browser pane where the app has one, else the person's own browser.
export const opens = (url, platform, pane = null) => (platform === "macos"
  ? { command: "browser.open", args: { url, place: "right", ...(pane ? { pane } : {}) } }
  : { command: "browser.open_link", args: { url } });
