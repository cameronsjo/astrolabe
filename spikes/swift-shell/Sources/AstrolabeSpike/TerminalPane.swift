import AppKit
import GhosttyTerm
import QuartzCore
import ShellCore

/// Artificer dark, the app's own default (defaults/themes/artificer-dark.json).
let artificerDark = Theme(
    foreground: RGB(0xE8E6E1), background: RGB(0x313540), cursor: RGB(0xDBBB6F),
    ansi: [
        0x5F6576, 0xD07A72, 0x6FAE82, 0xDBBB6F, 0xC4808A, 0x9070D0, 0x7DA6A4, 0xE8E6E1,
        0x9AA2B3, 0xE6A8A2, 0x7AB88C, 0xE3C885, 0xD9A6AE, 0xB095E0, 0x9BC1BF, 0xF5EAD0,
    ].map { RGB($0) })

func now() -> Double { CACurrentMediaTime() }

/// What the bench reads. Costs an append a frame.
struct FrameLog {
    var starts: [Double] = []
    /// The main thread's time in a frame, and the part of it spent waiting for the screen's next buffer.
    var mainMs: [Double] = []
    var waitMs: [Double] = []
    var presented: [Double] = []
    /// Key pressed to: its echo reaching the engine, the frame holding it handed to the GPU.
    var echoMs: [Double] = []
    var keyMs: [Double] = []
    var resizes = 0
}

/// One herdr-core terminal in an AppKit scroll view: the system does the scrollbar, momentum
/// and rubber band; the grid is drawn where the scroll view says, to the pixel.
@MainActor
final class TerminalPane: NSScrollView {
    let grid: GridView
    private let content = TerminalContent()
    private var following = true
    private var laying = false

    init(core: HcClient) {
        grid = GridView(core: core)
        super.init(frame: .zero)
        content.grid = grid
        documentView = content
        drawsBackground = false
        contentView.drawsBackground = false
        hasVerticalScroller = true
        scrollerStyle = .overlay
        verticalScrollElasticity = .allowed
        horizontalScrollElasticity = .none
        automaticallyAdjustsContentInsets = false
        contentView.postsBoundsChangedNotifications = true
        // Behind the (transparent) clip view: it stays put and draws the moved rows itself.
        addSubview(grid, positioned: .below, relativeTo: contentView)
        NotificationCenter.default.addObserver(self, selector: #selector(moved), name: NSView.boundsDidChangeNotification, object: contentView)
        grid.beforeDraw = { [weak self] in self?.followOutput() }
        grid.typed = { [weak self] in self?.scrollToEnd() }
    }

    @available(*, unavailable) required init?(coder: NSCoder) { fatalError() }

    override func tile() {
        super.tile()
        grid.frame = bounds
        followOutput()
    }

    private var end: CGFloat { max(0, content.frame.height - contentView.bounds.height) }

    /// The content's height follows the scrollback; a view at the end stays at the end.
    private func followOutput() {
        guard !laying, grid.terminal != nil else { return }
        laying = true
        defer { laying = false }
        let height = max(contentView.bounds.height, grid.contentHeight)
        if content.frame.height != height || content.frame.width != contentView.bounds.width {
            content.setFrameSize(NSSize(width: contentView.bounds.width, height: height))
        }
        if following, abs(contentView.bounds.origin.y - end) > 0.01 {
            contentView.scroll(to: NSPoint(x: 0, y: end))
            reflectScrolledClipView(contentView)
        }
        grid.offset = contentView.bounds.origin.y
    }

    @objc private func moved() {
        guard !laying else { return }
        following = contentView.bounds.origin.y >= end - 1
        grid.offset = contentView.bounds.origin.y
        grid.wake()
    }

    func scrollToEnd() {
        guard !following else { return }
        following = true
        followOutput()
        grid.wake()
    }

    override func scrollWheel(with event: NSEvent) {
        if !grid.wheel(event) { super.scrollWheel(with: event) }
    }
}

/// Takes the clicks over the grid and hands it the keyboard.
private final class TerminalContent: NSView {
    weak var grid: GridView?
    override var isFlipped: Bool { true }
    override func mouseDown(with event: NSEvent) { window?.makeFirstResponder(grid) }
}

@MainActor
final class GridView: NSView, @preconcurrency NSTextInputClient {
    private let core: HcClient
    private(set) var terminal: Terminal?
    private(set) var address: String?
    private var channel: UInt32?
    private var renderer: Renderer
    private var link: CADisplayLink?
    private var idleTicks = 0
    private var lastDraw = 0.0
    private var marked = NSMutableAttributedString()
    private var inserted: String?
    private var wheelRest: CGFloat = 0
    private var attachTurn = 0
    /// Set on the reader thread, cleared by the draw: many reads, one wake.
    private let pending = Flag()
    private let inset = CGPoint(x: 8, y: 6)
    var offset: CGFloat = 0
    var beforeDraw: () -> Void = {}
    var typed: () -> Void = {}
    var ended: (String) -> Void = { _ in }
    var recording = false
    var log = FrameLog()
    private var waitingKeys: [Double] = []
    private let echo = EchoClock()
    var parsed: Int { echo.total }
    var parseWork: (chunks: Int, seconds: Double) { echo.work }

