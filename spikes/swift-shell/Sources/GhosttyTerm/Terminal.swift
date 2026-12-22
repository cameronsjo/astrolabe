import CGhosttyVt
import Foundation

public struct RGB: Equatable, Hashable, Sendable {
    public var r: UInt8, g: UInt8, b: UInt8
    public init(_ r: UInt8, _ g: UInt8, _ b: UInt8) { (self.r, self.g, self.b) = (r, g, b) }
    /// `0xRRGGBB`
    public init(_ hex: UInt32) { self.init(UInt8(hex >> 16 & 0xFF), UInt8(hex >> 8 & 0xFF), UInt8(hex & 0xFF)) }
    init(_ c: GhosttyColorRgb) { self.init(c.r, c.g, c.b) }
    var c: GhosttyColorRgb { GhosttyColorRgb(r: r, g: g, b: b) }
    public var hex: String { String(format: "#%02x%02x%02x", r, g, b) }
}

public struct Theme: Sendable {
    public var foreground, background, cursor: RGB
    public var ansi: [RGB]
    public init(foreground: RGB, background: RGB, cursor: RGB, ansi: [RGB]) {
        (self.foreground, self.background, self.cursor, self.ansi) = (foreground, background, cursor, ansi)
    }
}

public struct Cell: Equatable, Sendable {
    /// Empty for a blank cell and for the second half of a wide one.
    public var text = ""
    public var fg = RGB(0)
    public var bg: RGB?
    public var bold = false, italic = false, faint = false, underline = false, strike = false, wide = false
}

public struct RowID: Hashable, Sendable { let a: UInt64, b: UInt64 }

public struct Row: Sendable {
    /// Where the row sits: 0 is the viewport's top, -1 the row above it.
    public var y: Int
    public var id: RowID
    /// Bumped when the row's cells were read again, so a renderer keeps what it built for the rest.
    public var version: UInt64
    public var cells: [Cell]
}

public struct Cursor: Equatable, Sendable {
    public enum Shape: Sendable { case block, bar, underline, hollow }
    public var x: Int, y: Int
    public var shape: Shape
    public var color: RGB
}

public struct Screen: Sendable {
    public var cols = 0, rows = 0
    public var lines: [Row] = []
    public var cursor: Cursor?
    public var background = RGB(0)
    /// Rows captured past the viewport's edges, for a scroll that rests between two rows.
    public var above = 0, below = 0
}

/// What the engine's callbacks write into. Only touched with the terminal's lock held.
private final class Shared {
    var state: GhosttyRenderState?
    var replies = Data()
    var titleChanged = false
    var held: Date?
    var size = GhosttySizeReportSize(rows: 0, columns: 0, cell_width: 0, cell_height: 0)
}

private func shared(_ p: UnsafeMutableRawPointer?) -> Shared { Unmanaged<Shared>.fromOpaque(p!).takeUnretainedValue() }

/// libghostty-vt's terminal, fed on whichever thread the bytes arrive on and read on the main
/// thread, under one lock. It draws nothing and owns no PTY: herdr-core does.
public final class Terminal: @unchecked Sendable {
    private let lock = NSLock()
    /// Held while waiting for `lock`. An unlock followed at once by a lock wins every time, so
    /// without a queue the reader thread kept a frame waiting for as long as output kept coming.
    private let queue = NSLock()
    private var term: GhosttyTerminal?
    private var state: GhosttyRenderState?
    private var rowIterator: GhosttyRenderStateRowIterator?
    private var rowCells: GhosttyRenderStateRowCells?
    private var keys: GhosttyKeyEncoder?
    private var keyEvent: GhosttyKeyEvent?
    private var mouse: GhosttyMouseEncoder?
    private var mouseEvent: GhosttyMouseEvent?
    private let shared0 = Shared()
    private var seen: [RowID: Row] = [:]
    private var version: UInt64 = 0
    private var background: RGB
    public private(set) var cols: Int
    public private(set) var rows: Int

