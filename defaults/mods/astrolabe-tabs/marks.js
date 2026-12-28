// FORK(astrolabe-tabs): what a tab says of the panes in it: one small square per agent (CAM-2381), and the
// name of a tab that holds only mod panes. Pure: no herdr import.
// The sidebar tree (CAM-2380) is planned to draw the same marks from a copy of this file; once it
// has one, pin the two byte for byte in CLONED_FROM's test.
//
// Colors come from the theme, so they follow it; an agent not listed here takes ansi3.
const MARK_COLORS = { claude: "ansi5", codex: "ansi6", pi: "ansi4" };
const OTHER_AGENT = "ansi3";

export const markColor = (key, theme) => theme[MARK_COLORS[key] ?? OTHER_AGENT];

export const agentMarks = (panes, tab, theme) =>
  panes.filter((p) => p.tab === tab && p.program?.agent).map((p) => ({ pane: p.pane, color: markColor(p.program.key, theme) }));

// The name of a tab that holds mod panes and nothing else: the focused pane's, or the first one's.
// Null with a terminal or a web page in the tab, which names it as before.
export const modName = (panes, tab) => {
  const own = panes.filter((p) => p.tab === tab);
  if (!own.length || own.some((p) => !p.mod || p.terminal || p.browser)) return null;
  const pane = own.find((p) => p.focused) ?? own[0];
  return pane.name || pane.title || null;
};
