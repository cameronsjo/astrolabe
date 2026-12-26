import AppKit
import ShellCore
import SwiftUI

/// Drives the real window through typing, scrolling, a flood, a resize and a long chat, and
/// writes what each cost. `SPIKE_BENCH=<folder>` turns it on; scripts/ci-check runs it.
@MainActor
final class Bench {
    private unowned let shell: ShellWindow
    private let out: URL
    private var results: [String: Any] = [:]
    private var grid: GridView { shell.pane.grid }

    init(shell: ShellWindow, out: URL) { (self.shell, self.out) = (shell, out) }

    func start() { Task { await run() } }

    private func run() async {
        try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        let watchdog = Task.detached {
            try? await Task.sleep(for: .seconds(150))
            if !Task.isCancelled { FileHandle.standardError.write(Data("bench: still running after 150 s\n".utf8)); exit(3) }
        }
        let screen = shell.window.screen
        results["display"] = ["hz": screen?.maximumFramesPerSecond ?? 0, "scale": shell.window.backingScaleFactor, "device": MTLCreateSystemDefaultDevice()?.name ?? "none"]
        guard await openTerminal(["/bin/bash", "--noprofile", "--norc"]) else { return finish("no terminal came up") }
        results["core"] = shell.model.core.hello["version"] ?? "unknown"

        type("export PS1='$ '; clear; ls -la /usr/bin | head -200; printf '\\e[1mbold\\e[0m \\e[3mitalic\\e[0m \\e[4munderline\\e[0m \\e[7minverse\\e[0m \\e[38;2;219;187;111mtruecolor\\e[0m wide:漢字 emoji:🦀 box:┌─┐ ligature: != =>\\n'\r")
        await sleep(1.5)
        openChat()
        await sleep(1)
        results["window"] = ["width": shell.window.frame.width, "height": shell.window.frame.height, "cols": grid.terminal?.cols ?? 0, "rows": grid.terminal?.rows ?? 0]
        picture("01-window")

        await typing()
        await scrolling()
        await flood()
        await resizing()
        await chat()
        watchdog.cancel()
        finish(nil)
    }

    private func finish(_ problem: String?) {
        if let problem { results["problem"] = problem }
        if let note = shell.model.terminalNote { results["terminal_note"] = note }
        let json = try? JSONSerialization.data(withJSONObject: results, options: [.prettyPrinted, .sortedKeys])
        try? json?.write(to: out.appendingPathComponent("results.json"))
        exit(problem == nil ? 0 : 1)
    }

    // MARK: steps

    private func openTerminal(_ argv: [String]) async -> Bool {
        let before = grid.address
        shell.model.newTerminal(argv, folder: NSTemporaryDirectory())
        for _ in 0..<60 {
            await sleep(0.1)
            if grid.address != before, grid.address != nil, grid.terminal?.screen().cursor != nil {
                await sleep(0.5)
                return true
            }
        }
        return false
    }

    /// Keys go through the window as real events, so the input method and the encoder both run.
    private func press(_ character: String, code: UInt16) {
        for kind in [NSEvent.EventType.keyDown, .keyUp] {
            guard let event = NSEvent.keyEvent(
                with: kind, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: shell.window.windowNumber,
                context: nil, characters: character, charactersIgnoringModifiers: character, isARepeat: false, keyCode: code)
            else { continue }
            if kind == .keyDown { grid.keyDown(with: event) } else { grid.keyUp(with: event) }
        }
    }

    private func type(_ text: String) {
        grid.insert(Data(text.utf8))
    }

    private func typing() async {
        type("clear; cat\r")
        await sleep(0.5)
        begin()
        let keys: [(String, UInt16)] = [("a", 0), ("s", 1), ("d", 2), ("f", 3), ("g", 5), ("h", 4), (" ", 49)]
        for i in 0..<150 {
            let (c, code) = keys[i % keys.count]
            press(c, code: code)
            await sleep(0.033)
        }
        let log = end()
        results["typing"] = [
            "keys": 150, "answered": log.keyMs.count, "key_to_echo_ms": spread(log.echoMs), "key_to_frame_ms": spread(log.keyMs),
            "frame_main_ms": spread(log.mainMs), "screen_wait_ms": spread(log.waitMs),
        ]
        type("\u{04}")
        press("\u{03}", code: 8)
        await sleep(0.3)
        _ = await openTerminal(["/bin/bash", "--noprofile", "--norc"])
    }