    public init(cols: Int, rows: Int, theme: Theme) {
        (self.cols, self.rows, background) = (max(cols, 1), max(rows, 1), theme.background)
        check(ghostty_terminal_new(nil, &term, UInt16(self.cols), UInt16(self.rows)))
        check(ghostty_render_state_new(nil, &state))
        check(ghostty_render_state_row_iterator_new(nil, &rowIterator))
        check(ghostty_render_state_row_cells_new(nil, &rowCells))
        check(ghostty_key_encoder_new(nil, &keys))
        check(ghostty_key_event_new(nil, &keyEvent))
        check(ghostty_mouse_encoder_new(nil, &mouse))
        check(ghostty_mouse_event_new(nil, &mouseEvent))
        shared0.state = state

        ghostty_terminal_set(term, GHOSTTY_TERMINAL_OPT_USERDATA, Unmanaged.passUnretained(shared0).toOpaque())
        let write: @convention(c) (GhosttyTerminal?, UnsafeMutableRawPointer?, UnsafePointer<UInt8>?, Int) -> Void = { _, data, bytes, count in
            if let bytes, count > 0 { shared(data).replies.append(bytes, count: count) }
        }
        ghostty_terminal_set(term, GHOSTTY_TERMINAL_OPT_WRITE_PTY, unsafeBitCast(write, to: UnsafeRawPointer.self))
        let title: @convention(c) (GhosttyTerminal?, UnsafeMutableRawPointer?) -> Void = { _, data in shared(data).titleChanged = true }
        ghostty_terminal_set(term, GHOSTTY_TERMINAL_OPT_TITLE_CHANGED, unsafeBitCast(title, to: UnsafeRawPointer.self))
        // Synchronized output: keep showing the finished frame while the program draws the next.
        let hold: @convention(c) (GhosttyTerminal?, UnsafeMutableRawPointer?, Bool) -> Void = { term, data, held in
            let s = shared(data)
            if held { ghostty_render_state_update(s.state, term) }
            s.held = held ? Date() : nil
        }
        ghostty_terminal_set(term, GHOSTTY_TERMINAL_OPT_RENDER_HOLD, unsafeBitCast(hold, to: UnsafeRawPointer.self))
        let size: @convention(c) (GhosttyTerminal?, UnsafeMutableRawPointer?, UnsafeMutablePointer<GhosttySizeReportSize>?) -> Bool = { _, data, out in
            let s = shared(data).size
            guard s.cell_width > 0, let out else { return false }
            out.pointee = s
            return true
        }
        ghostty_terminal_set(term, GHOSTTY_TERMINAL_OPT_SIZE, unsafeBitCast(size, to: UnsafeRawPointer.self))

        set(GHOSTTY_TERMINAL_OPT_MODE_DEFAULT, GhosttyTerminalModeConfig(mode: ghostty_mode_new(2027, false), value: true))
        set(GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES, 10_000)
        set(GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_BYTES, 10_000_000)
        var overscan = GhosttyRenderStateOverscan(above: 1, below: 1)
        check(ghostty_render_state_set(state, GHOSTTY_RENDER_STATE_OPTION_OVERSCAN, &overscan))

        ghostty_render_state_update(state, term)
        var colors = GhosttyRenderStateColors()
        colors.size = MemoryLayout<GhosttyRenderStateColors>.size
        ghostty_render_state_get(state, GHOSTTY_RENDER_STATE_DATA_COLORS, &colors)
        var palette = withUnsafeBytes(of: colors.palette) { Array($0.bindMemory(to: GhosttyColorRgb.self)) }
        for (i, color) in theme.ansi.prefix(16).enumerated() { palette[i] = color.c }
        palette.withUnsafeBytes { _ = ghostty_terminal_set(term, GHOSTTY_TERMINAL_OPT_COLOR_PALETTE, $0.baseAddress) }
        set(GHOSTTY_TERMINAL_OPT_COLOR_FOREGROUND, theme.foreground.c)
        set(GHOSTTY_TERMINAL_OPT_COLOR_BACKGROUND, theme.background.c)
        set(GHOSTTY_TERMINAL_OPT_COLOR_CURSOR, theme.cursor.c)
    }

