// FORK(move): Cmd+Shift+T's way to the Parked list, which is a tab of the tray (astrolabe-asks/tray.js).
// A key can only mod.open a mod by name, so this opens as a 1x1 popup, asks for the tray and goes
// (park-pane's pattern).

import { View, div } from "gpui-kit";
import { run, props, closeOverlay, checking } from "herdr";

export default class Parked extends View {
  init(_props, cx) {
    if (checking()) return;
    // The popup goes first: the tray opened over it would close with it.
    cx.timer.after(0, () => {
      const id = props()?.overlay;
      if (id) closeOverlay(id);
      run("astrolabe-asks.parked");
    });
  }

  render() {
    return div();
  }
}