    init(core: HcClient) {
        self.core = core
        renderer = Renderer(fontSize: 14, scale: NSScreen.main?.backingScaleFactor ?? 2)
        super.init(frame: .zero)
        wantsLayer = true
        layerContentsRedrawPolicy = .never
    }

    @available(*, unavailable) required init?(coder: NSCoder) { fatalError() }

    override var isFlipped: Bool { true }
    override var acceptsFirstResponder: Bool { true }
    override var isOpaque: Bool { true }
    private var metal: CAMetalLayer { layer as! CAMetalLayer }
    private var scale: CGFloat { window?.backingScaleFactor ?? 2 }

    override func makeBackingLayer() -> CALayer {
        let layer = CAMetalLayer()
        layer.device = renderer.device
        layer.pixelFormat = .bgra8Unorm
        layer.colorspace = CGColorSpace(name: CGColorSpace.sRGB)
        layer.framebufferOnly = false  // the bench reads frames back
        layer.maximumDrawableCount = 3
        return layer
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        link?.invalidate()
        link = nil
        guard window != nil else { return }
        link = displayLink(target: self, selector: #selector(tick))
        link?.add(to: .main, forMode: .common)
        viewDidChangeBackingProperties()
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        metal.contentsScale = scale
        renderer.setFont(size: 14, scale: scale)
        fit()
    }

    override func setFrameSize(_ size: NSSize) {
        super.setFrameSize(size)
        fit()
    }

    // MARK: size

    private var size: (cols: Int, rows: Int) {
        let m = renderer.metrics
        return (
            max(2, Int((bounds.width - inset.x * 2) * scale) / m.width),
            max(1, Int((bounds.height - inset.y * 2) * scale) / m.height)
        )
    }

    /// Everything the scroll view has to cover, in points.
    var contentHeight: CGFloat {
        guard let terminal else { return 0 }
        let bar = terminal.scrollbar
        return bounds.height + CGFloat((bar.total - bar.length) * renderer.metrics.height) / scale
    }

    private func fit() {
        guard bounds.width > 40, bounds.height > 20 else { return }
        metal.drawableSize = CGSize(width: bounds.width * scale, height: bounds.height * scale)
        guard let terminal else { return }
        let (cols, rows) = size
        if cols != terminal.cols || rows != terminal.rows {
            terminal.resize(cols: cols, rows: rows, cellWidth: renderer.metrics.width, cellHeight: renderer.metrics.height)
            if let channel { core.resize(channel, cols: UInt16(cols), rows: UInt16(rows)) }
            if recording { log.resizes += 1 }
        }
        // In the same transaction as the window's own resize, or the grid trails the edge.
        draw(withTransaction: window?.inLiveResize == true || recording)
    }

    // MARK: herdr-core

    func attach(_ address: String) {
        guard address != self.address else { return }
        if let channel { core.detach(channel) }
        channel = nil
        attachTurn += 1
        let turn = attachTurn
        self.address = address
        let (cols, rows) = size
        let m = renderer.metrics
        let terminal = Terminal(cols: cols, rows: rows, theme: artificerDark)
        terminal.resize(cols: cols, rows: rows, cellWidth: m.width, cellHeight: m.height)
        self.terminal = terminal
        let display: [String: Any] = [
            "fg": artificerDark.foreground.hex, "bg": artificerDark.background.hex, "cursor": artificerDark.cursor.hex,
            "cell": [m.width, m.height],
        ]
        let ready = Box<UInt32>()
        let (core, pending, echo) = (core, pending, echo)
        core.attach(address, cols: UInt16(cols), rows: UInt16(rows), display: display) { [weak self] result in
            switch result {
            case .success(let channel):
                ready.value = channel
                DispatchQueue.main.async {
                    guard let self else { return }
                    guard self.attachTurn == turn else { return core.detach(channel) }
                    self.channel = channel
                    core.focus(channel, true)
                    let (cols, rows) = self.size  // it may have changed while the core answered
                    core.resize(channel, cols: UInt16(cols), rows: UInt16(rows))
                }
            case .failure(let error): DispatchQueue.main.async { self?.ended(error.description) }
            }
        } deliver: { [weak self] item in
            switch item {
            case .data(let bytes):
                // On the reader thread: the main thread never parses output.
                // In pieces, so a frame never waits for a whole read to be parsed.
                let began = now()
                var answer = Data()
                var rest = bytes[...]
                while !rest.isEmpty {
                    answer += terminal.write(Data(rest.prefix(16 * 1024)))
                    rest = rest.dropFirst(16 * 1024)
                }
                echo.arrived(bytes.count, parsing: now() - began)
                if let channel = ready.value {
                    core.credit(channel, bytes.count)
                    core.engineReply(channel, answer)
                }
                if pending.raise() { DispatchQueue.main.async { self?.wake() } }
            case .closed(let why): DispatchQueue.main.async { self?.ended("The program ended. \(why)") }
            case .lost: DispatchQueue.main.async { self?.ended("herdr-core went away; the program keeps running.") }
            }
        }
    }

    // MARK: drawing

    /// Something changed. Draws at once when the last frame is old, else on the next refresh.
    func wake() {
        idleTicks = 0
        link?.isPaused = false
        if now() - lastDraw > 0.02 { draw(withTransaction: false) } else { pending.set() }
    }

    @objc private func tick() {
        if pending.isRaised {
            idleTicks = 0
            draw(withTransaction: false)
        } else {
            idleTicks += 1
            if idleTicks > 30 { link?.isPaused = true }  // an idle terminal costs nothing
        }
    }

    private var position: (row: Int, shift: CGFloat) {
        let height = CGFloat(renderer.metrics.height)
        let pixels = (offset * scale).rounded()
        guard pixels > 0 else { return (0, pixels) }  // the rubber band above the first row
        let row = Int(pixels / height)
        return (row, pixels - CGFloat(row) * height)
    }

    func draw(withTransaction: Bool) {
        guard let terminal, bounds.width > 40, metal.drawableSize.width > 0 else { return }
        let began = now()
        let echoed = echo.take()
        pending.clear()
        beforeDraw()
        var (row, shift) = position
        let bar = terminal.scrollbar
        let last = bar.total - bar.length
        if row > last { (row, shift) = (last, shift + CGFloat((row - last) * renderer.metrics.height)) }
        terminal.scroll(toRow: row)
        let screen = terminal.screen()
        metal.presentsWithTransaction = withTransaction
        let asked = now()
        guard let drawable = metal.nextDrawable() else { return }
        let waited = now() - asked
        let keys = echoed != nil ? waitingKeys : []
        if echoed != nil { waitingKeys = [] }
        let logging = recording
        let commands = renderer.draw(
            screen, into: drawable.texture, shift: shift, inset: CGPoint(x: inset.x * scale, y: inset.y * scale),
            focused: window?.firstResponder === self && window?.isKeyWindow == true
        ) { commands in
            if logging {
                drawable.addPresentedHandler { [weak self] d in
                    let at = d.presentedTime
                    DispatchQueue.main.async { if at > 0 { self?.log.presented.append(at) } }
                }
            }
            if !withTransaction { commands.present(drawable) }
        }
        if withTransaction {
            commands.waitUntilScheduled()
            drawable.present()
        }
        lastDraw = now()
        if logging {
            log.starts.append(began)
            log.mainMs.append((lastDraw - began) * 1000)
            log.waitMs.append(waited * 1000)
            if let echoed { for key in keys { log.echoMs.append((echoed - key) * 1000) } }
            for key in keys { log.keyMs.append((lastDraw - key) * 1000) }
        }
    }

    /// The frame on screen, for the bench's pictures.
    func picture() -> CGImage? {
        guard let terminal else { return nil }
        let d = MTLTextureDescriptor.texture2DDescriptor(
            pixelFormat: .bgra8Unorm, width: Int(metal.drawableSize.width), height: Int(metal.drawableSize.height), mipmapped: false)
        d.usage = [.renderTarget, .shaderRead]
        d.storageMode = .shared
        guard let texture = renderer.device.makeTexture(descriptor: d) else { return nil }
        let (_, shift) = position
        renderer.draw(terminal.screen(), into: texture, shift: shift, inset: CGPoint(x: inset.x * scale, y: inset.y * scale), focused: true) { _ in }
            .waitUntilCompleted()
        let row = d.width * 4
        var bytes = [UInt8](repeating: 0, count: row * d.height)
        texture.getBytes(&bytes, bytesPerRow: row, from: MTLRegionMake2D(0, 0, d.width, d.height), mipmapLevel: 0)
        let info = CGImageAlphaInfo.noneSkipFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
        guard let provider = CGDataProvider(data: Data(bytes) as CFData) else { return nil }
        return CGImage(
            width: d.width, height: d.height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: row, space: CGColorSpace(name: CGColorSpace.sRGB)!,
            bitmapInfo: CGBitmapInfo(rawValue: info), provider: provider, decode: nil, shouldInterpolate: false, intent: .defaultIntent)
    }

    // MARK: keyboard

    override func becomeFirstResponder() -> Bool {
        if let channel { core.focus(channel, true) }
        wake()
        return true
    }

    override func resignFirstResponder() -> Bool {
        if let channel { core.focus(channel, false) }
        wake()
        return true
    }

    private func send(_ bytes: Data) {
        guard let channel, !bytes.isEmpty else { return }
        if recording {
            waitingKeys.append(now())
            echo.expect()
        }
        core.input(channel, bytes)
        typed()
    }

    override func keyDown(with event: NSEvent) {
        guard let terminal else { return }
        let composing = marked.length > 0
        inserted = nil
        // The input method first: dead keys, accents, and Japanese or Chinese candidates.
        interpretKeyEvents([event])
        if marked.length > 0 || (composing && inserted == nil) { return wake() }
        if composing, let text = inserted { return send(Data(text.utf8)) }
        var mods: Terminal.Mods = []
        let flags = event.modifierFlags
        if flags.contains(.shift) { mods.insert(.shift) }
        if flags.contains(.control) { mods.insert(.control) }
        if flags.contains(.option) { mods.insert(.option) }
        if flags.contains(.command) { mods.insert(.command) }
        if flags.contains(.capsLock) { mods.insert(.capsLock) }
        // With Control down AppKit's characters are the control code; the encoder wants the letter.
        let text = inserted ?? (flags.contains(.control) ? event.charactersIgnoringModifiers : event.characters) ?? ""
        let plain = event.characters(byApplyingModifiers: [])?.unicodeScalars.first
        send(terminal.key(event.keyCode, mods: mods, text: text, unshifted: plain, repeated: event.isARepeat))
    }

    /// Text for the program as it is: a paste, or the bench's commands.
    func insert(_ bytes: Data) { send(bytes) }

    @objc func paste(_ sender: Any?) {
        guard let terminal, let text = NSPasteboard.general.string(forType: .string) else { return }
        send(terminal.paste(text))
    }

    /// True when the program takes the wheel itself.
    func wheel(_ event: NSEvent) -> Bool {
        guard let terminal, let channel else { return false }
        let m = renderer.metrics
        let at = convert(event.locationInWindow, from: nil)
        let (column, row) = (Int((at.x - inset.x) * scale) / m.width, Int((at.y - inset.y) * scale) / m.height)
        let step = { (up: Bool) in terminal.wheel(up: up, column: max(0, column), row: max(0, row), cellWidth: m.width, cellHeight: m.height) }
        guard case .program = step(event.scrollingDeltaY > 0) else { return false }
        wheelRest += event.hasPreciseScrollingDeltas ? event.scrollingDeltaY * scale / CGFloat(m.height) : event.scrollingDeltaY
        while abs(wheelRest) >= 1 {
            let up = wheelRest > 0
            if case .program(let bytes) = step(up) { core.input(channel, bytes) }
            wheelRest -= up ? 1 : -1
        }
        return true
    }

    // MARK: NSTextInputClient

    func insertText(_ string: Any, replacementRange: NSRange) {
        inserted = (inserted ?? "") + ((string as? NSAttributedString)?.string ?? string as? String ?? "")
        marked = NSMutableAttributedString()
    }

    /// Keys with no text come here; the encoder sends them, so nothing beeps.
    override func doCommand(by selector: Selector) {}

    func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
        marked = NSMutableAttributedString(string: (string as? NSAttributedString)?.string ?? string as? String ?? "")
    }