    deinit {
        ghostty_mouse_event_free(mouseEvent)
        ghostty_mouse_encoder_free(mouse)
        ghostty_key_event_free(keyEvent)
        ghostty_key_encoder_free(keys)
        ghostty_render_state_row_cells_free(rowCells)
        ghostty_render_state_row_iterator_free(rowIterator)
        ghostty_render_state_free(state)
        ghostty_terminal_free(term)
    }

    private func check(_ result: GhosttyResult) { precondition(result == GHOSTTY_SUCCESS, "libghostty-vt: \(result)") }

    private func set<T: BitwiseCopyable>(_ option: GhosttyTerminalOption, _ value: T) {
        var value = value
        check(ghostty_terminal_set(term, option, &value))
    }

    private func locked<T>(_ body: () -> T) -> T {
        queue.lock()
        lock.lock()
        queue.unlock()
        defer { lock.unlock() }
        return body()
    }

    private func read<T: BitwiseCopyable>(_ data: GhosttyTerminalData, _ initial: T) -> T {
        var value = initial
        ghostty_terminal_get(term, data, &value)
        return value
    }

    private func mode(_ number: UInt16) -> Bool {
        read(GHOSTTY_TERMINAL_DATA_MODE, GhosttyTerminalModeConfig(mode: ghostty_mode_new(number, false), value: false)).value
    }

    /// Program output. Returns what the engine answers the program (kitty graphics, status reports).
    public func write(_ bytes: Data) -> Data {
        locked {
            bytes.withUnsafeBytes { ghostty_terminal_vt_write(term, $0.bindMemory(to: UInt8.self).baseAddress, $0.count) }
            defer { shared0.replies = Data() }
            return shared0.replies
        }
    }

    public func resize(cols: Int, rows: Int, cellWidth: Int, cellHeight: Int) {
        locked {
            (self.cols, self.rows) = (max(cols, 1), max(rows, 1))
            shared0.size = GhosttySizeReportSize(rows: UInt16(self.rows), columns: UInt16(self.cols), cell_width: UInt32(cellWidth), cell_height: UInt32(cellHeight))
            ghostty_terminal_resize(term, UInt16(self.cols), UInt16(self.rows), UInt32(cellWidth), UInt32(cellHeight))
            seen = [:]
        }
    }

    // MARK: scrolling

    /// Puts `row`, counted from the top of the scrollback, at the top of the viewport.
    public func scroll(toRow row: Int) {
        locked {
            var to = GhosttyTerminalScrollViewport()
            to.tag = GHOSTTY_SCROLL_VIEWPORT_ROW
            to.value.row = max(row, 0)
            ghostty_terminal_scroll_viewport(term, to)
        }
    }

    public func scrollToBottom() {
        locked {
            var to = GhosttyTerminalScrollViewport()
            to.tag = GHOSTTY_SCROLL_VIEWPORT_BOTTOM
            ghostty_terminal_scroll_viewport(term, to)
        }
    }

    public var scrollbar: (total: Int, offset: Int, length: Int) {
        locked {
            let bar = read(GHOSTTY_TERMINAL_DATA_SCROLLBAR, GhosttyTerminalScrollbar())
            return (Int(bar.total), Int(bar.offset), Int(bar.len))
        }
    }

    // MARK: input

    public enum Wheel { case viewport, program(Data) }

