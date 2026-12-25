// FORK(session-timeline): multi-harness discovery, source resolution, and bounded digest recap tests.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

const timelineModule = () => import(new URL("../../defaults/mods/astrolabe-timeline/timeline.js", import.meta.url).href);

test("sourceOf resolves in order: props.session, transcript_path, astrolabe.session, agy-id, auto", async () => {
  const { sourceOf } = await timelineModule();
  const uuid = "0b1c2d3e-4f50-4a61-8b72-c3d4e5f60718";
  const claudePath = `/u/.claude/projects/-w-app/${uuid}.jsonl`;
  const termFull = {
    cwd: "/w/app",
    program: { key: "claude" },
    labels: {
      transcript_path: claudePath,
      "astrolabe.session": "cc-1234",
      "agy-id": uuid,
    },
  };

  expect(sourceOf({ props: { session: "pi-99" }, agent: { app: "pi" }, terminal: termFull, cwd: "/w/app" })).toBe("relay:pi-99");
  expect(sourceOf({ props: {}, agent: { app: "claude-code" }, terminal: termFull, cwd: "/w/app" })).toBe(claudePath);
  expect(
    sourceOf({
      props: {},
      agent: { app: "claude-code" },
      terminal: { ...termFull, labels: { "astrolabe.session": "cc-1234", "agy-id": uuid } },
      cwd: "/w/app",
    }),
  ).toBe("relay:cc-1234");
  expect(
    sourceOf({
      props: {},
      agent: { app: "antigravity" },
      terminal: { cwd: "/w/app", labels: { "agy-id": uuid.toUpperCase() } },
      cwd: "/w/app",
    }),
  ).toBe(`agy:${uuid}`);
  expect(
    sourceOf({
      props: { folder: "/w/repo" },
      agent: { app: "codex" },
      terminal: { cwd: "/w/other", labels: {} },
    }),
  ).toBe("auto:codex:/w/repo");
  expect(
    sourceOf({
      props: { session: "unattributed" },
      agent: { app: "pi" },
      terminal: { cwd: "/w/../etc", labels: { "astrolabe.session": "unattributed", "agy-id": "not-a-uuid" } },
    }),
  ).toBe("");
});

test("sessionOf validates all five harness source shapes and rejects traversal", async () => {
  const { sessionOf, autoSessionKey, isClaudeTranscript } = await timelineModule();
  const uuid = "0b1c2d3e-4f50-4a61-8b72-c3d4e5f60718";

  const claude = `/u/.claude/projects/-w/${uuid}.jsonl`;
  const pi = `/u/.pi/agent/sessions/--w-app--/2026-12-21T10-00-00.000Z_${uuid}.jsonl`;
  const agy = `/u/.gemini/antigravity-cli/brain/${uuid}/.system_generated/logs/transcript.jsonl`;
  const codex = `/u/.codex/sessions/2026/12/21/rollout-2026-12-21T10-00-00-abc.jsonl`;

  expect(isClaudeTranscript(claude)).toBe(true);
  expect(isClaudeTranscript(pi)).toBe(false);
  expect(isClaudeTranscript("relay:cc-1")).toBe(false);
  expect(isClaudeTranscript("auto:claude:/w/app")).toBe(false);

  expect(sessionOf(claude)).toBe(uuid);
  expect(sessionOf(pi)).toBe(uuid);
  expect(sessionOf(agy)).toBe(uuid);
  expect(sessionOf(`agy:${uuid.toUpperCase()}`)).toBe(uuid);
  expect(sessionOf(codex)).toBe("rollout-2026-12-21T10-00-00-abc");
  expect(sessionOf("relay:pi-1a2b3c4d")).toBe("relay_pi-1a2b3c4d");
  expect(sessionOf("auto:pi:/w/app/")).toBe(autoSessionKey("pi", "/w/app"));
  expect(sessionOf("auto:codex:/w/app")).toBe(autoSessionKey("codex", "/w/app"));
  expect(sessionOf("auto:antigravity:/w/app")).toBe(sessionOf("auto:agy:/w/app"));

  for (const bad of [
    "relay:unattributed",
    "relay:../bad",
    "relay:",
    "relay:" + "a".repeat(65),
    "agy:nope",
    "auto:pi:relative",
    "auto:pi:/w/../etc",
    "auto:unknown:/w/app",
    "/u/.pi/agent/sessions/--w--/not-a-uuid.jsonl",
    "/u/.codex/sessions/2026/13/01/rollout-x.jsonl",
    "/u/.gemini/antigravity-cli/brain/not-uuid/.system_generated/logs/transcript.jsonl",
  ]) {
    expect(sessionOf(bad), bad).toBeNull();
  }
});

