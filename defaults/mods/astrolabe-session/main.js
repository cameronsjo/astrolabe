// FORK(astrolabe-session): Thin mod hosting the native GPUI `sessionView(id)`
// component from `herdr-native`. No session text, prompts, or stream events
// pass through mod JavaScript.

import { View, div } from "gpui-kit";
import { sessionView } from "herdr-native";
import { props, shared } from "herdr";

export default class AstrolabeSessionPane extends View {
  render() {
    const id = props()?.session ?? "";
    // The view reads the text look itself (src/fork/text_look.rs); reading it here draws it again on a change.
    shared("astrolabe.chat.text");
    return div().size_full().child(sessionView(String(id)));
  }
}
