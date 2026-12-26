// FORK(astrolabe-tabs): the app's own full screens that stand as tabs before the space's tabs. Home is
// the only one so far. A screen is a child of the layout's work stack, not a space's tab, so its commands
// belong to the mod that turns the stack (astrolabe-projects). Another screen joins with an entry here.

// Whether the person closed Home's tab: written by astrolabe-projects' background copy, only read here.
export const HOME_CLOSED = "astrolabe-projects.home_closed";

const SCREENS = [
  { key: "home", label: "Home", icon: "mods/workspace-chrome/house.svg", child: "first-open", mod: "astrolabe-asks", part: "home", closed: HOME_CLOSED, open: "astrolabe-projects.home", close: "astrolabe-projects.home_close" },
];

// Room for a screen's tab with its name and ✕, and as its icon alone in a narrow window.
export const SCREEN_WIDTH = 116;
export const SCREEN_ICON_WIDTH = 42;

function workStack(node) {
  if (node?.id === "work-main") return node.type === "stack" ? node : null;
  for (const c of node?.children ?? []) {
    const found = workStack(c);
    if (found) return found;
  }
  return null;
}

// The screens with a tab on this layout: open ones, and the one in front whatever its record says.
// `front`: it covers the space's tabs. `closable`: false with no tab to go back to.
export function screenTabs(root, read, anyTab) {
  const stack = workStack(root);
  return SCREENS.filter((s) => (stack?.children ?? []).some((c) => c.id === s.child && c.content?.mod === s.mod && c.content.props?.part === s.part))
    .map((s) => ({ ...s, front: stack.active === s.child, closable: anyTab }))
    .filter((s) => s.front || read(s.closed) !== true);
}
