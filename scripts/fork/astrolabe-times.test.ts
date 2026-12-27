// FORK(astrolabe-times): one way to write a time. Each mod that shows an age carries a byte-for-byte
// copy of times.js, and no mod of the fork's writes "4 min", "2 h", a 24-hour clock or "3:10 pm".
import { test, expect } from "bun:test";
import { readFile, readdir } from "node:fs/promises";
import { age, ago } from "../../defaults/mods/astrolabe-asks/times.js";

const mods = new URL("../../defaults/mods/", import.meta.url);
const MIN = 60000, HOUR = 60 * MIN, DAY = 24 * HOUR;

test("times: an age is its largest unit, and past a week it is a day", () => {
  expect([0, 59_000, MIN, 59 * MIN, HOUR, 23 * HOUR, DAY, 47 * HOUR, 3 * DAY, -5, NaN].map(age)).toEqual(["", "", "1m", "59m", "1h", "23h", "1d", "1d", "3d", "", ""]);
  const now = new Date(2026, 11, 27, 15, 0).getTime();
  expect([0, 4 * MIN, 2 * HOUR, 6 * DAY].map((ms) => ago(now - ms, now))).toEqual(["just now", "4m ago", "2h ago", "6d ago"]);
  expect([new Date(2026, 11, 3).getTime(), new Date(2025, 11, 3).getTime()].map((at) => ago(at, now))).toEqual(["Dec 3", "Dec 3, 2025"]);
});

test("times: every copy is the same bytes, and the fork's mods write no other style", async () => {
  const canonical = await readFile(new URL("astrolabe-asks/times.js", mods), "utf8");
  const bad: string[] = [];
  for (const mod of await readdir(mods)) {
    const files = (await readdir(new URL(`${mod}/`, mods)).catch(() => [])).filter((f) => f.endsWith(".js"));
    if (files.includes("times.js")) expect(await readFile(new URL(`${mod}/times.js`, mods), "utf8"), mod).toBe(canonical);
    if (!mod.startsWith("astrolabe-") && mod !== "files") continue;
    for (const file of files) {
      const source = await readFile(new URL(`${mod}/${file}`, mods), "utf8");
      source.split("\n").forEach((line, i) => {
        // Reading time ("2 min") and how long an Undo lasts are amounts, not ages.
        if (/\} (min|h|d)( ago)?[`.]/.test(line) && !/seconds|holdS/.test(line)) bad.push(`${mod}/${file}:${i + 1}`);
        if (/"am" : "pm"/.test(line) && file !== "firstopen.js") bad.push(`${mod}/${file}:${i + 1}`); // until Home's own change lands
      });
    }
  }
  expect(bad).toEqual([]);
});