test("blocker copy mentions all five harnesses and keeps Claude status-line hint", async () => {
  const { blocker } = await timelineModule();
  const empty = blocker({ agent: { address: "1" }, on: null, path: "" });
  expect(empty?.title).toBe("No transcript for this agent yet");
  for (const name of ["Claude Code", "Pi", "Antigravity", "Codex", "Astrolabe Relay"]) {
    expect(empty?.body).toContain(name);
  }
  expect(empty?.body).toContain('hc label "$HC_TERMINAL_ID" transcript_path=');
});

test("recapPlan pipes the digest to the shipped command for every source, and leaves a custom one its transcript", async () => {
  const { RECAP_DEFAULT, MAX_DIGEST_BYTES, recapFolder, readAnswer, recapPlan, sanitizeDigest, digestFile } = await timelineModule();
  const uuid = "0b1c2d3e-4f50-4a61-8b72-c3d4e5f60718";
  const claude = `/u/.claude/projects/-w/${uuid}.jsonl`;

  const claudePlan = recapPlan({ source: claude, session: uuid, argv: RECAP_DEFAULT, digest: "User: hi" });
  expect(claudePlan).toEqual({ argv: RECAP_DEFAULT, stdin: "User: hi" });
  const fork = recapPlan({ source: claude, session: uuid, argv: ["claude", "-p", "--resume", "{transcript}", "--fork-session"], digest: "ignored" });
  expect(fork).toEqual({ argv: ["claude", "-p", "--resume", claude, "--fork-session"], stdin: undefined });

  // A command of your own that names no transcript reads the digest, on a Claude session too.
  expect(recapPlan({ source: claude, session: uuid, argv: ["my-recap", "{session}"], digest: "User: hi" })).toEqual({ argv: ["my-recap", uuid], stdin: "User: hi" });

  const relayPlan = recapPlan({ source: "relay:pi-1", session: "relay_pi-1", argv: RECAP_DEFAULT, digest: "hi\u0007\u00ad\u061c\u202e\u206f\u{e0041}\u{e007f}\u2028\u2029\ufeff\nnext" });
  expect(relayPlan).toEqual({ argv: RECAP_DEFAULT, stdin: "hi\nnext" });

  // Claude Code would attach a file the digest names as `@path`, tools or not.
  const quoted = recapPlan({ source: claude, session: uuid, argv: RECAP_DEFAULT, digest: "Reply: see @~/.config/x and @a/../b" }).stdin;
  expect(quoted).toBe("Reply: see ＠~/.config/x and ＠a/../b");
  expect(readAnswer(quoted)).toBe("Reply: see @~/.config/x and @a/../b");
  expect(new TextEncoder().encode(sanitizeDigest("@".repeat(MAX_DIGEST_BYTES))).length).toBeLessThanOrEqual(MAX_DIGEST_BYTES);

  const huge = "é".repeat(MAX_DIGEST_BYTES);
  const clamped = sanitizeDigest(huge);
  expect(new TextEncoder().encode(clamped).length).toBeLessThanOrEqual(MAX_DIGEST_BYTES);
  expect(digestFile("/h", "relay_pi-1")).toBe("/h/astrolabe/recaps/relay_pi-1.digest.txt");

  // The digest is all the shipped command needs: it never runs in a folder the person may not have
  // trusted in Claude Code. A custom command keeps the folder.
  expect(recapFolder(relayPlan, "/w/app")).toBeUndefined();
  expect(recapFolder(claudePlan, "/w/app")).toBeUndefined();
  expect(recapFolder(fork, "/w/app")).toBe("/w/app");

  const custom = ["my-recap", "{session}"];
  const customPlan = recapPlan({ source: "relay:pi-1", session: "relay_pi-1", argv: custom, digest: "body" });
  expect(customPlan).toEqual({ argv: ["my-recap", "relay_pi-1"], stdin: "body" });
  expect(recapFolder(customPlan, "/w/app")).toBe("/w/app");
});

