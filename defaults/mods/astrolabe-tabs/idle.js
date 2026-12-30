// FORK(astrolabe-tabs): whether closing a tab would end anything. A program's `shell` flag says only that
// it is a shell, so `bash deploy.sh` has it too: a terminal counts as idle when its own process is in
// front with flags alone (as parked-end's atPrompt). Anything unknown counts as running. A job sent to a
// shell's background can't be seen from here.
function atPrompt(t) {
  const fg = t.foreground, argv = Array.isArray(fg?.argv) ? fg.argv : [];
  if (!argv.length || fg.pid == null || fg.pid !== t.pid || t.program?.shell !== true || t.program?.agent === true) return false;
  return argv.slice(1).every((a) => typeof a === "string" && (a.startsWith("--") ? !a.includes("=") && !/command/i.test(a) : a.startsWith("-") && !a.includes("c")));
}

export function running(allPanes, allTerminals, tab) {
  return allPanes.some((p) => {
    if (p.tab !== tab || !p.terminal) return false;
    const t = allTerminals.find((x) => x.address === p.terminal);
    return !t || t.status != null || !atPrompt(t) || allTerminals.some((x) => x.parent === p.terminal);
  });
}
