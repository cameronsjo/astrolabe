// FORK(blank-shell): whether nobody used a shell, so closing it needs no notice and nothing to undo.
// Byte copies live in park-pane (⌘W) and astrolabe-tabs (a tab's ✕), since a mod can't import another's
// code; scripts/fork-mods.test.ts pins them equal.

// `id`'s terminal when it is an unnamed shell at its prompt that nothing depends on, else null.
export function idleTerminal(all, id) {
  if (!id || id.includes("/")) return null;
  const t = all.find((x) => x.address === id);
  const fg = t?.foreground;
  const atPrompt = fg?.pid != null && fg.pid === t.pid && Array.isArray(fg.argv) && fg.argv.length > 0
    && fg.argv.slice(1).every((a) => /^-[^c-]*$/.test(a) || a === "--login");
  const plain = t?.program?.shell === true && t.status == null && !t.name && !t.parent && !t.labels?.["herdr.pinned"];
  return plain && atPrompt && !all.some((x) => x.parent === id) ? t : null;
}

// Whether nobody used the shell: its text (`hc read`) is one prompt, one or two lines past the login line,
// that ends in the prompt's sign with nothing typed after it, and it has no child (`ps`'s parent ids), such
// as a job in the background. Any doubt: false. A cleared screen looks the same as a new one.
const TYPED = /[$%#>❯➜λ»](\s+\S|[^\s$%#>❯➜λ»])/; // a command after a prompt's sign, with or without a space: `~ $ cd work`, `❯cd work`
export function unused(read, ps, pid) {
  if (read?.code !== 0 || ps?.code !== 0) return false;
  const lines = read.stdout.split("\n").map((l) => l.trim()).filter((l) => l && !l.startsWith("Last login:"));
  const prompt = lines.length > 0 && lines.length <= 2 && /[$%#>❯➜λ»]$/.test(lines.at(-1)) && !lines.some((l) => TYPED.test(l));
  return prompt && !ps.stdout.split("\n").some((p) => Number(p) === pid);
}

// tab.close's arguments for `tab`, whose only pane holds a shell nobody used: `confirmed` ends it at once,
// with no notice and no undo. A space's last tab still gets the app's own question, so it never confirms.
export function closeBlank(sps, tab) {
  const alone = (sps.find((s) => (s.tabs ?? []).some((c) => c.id === tab))?.tabs ?? []).length < 2;
  return { id: tab, ...(alone ? {} : { confirmed: true }) };
}