    /// Moves the scroll view as a trackpad does: a few points every refresh, up and then down.
    private func scrolling() async {
        type("export PS1='$ '; for i in $(seq 1 1800); do printf '\\e[3%dm%5d\\e[0m the agent read the diff, ran the tests and wrote a careful patch %d\\n' $((i%7+1)) $i $((i*7)); done\r")
        await sleep(2.5)
        let clip = shell.pane.contentView
        begin()
        let cpu = mainCPU()
        let from = now()
        var step = 0
        while now() - from < 4 {
            let delta: CGFloat = now() - from < 2 ? -13.5 : 13.5
            clip.scroll(to: NSPoint(x: 0, y: max(0, clip.bounds.origin.y + delta)))
            shell.pane.reflectScrolledClipView(clip)
            step += 1
            if step == 60 { picture("02-scrolled") }
            await refresh()
        }
        let took = now() - from
        let used = mainCPU() - cpu
        let log = end()
        results["scroll"] = report(log, took: took, cpu: used)
        shell.pane.scrollToEnd()
    }

    private func flood() async {
        // 40 MB of colored lines, faster than any screen can show.
        type("clear; yes $'\\e[32mthe quick brown fox\\e[0m reads the diff and writes a careful patch for the failing test' | head -c 40000000; echo end$((40+2))\r")
        begin()
        let cpu = mainCPU()
        let (from, before, work) = (now(), grid.parsed, grid.parseWork)
        // The core sends a viewer that falls behind less than the program printed, so the last line
        // on screen is the end, and not a count of bytes.
        var ended = false
        while !ended, now() - from < 20 {
            await sleep(0.05)
            ended = grid.terminal?.screen().lines.contains { $0.cells.map(\.text).joined().contains("end42") } ?? false
        }
        let took = now() - from
        let used = mainCPU() - cpu
        let mb = Double(grid.parsed - before) / 1e6
        let log = end()
        var r = report(log, took: took, cpu: used)
        (r["ended"], r["seconds"], r["mb_received"]) = (ended, round2(took), round2(mb))
        (r["chunks"], r["parse_s"]) = (grid.parseWork.chunks - work.chunks, round2(grid.parseWork.seconds - work.seconds))
        results["flood"] = r
    }

    private func resizing() async {
        begin()
        let cpu = mainCPU()
        let from = now()
        var frame = shell.window.frame
        var step = 0
        while now() - from < 3 {
            frame.size.width = 1100 + 180 * cos(Double(step) / 20)
            frame.size.height = 720 + 90 * cos(Double(step) / 14)
            shell.window.setFrame(frame, display: true)
            step += 1
            await refresh()
        }
        let took = now() - from
        let used = mainCPU() - cpu
        let log = end()
        var r = report(log, took: took, cpu: used)
        (r["window_sizes"], r["grid_sizes"]) = (step, log.resizes)
        results["resize"] = r
        frame.size = NSSize(width: 1280, height: 852)
        shell.window.setFrame(frame, display: true)
        await sleep(0.3)
    }

    // MARK: chat

    /// With a relay: a real session over session.sock. Without: only the bench's own events.
    private func openChat() {
        if ProcessInfo.processInfo.environment["SPIKE_SESSION_ID"] == nil { return }
        shell.model.open(session: ProcessInfo.processInfo.environment["SPIKE_SESSION_ID"]!)
        shell.model.say("Which tests are failing, and why?")
    }

    private func chat() async {
        results["relay"] = [
            "rows": shell.model.rows.count, "state": shell.model.sessionState, "note": shell.model.relayNote ?? "",
            "reply": shell.model.rows.contains { if case .reply = $0.body { true } else { false } },
        ] as [String: Any]
        // A long transcript, then a reply that streams into its end: 500 rows, and 2,000.
        var seq: UInt64 = 1_000_000
        var sizes: [String: Any] = [:]
        shell.model.session = shell.model.session ?? "bench"
        for target in [500, 2000] {
            var events: [RelayEvent] = []
            var n = shell.model.rows.count
            while n < target {
                seq += 4
                events.append(RelayEvent(event: ["type": "user.message", "clientId": "b\(seq)", "text": "Question \(n): does the parser keep its place?"], seq: seq)!)
                events.append(RelayEvent(event: ["type": "tool.call", "toolUseId": "b\(seq)", "name": "Bash", "input": ["command": "cargo test parser_\(n)"]], seq: seq + 1)!)
                events.append(RelayEvent(event: ["type": "tool.result", "toolUseId": "b\(seq)", "output": "test result: ok"], seq: seq + 2)!)
                events.append(RelayEvent(event: ["type": "turn.delta", "messageId": "b\(seq)", "kind": "text", "delta": "It does. The `offset` is **saved** before each read, so a partial line is tried again from its start. \(n)"], seq: seq + 3)!)
                n += 3
            }
            shell.model.feed(events)
            await sleep(1.5)
            let ticks = Ticker(window: shell.window)
            let (cpu, from, folds) = (mainCPU(), now(), shell.model.folds)
            for i in 0..<120 {
                seq += 1
                shell.model.feed([RelayEvent(event: ["type": "turn.delta", "messageId": "live\(target)", "kind": "text", "delta": i % 12 == 11 ? "\n" : "word\(i) and "], seq: seq)!])
                await sleep(0.033)
            }
            let took = now() - from
            sizes["\(shell.model.rows.count) rows"] = [
                "deltas": 120, "folds": shell.model.folds - folds, "main_ms_per_s": round2((mainCPU() - cpu) * 1000 / took),
                "main_ms_per_delta": round2((mainCPU() - cpu) * 1000 / 120), "refresh_gap_ms": spread(ticks.stop()),
            ] as [String: Any]
            if target == 500 { picture("03-chat") }
        }
        results["chat_stream"] = sizes
    }

