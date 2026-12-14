// FORK(browser): scripts/browser-daily `pages` prints page titles from the
// app's `ls` JSON. JSON carries control characters safely as \u escapes; once
// decoded they must not reach the operator's terminal raw (CAM-2539). Runs
// print_pages, taken from the script, on fixture JSON: no running app needed.
import { expect, test } from "bun:test";
import { join } from "node:path";

const SCRIPT = join(import.meta.dir, "../browser-daily");
// browser-daily drives the macOS app; like the other bash-script tests here it
// does not run on Windows, whose runner has no python3 for bash to call.
const skip = process.platform === "win32";

async function printPages(input: string): Promise<{ out: string; err: string; code: number }> {
  const m = (await Bun.file(SCRIPT).text()).match(/^print_pages\(\) \{\n[\s\S]*?^\}$/m);
  expect(m).not.toBeNull();
  const r = Bun.spawnSync(["bash", "-c", `${m?.[0]}\nprint_pages`], { stdin: Buffer.from(input) });
  return { out: r.stdout.toString(), err: r.stderr.toString(), code: r.exitCode };
}

// Every code point that must never be printed raw.
function unsafe(s: string): string[] {
  const bad: string[] = [];
  for (const ch of s) {
    const o = ch.codePointAt(0) ?? 0;
    const line = o === 0x0a || o === 0x09; // the format's own separators
    if ((o < 0x20 && !line) || (o >= 0x7f && o <= 0x9f) || o === 0x061c || o === 0x200e || o === 0x200f || (o >= 0x202a && o <= 0x202e) || (o >= 0x2066 && o <= 0x2069) || o === 0x2028 || o === 0x2029 || (o >= 0xd800 && o <= 0xdfff)) {
      bad.push(o.toString(16));
    }
  }
  return bad;
}

// The JSON text is written with \u escapes, as the app's serializer emits them.
const FIXTURE = String.raw`{"browsers":[
  {"title":"evil\u001b]52;c;cHduZWQ=\u0007 \u009b31m \u202egnp.exe\u202c tab\there\nnext\u007f \u2066x\u2069 \u200f \u2028","url":"https://example.com\u001b[2J"},
  {"title":"plain \\ title","url":"https://ok.example"},
  {"title":null,"url":null}
]}`;

test.skipIf(skip)("titles and addresses print with no raw control or bidi characters", async () => {
  const r = await printPages(FIXTURE);
  expect(unsafe(r.out)).toEqual([]);
  expect(r.code).toBe(0);
  const lines = r.out.split("\n");
  expect(lines).toEqual([
    "evil\\x1b]52;c;cHduZWQ=\\x07 \\x9b31m \\u202egnp.exe\\u202c tab\\x09here\\x0anext\\x7f \\u2066x\\u2069 \\u200f \\u2028\thttps://example.com\\x1b[2J",
    "plain \\\\ title\thttps://ok.example",
    "(untitled)\t",
    "",
  ]);
});

test.skipIf(skip)("a lone surrogate is escaped, not a print failure", async () => {
  const r = await printPages(String.raw`{"browsers":[{"title":"a\ud800b","url":"x"}]}`);
  expect(r.code).toBe(0);
  expect(r.out).toBe("a\\ud800b\tx\n");
});

test.skipIf(skip)("a title that is not a string is escaped too", async () => {
  const r = await printPages(String.raw`{"browsers":[{"title":{"t":"\u001b[31m\u202e"},"url":7}]}`);
  expect(r.code).toBe(0);
  expect(unsafe(r.out)).toEqual([]);
  expect(r.out).toContain("\t7\n");
});

test.skipIf(skip)("bad input fails before printing any page", async () => {
  const r = await printPages(String.raw`{"browsers":[{"title":"first \u001b ok","url":"x"},"not an object"]}`);
  expect(r.code).not.toBe(0);
  expect(r.out).toBe("");
});

test("the pages command prints through print_pages and nothing else", async () => {
  const arm = (await Bun.file(SCRIPT).text()).match(/^  pages\)\n[\s\S]*?^    ;;$/m)?.[0] ?? "";
  expect(arm).toMatch(/"\$daily\/Contents\/MacOS\/Herdr" ls \| print_pages\n/);
  // No second way to print: no Python, echo or printf of its own.
  expect(arm).not.toMatch(/python|printf|\becho\b(?![^\n]*>&2)/);
});
