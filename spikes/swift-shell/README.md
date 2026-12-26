# Swift window spike (CAM-3350)

A small native Mac window, to prove or kill the plan for one: a sidebar, a real herdr-core terminal and a chat from the Astrolabe relay. It is a throwaway. Nothing in the app builds or loads it.

```sh
just bootstrap                      # once per checkout
spikes/swift-shell/run              # build and open it
spikes/swift-shell/run --replay     # the same, with a chat that streams from a stand-in relay
spikes/swift-shell/run --stop       # end its terminals when you're done
```

It uses its own herdr-core session, `swift-spike`. Your everyday terminals are never listed or touched.

## What to try

1. **Scroll:** run `seq 100000`, flick the trackpad, and overshoot both ends.
2. **Type:** compare it with the everyday app, side by side.
3. **Chat:** run it with `--replay`, scroll up while an answer streams, then select text.
4. **Window:** resize it, go full screen, collapse the sidebar.

## How it is built

| Part | What it uses |
|---|---|
| Window and sidebar | AppKit `NSSplitViewController`, SwiftUI inside |
| Terminal | libghostty-vt for the screen, CoreText for letters, Metal for drawing, `NSScrollView` for momentum and the bounce |
| Core | `hc connect`, the same framed stream the app uses |
| Chat | the relay's `session.sock`, protocol 1, in a SwiftUI list |

`Sources/ShellCore` holds the wire code, with no AppKit in it. Its tests run anywhere: `SPIKE_CORE_ONLY=1 swift test`.

## The chat can't reach the real relay from here

The relay answers only the program at `~/Applications/Astrolabe.app`. A second app beside it is refused, by design. So on your Mac the chat needs `--replay`. CI tests the real relay by putting the spike at that path on a throwaway runner. If the native plan goes ahead, its app has to live at that path, or the relay's rule has to change, and that is a security decision.

## What CI checks

`.github/workflows/fork-swift-spike.yml` builds it on macOS 26 and runs `scripts/ci-check`:

- the relay refuses the spike from its own path;
- typing, scrolling, a 40 MB flood of output, resizing, and a chat at 500 and 2,000 rows;
- CPU and memory beside the shipped app, on the same terminal programs.

The numbers and pictures are in the run's summary and its `swift-spike` artifact. A CI Mac has no real display, no trackpad and a virtual GPU, so it can't judge smoothness or feel. That takes a person at a Mac.