    /// Who a wheel step belongs to: the program (mouse tracking, or a full-screen program, which
    /// gets arrow keys as in every terminal), or this terminal's own scrollback.
    public func wheel(up: Bool, column: Int, row: Int, cellWidth: Int, cellHeight: Int) -> Wheel {
        locked {
            if read(GHOSTTY_TERMINAL_DATA_MOUSE_TRACKING, false) {
                ghostty_mouse_encoder_setopt_from_terminal(mouse, term)
                var size = GhosttyMouseEncoderSize()
                size.size = MemoryLayout<GhosttyMouseEncoderSize>.size
                size.screen_width = UInt32(cols * cellWidth)
                size.screen_height = UInt32(rows * cellHeight)
                size.cell_width = UInt32(cellWidth)
                size.cell_height = UInt32(cellHeight)
                ghostty_mouse_encoder_setopt(mouse, GHOSTTY_MOUSE_ENCODER_OPT_SIZE, &size)
                ghostty_mouse_event_set_action(mouseEvent, GHOSTTY_MOUSE_ACTION_PRESS)
                ghostty_mouse_event_set_button(mouseEvent, up ? GHOSTTY_MOUSE_BUTTON_FOUR : GHOSTTY_MOUSE_BUTTON_FIVE)
                ghostty_mouse_event_set_mods(mouseEvent, 0)
                ghostty_mouse_event_set_position(mouseEvent, GhosttyMousePosition(x: Float(column * cellWidth) + 1, y: Float(row * cellHeight) + 1))
                return .program(encoded { ghostty_mouse_encoder_encode(mouse, mouseEvent, $0, $1, $2) })
            }
            let screen = read(GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN, GHOSTTY_TERMINAL_SCREEN_PRIMARY)
            if screen == GHOSTTY_TERMINAL_SCREEN_ALTERNATE, mode(1007) {
                let letter = up ? "A" : "B"
                return .program(Data(((mode(1) ? "\u{1b}O" : "\u{1b}[") + letter).utf8))
            }
            return .viewport
        }
    }

    private func encoded(_ encode: (UnsafeMutablePointer<CChar>, Int, UnsafeMutablePointer<Int>) -> GhosttyResult) -> Data {
        var buffer = [CChar](repeating: 0, count: 128)
        var count = 0
        guard encode(&buffer, buffer.count, &count) == GHOSTTY_SUCCESS else { return Data() }
        return buffer.withUnsafeBytes { Data($0.prefix(count)) }
    }

    public struct Mods: OptionSet, Sendable {
        public let rawValue: UInt16
        public init(rawValue: UInt16) { self.rawValue = rawValue }
        public static let shift = Mods(rawValue: 1 << 0)
        public static let control = Mods(rawValue: 1 << 1)
        public static let option = Mods(rawValue: 1 << 2)
        public static let command = Mods(rawValue: 1 << 3)
        public static let capsLock = Mods(rawValue: 1 << 4)
    }

    /// One key press, in whatever keyboard protocol the program asked for.
    /// `keyCode` is macOS's virtual key code; `text` is what the key types, if anything.
    public func key(_ keyCode: UInt16, mods: Mods, text: String, unshifted: Unicode.Scalar?, repeated: Bool) -> Data {
        locked {
            ghostty_key_encoder_setopt_from_terminal(keys, term)
            let printable = !text.isEmpty && !text.unicodeScalars.contains { $0.value < 0x20 || $0.value == 0x7F || (0xF700...0xF8FF).contains($0.value) }
            ghostty_key_event_set_action(keyEvent, repeated ? GHOSTTY_KEY_ACTION_REPEAT : GHOSTTY_KEY_ACTION_PRESS)
            ghostty_key_event_set_key(keyEvent, macKeys[keyCode] ?? GHOSTTY_KEY_UNIDENTIFIED)
            ghostty_key_event_set_mods(keyEvent, mods.rawValue)
            // What went into making the text: Shift for ":", Option for "ß".
            ghostty_key_event_set_consumed_mods(keyEvent, printable ? mods.intersection([.shift, .option, .capsLock]).rawValue : 0)
            ghostty_key_event_set_unshifted_codepoint(keyEvent, unshifted?.value ?? 0)
            var utf8 = Array(text.utf8CString)
            return utf8.withUnsafeMutableBufferPointer { chars in
                ghostty_key_event_set_utf8(keyEvent, printable ? chars.baseAddress : nil, printable ? chars.count - 1 : 0)
                defer { ghostty_key_event_set_utf8(keyEvent, nil, 0) }
                return encoded { ghostty_key_encoder_encode(keys, keyEvent, $0, $1, $2) }
            }
        }
    }

