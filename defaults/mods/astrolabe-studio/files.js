// FORK(astrolabe-studio): the board files, `<app home>/astrolabe/studio/boards/<name>.json`: listing them, and one
// open board kept in step with its file. The host's calls come in as `io`, so the tests run it on a
// pretend disk.
//   io: { read(path), write(path, text, expected), list(folder) → names }

import { boardText, readBoard, tidy } from "./board.js";

const NAME = /^([A-Za-z0-9_-]{1,64})\.json$/;
const MOST = 200;

// The names of the board files in a listing. Anything else in the folder is left alone.
export const boardNames = (names) => names.map((n) => NAME.exec(n)?.[1]).filter(Boolean).sort().slice(0, MOST);

// Every board: [{ file, title, archived }], by title. One that can't be read keeps its file's name, so
// opening it says why.
export async function listBoards(io, folder) {
  const files = boardNames(await io.list(folder));
  const all = await Promise.all(files.map(async (file) => {
    const { board } = readBoard((await io.read(`${folder}/${file}.json`).catch(() => null)) ?? "");
    return { file, title: tidy(board?.board.title, 120) || file, archived: board?.board.archived === true };
  }));
  return all.sort((a, b) => (a.title.toLowerCase() < b.title.toLowerCase() ? -1 : 1));
}

const PAST = 50;

// One open board. Every edit saves at once, one write at a time. The write names the text it replaces,
// so it can't run over a change made elsewhere: that comes back as `clash`, and the person picks.
//   changed(): called when what to draw changed.
export class OpenBoard {
  constructor(io, folder, file, changed) {
    this.io = io;
    this.path = `${folder}/${file}.json`;
    this.file = file;
    this.changed = changed;
    this.board = null;
    this.problem = null; // why the file can't open
    this.disk = null; // the text it was last read or written as
    this.past = [];
    this.next = [];
    this.failed = null; // why the last save didn't happen
    this.clash = null; // the file's text, when it changed under an unsaved edit
    this.saving = null;
    this.dirty = false;
    this.reads = 0; // how many were started: only the latest one counts
    this.saves = 0; // how many were asked for, so a read knows one happened meanwhile
  }

  // True while an edit isn't on disk: a save that failed, or one waiting on a choice.
  get unsaved() { return this.dirty || this.clash !== null; }

  // Reads the file, or takes what someone else wrote to it. An edit here that isn't saved yet wins
  // until its save finds the clash.
  async load() {
    if (this.dirty || this.saving || this.clash !== null) return;
    const saves = this.saves, turn = ++this.reads;
    let text = null, failed = null;
    try { text = await this.io.read(this.path); } catch (e) { failed = `it can't be read: ${tidy(String(e?.message ?? e), 160)}`; }
    // An edit made while it read goes first. Once that is saved, what was read is older than the file.
    if (this.dirty || this.saving || turn !== this.reads) return;
    if (this.saves !== saves) return this.load();
    if (text !== null && text === this.disk) {
      if (this.problem) { this.problem = null; this.changed(); }
      return;
    }
    if (text === null) {
      // A board already open stays as it is: the next edit writes it again.
      if (this.board && !failed) { this.disk = null; if (this.problem) { this.problem = null; this.changed(); } return; }
      if (!this.board) this.problem = failed ?? "its file is gone";
    } else this.take(text);
    this.changed();
  }

  take(text) {
    const { board, error } = readBoard(text);
    // Half a file, as another program writes it, comes again with the next change.
    if (error && this.board) { this.problem = `the file changed, and now ${error}`; return; }
    this.problem = error ?? null;
    if (!board) return;
    if (this.board) this.remember();
    this.board = board;
    this.disk = text;
  }

  remember() {
    this.past.push(this.board);
    if (this.past.length > PAST) this.past.shift();
    this.next = [];
  }

  // Puts a new board in place of this one, as one step to undo. False when nothing changed.
  edit(board) {
    if (!board || board === this.board) return false;
    this.remember();
    this.board = board;
    this.save();
    return true;
  }

  step(from, to) {
    if (!from.length) return false;
    to.push(this.board);
    this.board = from.pop();
    this.save();
    return true;
  }

  undo() { return this.step(this.past, this.next); }
  redo() { return this.step(this.next, this.past); }

  // Writes the board as it stands. → once it is on disk, or has failed.
  save() {
    this.dirty = true;
    this.saves++;
    this.failed = null;
    this.changed();
    if (this.clash === null) this.saving ??= this.write().finally(() => { this.saving = null; this.changed(); });
    return this.saving ?? Promise.resolve();
  }

  async write() {
    while (this.dirty) {
      this.dirty = false;
      let text = null;
      try {
        text = boardText(this.board);
        if (text === this.disk) continue;
        await this.io.write(this.path, text, this.disk);
        this.disk = text;
        this.problem = null;
      } catch (e) {
        this.dirty = true;
        if (text === null) { this.failed = tidy(String(e?.message ?? e), 160); return; }
        const now = await this.io.read(this.path).catch(() => this.disk);
        if (now === text) { this.disk = text; continue; } // it is there after all; the next pass ends it, or writes a newer edit
        if (now === null) { if (this.disk === null) { this.failed = tidy(String(e?.message ?? e), 160); return; } this.disk = null; continue; }
        if (now !== this.disk) this.clash = now;
        else this.failed = tidy(String(e?.message ?? e), 160);
        return;
      }
    }
  }

  // Ends a clash: this pane's board goes over the file's, or the file's comes in (and undo gets this
  // one back).
  keepMine() { this.disk = this.clash; this.clash = null; return this.save(); }
  // After a failed save it is the copy last on disk.
  useTheirs() {
    const text = this.clash ?? this.disk;
    this.clash = null;
    this.failed = null;
    this.dirty = false;
    this.take(text);
    this.changed();
    return this.load(); // the file may have changed again since
  }
}
