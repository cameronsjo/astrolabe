// FORK(astrolabe-doc): a click on a markdown path an agent printed opens it in a Doc pane beside
// that agent, tied to it, so a comment goes back to the agent that wrote it (CAM-2389). Only the
// astrolabe layout lists this handler (its `link_handlers`); other layouts keep their opener.
import { run } from "herdr";

const DOC = /\.(md|markdown|epub|pdf)$/i;

export function handleLink(click) {
  const { link, source } = click ?? {};
  // A remote or unresolved path has no `path`: the usual opener (or nothing) handles it.
  if (link?.kind !== "file" || !link.path || !source?.pane || !DOC.test(link.path)) return "pass";
  run("pane.split", { direction: "right", pane: source.pane, mod: "astrolabe-doc",
    props: { file: link.path, agent: source.terminal ?? null, folder: source.cwd ?? null, on: source.machine ?? null } });
  return "handled";
}