    public func paste(_ text: String) -> Data {
        // A pasted end marker would let the rest of the paste run as typing.
        let safe = text.replacingOccurrences(of: "\u{1b}[201~", with: "")
        guard locked({ mode(2004) }) else { return Data(safe.replacingOccurrences(of: "\n", with: "\r").utf8) }
        return Data("\u{1b}[200~\(safe)\u{1b}[201~".utf8)
    }

    // MARK: drawing

    /// The screen as it is now. Rows that did not change are the ones handed out last time.
    public func screen() -> Screen {
        locked {
            if let held = shared0.held, held.timeIntervalSinceNow < -1 {
                set(GHOSTTY_TERMINAL_OPT_MODE, GhosttyTerminalModeConfig(mode: ghostty_mode_new(2026, false), value: false))
                shared0.held = nil
            }
            if shared0.held == nil { ghostty_render_state_update(state, term) }

            var colors = GhosttyRenderStateColors()
            colors.size = MemoryLayout<GhosttyRenderStateColors>.size
            ghostty_render_state_get(state, GHOSTTY_RENDER_STATE_DATA_COLORS, &colors)
            let (fg, bg) = (RGB(colors.foreground), RGB(colors.background))
            var dirty = GHOSTTY_RENDER_STATE_DIRTY_FULL
            ghostty_render_state_get(state, GHOSTTY_RENDER_STATE_DATA_DIRTY, &dirty)

            var out = Screen()
            var overscan = GhosttyRenderStateOverscan()
            ghostty_render_state_get(state, GHOSTTY_RENDER_STATE_DATA_OVERSCAN, &overscan)
            (out.cols, out.rows, out.background) = (cols, rows, bg)
            (out.above, out.below) = (Int(overscan.above), Int(overscan.below))
            out.lines.reserveCapacity(rows + 2)
            var kept: [RowID: Row] = [:]
            ghostty_render_state_get(state, GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR, &rowIterator)
            while ghostty_render_state_row_iterator_next(rowIterator) {
                var y: Int32 = 0
                var bits = GhosttyRenderStateRowId()
                var rowDirty = true
                ghostty_render_state_row_get(rowIterator, GHOSTTY_RENDER_STATE_ROW_DATA_VIEWPORT_Y, &y)
                ghostty_render_state_row_get(rowIterator, GHOSTTY_RENDER_STATE_ROW_DATA_ID, &bits)
                if dirty != GHOSTTY_RENDER_STATE_DIRTY_FULL { ghostty_render_state_row_get(rowIterator, GHOSTTY_RENDER_STATE_ROW_DATA_DIRTY, &rowDirty) }
                let id = RowID(a: bits.bits.0, b: bits.bits.1)
                let last = seen[id]
                if !rowDirty, var row = last {
                    row.y = Int(y)
                    kept[id] = row
                    out.lines.append(row)
                    continue
                }
                let cells = readCells(fg: fg, bg: bg)
                // Every row is marked dirty when the screen scrolls; one that only moved keeps its version.
                if let last, last.cells == cells {
                    var row = last
                    row.y = Int(y)
                    kept[id] = row
                    out.lines.append(row)
                } else {
                    version += 1
                    let row = Row(y: Int(y), id: id, version: version, cells: cells)
                    kept[id] = row
                    out.lines.append(row)
                }
            }
            seen = kept

            var cursor = GhosttyRenderStateCursor()
            cursor.size = MemoryLayout<GhosttyRenderStateCursor>.size
            ghostty_render_state_get(state, GHOSTTY_RENDER_STATE_DATA_CURSOR, &cursor)
            if cursor.visible, cursor.viewport_has_value {
                let shape: Cursor.Shape =
                    switch cursor.visual_style {
                    case GHOSTTY_RENDER_STATE_CURSOR_VISUAL_STYLE_BAR: .bar
                    case GHOSTTY_RENDER_STATE_CURSOR_VISUAL_STYLE_UNDERLINE: .underline
                    case GHOSTTY_RENDER_STATE_CURSOR_VISUAL_STYLE_BLOCK_HOLLOW: .hollow
                    default: .block
                    }
                out.cursor = Cursor(
                    x: Int(cursor.viewport_x) - (cursor.wide_tail && cursor.viewport_x > 0 ? 1 : 0), y: Int(cursor.viewport_y),
                    shape: shape, color: colors.cursor_has_value ? RGB(colors.cursor) : fg)
            }
            ghostty_render_state_clean(state)
            return out
        }
    }