    func unmarkText() { marked = NSMutableAttributedString() }
    func selectedRange() -> NSRange { NSRange(location: NSNotFound, length: 0) }
    func markedRange() -> NSRange { marked.length > 0 ? NSRange(location: 0, length: marked.length) : NSRange(location: NSNotFound, length: 0) }
    func hasMarkedText() -> Bool { marked.length > 0 }
    func attributedSubstring(forProposedRange range: NSRange, actualRange: NSRangePointer?) -> NSAttributedString? { nil }
    func validAttributesForMarkedText() -> [NSAttributedString.Key] { [] }
    func characterIndex(for point: NSPoint) -> Int { 0 }

    /// Where the candidate window goes: under the cursor.
    func firstRect(forCharacterRange range: NSRange, actualRange: NSRangePointer?) -> NSRect {
        let m = renderer.metrics
        let cursor = terminal?.screen().cursor
        let at = CGRect(
            x: inset.x + CGFloat((cursor?.x ?? 0) * m.width) / scale, y: inset.y + CGFloat((cursor?.y ?? 0) * m.height) / scale,
            width: CGFloat(m.width) / scale, height: CGFloat(m.height) / scale)
        return window?.convertToScreen(convert(at, to: nil)) ?? .zero
    }
}

/// A flag two threads share.
final class Flag: @unchecked Sendable {
    private let lock = NSLock()
    private var up = false
    /// True when it was down.
    func raise() -> Bool { lock.withLock { defer { up = true }; return !up } }
    func set() { lock.withLock { up = true } }
    func clear() { lock.withLock { up = false } }
    var isRaised: Bool { lock.withLock { up } }
}

final class Box<T>: @unchecked Sendable { var value: T? }

/// When the first output after a key press arrived, noted on the reader thread.
final class EchoClock: @unchecked Sendable {
    private let lock = NSLock()
    private var expecting = false
    private var at: Double?
    private var bytes = 0
    private var chunks = 0
    private var parsing = 0.0
    func expect() { lock.withLock { expecting = true } }
    func arrived(_ count: Int, parsing seconds: Double) {
        lock.withLock {
            bytes += count
            chunks += 1
            parsing += seconds
            if expecting { (at, expecting) = (now(), false) }
        }
    }
    func take() -> Double? { lock.withLock { defer { at = nil }; return at } }
    /// Bytes parsed since the terminal opened.
    var total: Int { lock.withLock { bytes } }
    /// How many pieces those bytes came in, and the seconds spent parsing them.
    var work: (chunks: Int, seconds: Double) { lock.withLock { (chunks, parsing) } }
}