    // MARK: measuring

    private func begin() {
        grid.log = FrameLog()
        grid.recording = true
    }

    private func end() -> FrameLog {
        grid.recording = false
        return grid.log
    }

    private func report(_ log: FrameLog, took: Double, cpu: Double) -> [String: Any] {
        var r: [String: Any] = [
            "frames": log.starts.count, "frames_per_s": round2(Double(log.starts.count) / took), "frame_main_ms": spread(log.mainMs),
            "screen_wait_ms": spread(log.waitMs), "main_ms_per_s": round2(cpu * 1000 / took),
        ]
        if log.presented.count > 1 { r["presented_gap_ms"] = spread(zip(log.presented.dropFirst(), log.presented).map { ($0 - $1) * 1000 }) }
        return r
    }

    private func spread(_ values: [Double]) -> [String: Double] {
        guard !values.isEmpty else { return [:] }
        let v = values.sorted()
        let at = { (p: Double) in self.round2(v[min(v.count - 1, Int(Double(v.count) * p))]) }
        return ["p50": at(0.5), "p95": at(0.95), "max": round2(v.last!)]
    }

    private func round2(_ x: Double) -> Double { (x * 100).rounded() / 100 }

    /// Seconds of CPU the main thread has used.
    private func mainCPU() -> Double { Double(clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID)) / 1e9 }

    private func sleep(_ seconds: Double) async { try? await Task.sleep(for: .seconds(seconds)) }

    /// Until the display's next refresh.
    private func refresh() async {
        let ticker = Ticker(window: shell.window)
        await ticker.next()
        _ = ticker.stop()
    }

    // MARK: pictures

    /// The window as this process can draw it: AppKit and SwiftUI into a bitmap, the terminal's
    /// own frame on top (Metal content is not part of a view's cached drawing). System materials
    /// come out flat here; ci-check also asks the OS for a real screenshot.
    private func picture(_ name: String) {
        guard let view = shell.window.contentView?.superview ?? shell.window.contentView,
            let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds)
        else { return }
        view.cacheDisplay(in: view.bounds, to: rep)
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
        if let frame = grid.picture() {
            var at = grid.convert(grid.bounds, to: view)
            if view.isFlipped { at.origin.y = view.bounds.height - at.maxY }
            NSGraphicsContext.current?.cgContext.draw(frame, in: at)
        }
        NSGraphicsContext.restoreGraphicsState()
        try? rep.representation(using: .png, properties: [:])?.write(to: out.appendingPathComponent("\(name).png"))
        // The real screen, where this process may read it.
        let shot = Process()
        shot.executableURL = URL(fileURLWithPath: "/usr/sbin/screencapture")
        shot.arguments = ["-x", "-o", "-l", "\(shell.window.windowNumber)", out.appendingPathComponent("\(name)-screen.png").path]
        try? shot.run()
        shot.waitUntilExit()
    }
}

/// Counts the display's refreshes as the main thread sees them: a long gap is a stall.
@MainActor
private final class Ticker: NSObject {
    private var link: CADisplayLink?
    private var last = 0.0
    private var gaps: [Double] = []
    private var waiting: CheckedContinuation<Void, Never>?

    init(window: NSWindow) {
        super.init()
        link = window.displayLink(target: self, selector: #selector(tick))
        link?.add(to: .main, forMode: .common)
    }

    @objc private func tick() {
        let at = now()
        if last > 0 { gaps.append((at - last) * 1000) }
        last = at
        waiting?.resume()
        waiting = nil
    }

    func next() async { await withCheckedContinuation { waiting = $0 } }

    func stop() -> [Double] {
        link?.invalidate()
        link = nil
        return gaps
    }
}