    private func readCells(fg defaultFg: RGB, bg defaultBg: RGB) -> [Cell] {
        ghostty_render_state_row_get(rowIterator, GHOSTTY_RENDER_STATE_ROW_DATA_CELLS, &rowCells)
        var cells: [Cell] = []
        cells.reserveCapacity(cols)
        var points = [UInt32](repeating: 0, count: 16)
        while ghostty_render_state_row_cells_next(rowCells) {
            var cell = Cell()
            var raw = GhosttyCell()
            ghostty_render_state_row_cells_get(rowCells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_RAW, &raw)
            var wide = GHOSTTY_CELL_WIDE_NARROW
            ghostty_cell_get(raw, GHOSTTY_CELL_DATA_WIDE, &wide)
            var style = GhosttyStyle()
            style.size = MemoryLayout<GhosttyStyle>.size
            ghostty_render_state_row_cells_get(rowCells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE, &style)
            var color = GhosttyColorRgb()
            var fg = ghostty_render_state_row_cells_get(rowCells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_FG_COLOR, &color) == GHOSTTY_SUCCESS ? RGB(color) : defaultFg
            var bg = ghostty_render_state_row_cells_get(rowCells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR, &color) == GHOSTTY_SUCCESS ? RGB(color) : nil
            if style.inverse { (fg, bg) = (bg ?? defaultBg, fg) }
            (cell.fg, cell.bg) = (fg, bg)
            (cell.bold, cell.italic, cell.faint) = (style.bold, style.italic, style.faint)
            (cell.underline, cell.strike, cell.wide) = (style.underline != 0, style.strikethrough, wide == GHOSTTY_CELL_WIDE_WIDE)
            if wide != GHOSTTY_CELL_WIDE_SPACER_TAIL, wide != GHOSTTY_CELL_WIDE_SPACER_HEAD, !style.invisible {
                var count: UInt32 = 0
                ghostty_render_state_row_cells_get(rowCells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_LEN, &count)
                if count > 0 {
                    if Int(count) > points.count { points = [UInt32](repeating: 0, count: Int(count)) }
                    points.withUnsafeMutableBytes { _ = ghostty_render_state_row_cells_get(rowCells, GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF, $0.baseAddress) }
                    var scalars = String.UnicodeScalarView()
                    for point in points.prefix(Int(count)) { if let s = Unicode.Scalar(point) { scalars.append(s) } }
                    cell.text = String(scalars)
                }
            }
            cells.append(cell)
        }
        return cells
    }
}

