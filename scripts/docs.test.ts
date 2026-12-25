import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { checkExample, checkMarkdown, cheatSheet, commandPage, endsTerminals, firstSentence, SHEET_CAP, type Reference } from "./docs";

const ref: Reference = {
  help: "Usage:\n  herdr-app status\n  herdr-app ls\n  herdr-app do <command> [args]\n  herdr-app commands\n  herdr-app --skill\n  herdr-app --version\n",
  commands: [{ name: "pane.split", about: "Split a pane.", args: [{ name: "direction", required: true }] }],
};

describe("CLI examples", () => {
  test("validates commands and named arguments without executing examples", () => {
    for (const source of ["herdr-app", "herdr-app ls", "herdr-app --help", "herdr-app --skill", "herdr-app do pane.split --direction right", `herdr-app do pane.split '{"direction":"right"}'`]) {
      expect(checkExample(source, ref)).toEqual([]);
    }
    expect(checkExample("herdr-app wat", ref)).toEqual(["unknown command or flag: wat"]);
    expect(checkExample("herdr-app ls && herdr-app wat", ref)).toEqual(["unknown command or flag: wat"]);
    expect(checkExample("herdr-app --wat", ref)).toHaveLength(1);
    expect(checkExample("herdr-app ls --wat", ref)).toHaveLength(1);
    expect(checkExample("herdr-app do pane.wat", ref)).toHaveLength(1);
    expect(checkExample("herdr-app do pane.split --wat right", ref)).toHaveLength(1);
    expect(checkExample("herdr-app do pane.split --direction=right", ref)).toContain("unknown flag for do: --direction=right");
    expect(checkExample("herdr-app do pane.split --direction='right'", ref)).toContain("unknown flag for do: --direction=right");
    expect(checkExample('herdr-app ls "--wat"', ref)).toEqual(["unknown flag for ls: --wat"]);
    expect(checkExample('herdr-app do pane.split "--wat" right', ref)).toEqual(["unknown flag for do: --wat"]);
    expect(checkExample('herdr-app do pane.split "--direction" "right"', ref)).toEqual([]);
    expect(checkExample("herdr-app do pane.split --direction", ref)).toEqual(["missing value for --direction"]);
  });

  test("ignores flags inside quotes and comments, and other programs", () => {
    expect(checkExample(`herdr-app do pane.split --direction '--not-a-flag' # --comment`, ref)).toEqual([]);
    expect(checkExample("curl --not-our-flag https://example.org", ref)).toEqual([]);
    expect(checkExample("herdr-app ls | other --not-our-flag", ref)).toEqual([]);
    expect(checkExample("herdr-app do pane.split --direction herdr-app", ref)).toEqual([]);
  });

  test("reports inline and fenced examples with file and line", () => {
    expect(checkMarkdown("README.md", "Text `herdr-app wat`.\n\n```sh\nherdr-app ls --wat\n```", ref)).toEqual([
      "README.md:1: unknown command or flag: wat",
      "README.md:4: unknown flag for ls: --wat",
    ]);
    expect(checkMarkdown("docs/example.md", "~~~sh\nherdr-app do pane.split \\\n  --wat right\n~~~", ref)).toEqual(["docs/example.md:2: unknown flag for do: --wat"]);
    expect(checkMarkdown("README.md", "Plain prose herdr-app wat is not code.", ref)).toEqual([]);
  });
});

test("command reference comes from the catalog", () => {
  const page = commandPage(ref.commands);
  expect(page).toContain("## `pane.split`");
  expect(page).toContain("| `direction` | yes |");
  expect(page).toContain("Split a pane.");
  expect(checkMarkdown("docs/commands.md", page, ref)).toEqual([]);
});


// FORK(cheatsheet): the short sheet agents read instead of AGENTS.md (CAM-3026).
describe("cheat sheet", () => {
  const commands = [
    { name: "pane.split", about: "Split a pane (default: the focused one). More text.", args: [{ name: "direction", required: true }, { name: "pane", required: false }] },
    { name: "tab.close", about: "Close a tab and end its terminals.", args: [] },
    { name: "terminal.kill", about: "End a terminal and its sub-agents. Spare branches.", args: [{ name: "terminal", required: true }] },
    { name: "tab.move", about: "Move a tab.", args: [] },
  ];

  test("one line per action with required args starred and the first sentence", () => {
    const sheet = cheatSheet(commands);
    expect(sheet).toContain("pane.split direction* pane - Split a pane (default: the focused one)\n");
    expect(sheet).toContain("tab.move - Move a tab\n");
  });

  // FORK(cheatsheet)
  test("an action the control socket refuses is only named", () => {
    expect(cheatSheet([{ name: "a.b", about: "Do a thing. Refused on the control socket.", args: [{ name: "x", required: true }] }])).toContain("\na.b - Only the person can\n");
  });

  test("marks only the actions that end terminals", () => {
    expect(commands.filter(endsTerminals).map(c => c.name)).toEqual(["tab.close", "terminal.kill"]);
    const lines = cheatSheet(commands).split("\n");
    expect(lines.filter(l => l.endsWith("**ENDS TERMINALS**")).map(l => l.split(" ")[0])).toEqual(["tab.close", "terminal.kill"]);
  });

  test("first sentence ignores stops inside brackets and backticks, and shortens long ones", () => {
    expect(firstSentence("Do (a. b) then `c. d`. Next.")).toBe("Do (a. b) then `c. d`");
    expect(firstSentence("word ".repeat(40), 50).length).toBeLessThanOrEqual(50);
    expect(firstSentence("Close a space and end its terminals (asks first unless confirmed is true)")).toBe("Close a space and end its terminals…");
  });

  // The shipped file against the command table in docs/commands.md, which docs-check keeps equal to the binary's table.
  const shipped = readFileSync("defaults/COMMANDS.md", "utf8");
  const names = [...readFileSync("docs/commands.md", "utf8").matchAll(/^## `([^`]+)`$/gm)].map(m => m[1]);

  test("the shipped sheet names every command", () => {
    expect(names.length).toBeGreaterThan(100);
    const lines = new Set(shipped.split("\n").map(l => l.split(" ")[0]));
    expect(names.filter(n => !lines.has(n))).toEqual([]);
  });

  test("the shipped sheet marks the commands that close or kill", () => {
    for (const name of ["tab.close", "space.close", "pane.close", "terminal.kill"]) {
      expect(shipped.split("\n").find(l => l.startsWith(name + " "))).toEndWith("**ENDS TERMINALS**");
    }
  });

  test("the shipped sheet stays under the size cap", () => {
    expect(Buffer.byteLength(shipped)).toBeLessThanOrEqual(SHEET_CAP);
  });
});