test("auto_session_key matches Rust dual_hash32 formula", async () => {
  const { autoSessionKey } = await timelineModule();
  const rustSrc = await readFile(new URL("../../src/fork/session_timeline.rs", import.meta.url), "utf8");
  expect(rustSrc).toContain("0x811c_9dc5");
  expect(rustSrc).toContain("0x050c_5d1f");
  expect(rustSrc).toContain("0x0100_0193");
  expect(rustSrc).toContain("b.wrapping_add(0x9e)");
  expect(autoSessionKey("pi", "/w/app")).toBe("auto_pi_29af9eeebc224c62");
  expect(autoSessionKey("claude", "/tmp/café")).toBe("auto_claude_15f1b3789d93c16c");
  expect(autoSessionKey("pi", "/w/app/")).toBe(autoSessionKey("pi", "/w/app"));
});

test("bytes are counted without TextEncoder, which the app's script engine doesn't have", async () => {
  const { autoSessionKey, sanitizeDigest } = await timelineModule();
  // The same formula over TextEncoder's bytes, for characters of one to four bytes and half a pair.
  const reference = (s: string) => {
    let h1 = 0x811c9dc5, h2 = 0x050c5d1f;
    for (const b of new TextEncoder().encode(s)) { h1 = Math.imul(h1 ^ b, 0x01000193) >>> 0; h2 = Math.imul(h2 ^ ((b + 0x9e) & 0xff), 0x01000193) >>> 0; }
    return [h1, h2].map((h) => (h >>> 0).toString(16).padStart(8, "0")).join("");
  };
  const keys = ["/w/app", "/w/\x7f\x80", "/w/\u07ff\u0800", "/w/é", "/w/日本\uffff", "/w/😀\u{10ffff}", "/w/\ud83d", "/w/\ude00"].map((cwd) => [cwd, `auto_pi_${reference(`pi:${cwd}`)}`]);
  // Bun has a TextEncoder; the app doesn't, so it goes while the mod's code runs.
  const had = globalThis.TextEncoder;
  try {
    (globalThis as any).TextEncoder = undefined;
    for (const [cwd, key] of keys) expect(autoSessionKey("pi", cwd)).toBe(key);
    // Cut between characters, at the last one that fits whole.
    for (const [max, out] of [[10, "aé日😀"], [9, "aé日"], [6, "aé日"], [5, "aé"], [3, "aé"], [2, "a"], [0, ""]] as const) expect(sanitizeDigest("aé日😀", max)).toBe(out);
  } finally { globalThis.TextEncoder = had; }
  const root = fileURLToPath(new URL("../../defaults/", import.meta.url));
  const files = [...new Bun.Glob("**/*.js").scanSync(root)];
  expect(files.length).toBeGreaterThan(50);
  for (const f of files) expect([f, /new Text(En|De)coder/.test(await readFile(root + f, "utf8"))]).toEqual([f, false]);
});

test("hidden-char regexes strip Cf, Cc, plane-14 tags, and line separators", async () => {
  const { sanitizeDigest, sessionOf, parseRecap } = await timelineModule();
  expect(sanitizeDigest("a\t\u0000\u00ad\u061c\u200b\u2028\u2029\u{e0001}\u{e007f}\ufeffb\nc")).toBe("ab\nc");
  expect(sessionOf(`auto:pi:/w/a\u{e0041}b`)).toBeNull();
  expect(parseRecap("ok\u{e0041}\u2028line\n- Item: val\u061c\u{e007f}ue")).toEqual({
    lead: "ok line",
    items: [{ label: "Item", text: "val ue" }],
  });
});