/// macOS virtual key codes to Ghostty's physical keys (US names, layout independent).
private let macKeys: [UInt16: GhosttyKey] = [
    0x00: GHOSTTY_KEY_A, 0x01: GHOSTTY_KEY_S, 0x02: GHOSTTY_KEY_D, 0x03: GHOSTTY_KEY_F, 0x04: GHOSTTY_KEY_H,
    0x05: GHOSTTY_KEY_G, 0x06: GHOSTTY_KEY_Z, 0x07: GHOSTTY_KEY_X, 0x08: GHOSTTY_KEY_C, 0x09: GHOSTTY_KEY_V,
    0x0A: GHOSTTY_KEY_INTL_BACKSLASH, 0x0B: GHOSTTY_KEY_B, 0x0C: GHOSTTY_KEY_Q, 0x0D: GHOSTTY_KEY_W, 0x0E: GHOSTTY_KEY_E,
    0x0F: GHOSTTY_KEY_R, 0x10: GHOSTTY_KEY_Y, 0x11: GHOSTTY_KEY_T, 0x12: GHOSTTY_KEY_DIGIT_1, 0x13: GHOSTTY_KEY_DIGIT_2,
    0x14: GHOSTTY_KEY_DIGIT_3, 0x15: GHOSTTY_KEY_DIGIT_4, 0x16: GHOSTTY_KEY_DIGIT_6, 0x17: GHOSTTY_KEY_DIGIT_5,
    0x18: GHOSTTY_KEY_EQUAL, 0x19: GHOSTTY_KEY_DIGIT_9, 0x1A: GHOSTTY_KEY_DIGIT_7, 0x1B: GHOSTTY_KEY_MINUS,
    0x1C: GHOSTTY_KEY_DIGIT_8, 0x1D: GHOSTTY_KEY_DIGIT_0, 0x1E: GHOSTTY_KEY_BRACKET_RIGHT, 0x1F: GHOSTTY_KEY_O,
    0x20: GHOSTTY_KEY_U, 0x21: GHOSTTY_KEY_BRACKET_LEFT, 0x22: GHOSTTY_KEY_I, 0x23: GHOSTTY_KEY_P, 0x24: GHOSTTY_KEY_ENTER,
    0x25: GHOSTTY_KEY_L, 0x26: GHOSTTY_KEY_J, 0x27: GHOSTTY_KEY_QUOTE, 0x28: GHOSTTY_KEY_K, 0x29: GHOSTTY_KEY_SEMICOLON,
    0x2A: GHOSTTY_KEY_BACKSLASH, 0x2B: GHOSTTY_KEY_COMMA, 0x2C: GHOSTTY_KEY_SLASH, 0x2D: GHOSTTY_KEY_N, 0x2E: GHOSTTY_KEY_M,
    0x2F: GHOSTTY_KEY_PERIOD, 0x30: GHOSTTY_KEY_TAB, 0x31: GHOSTTY_KEY_SPACE, 0x32: GHOSTTY_KEY_BACKQUOTE,
    0x33: GHOSTTY_KEY_BACKSPACE, 0x35: GHOSTTY_KEY_ESCAPE, 0x4C: GHOSTTY_KEY_NUMPAD_ENTER, 0x60: GHOSTTY_KEY_F5,
    0x61: GHOSTTY_KEY_F6, 0x62: GHOSTTY_KEY_F7, 0x63: GHOSTTY_KEY_F3, 0x64: GHOSTTY_KEY_F8, 0x65: GHOSTTY_KEY_F9,
    0x67: GHOSTTY_KEY_F11, 0x6D: GHOSTTY_KEY_F10, 0x6F: GHOSTTY_KEY_F12, 0x73: GHOSTTY_KEY_HOME, 0x74: GHOSTTY_KEY_PAGE_UP,
    0x75: GHOSTTY_KEY_DELETE, 0x76: GHOSTTY_KEY_F4, 0x77: GHOSTTY_KEY_END, 0x78: GHOSTTY_KEY_F2, 0x79: GHOSTTY_KEY_PAGE_DOWN,
    0x7A: GHOSTTY_KEY_F1, 0x7B: GHOSTTY_KEY_ARROW_LEFT, 0x7C: GHOSTTY_KEY_ARROW_RIGHT, 0x7D: GHOSTTY_KEY_ARROW_DOWN,
    0x7E: GHOSTTY_KEY_ARROW_UP,
]
