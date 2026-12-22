import Foundation

#if canImport(Darwin)
    import Darwin
#else
    import Glibc
#endif

/// herdr-core's framing on `hc connect` once `hello` asked for it: a 4-byte channel, a 1-byte
/// kind and a 4-byte length, little endian, then the payload (as `src/hc.rs`).
public enum HcKind {
    public static let data: UInt8 = 0
    public static let credit: UInt8 = 1
    public static let close: UInt8 = 2
    public static let resize: UInt8 = 3
    public static let focus: UInt8 = 4
    public static let facts: UInt8 = 5
    public static let automaticInput: UInt8 = 6
}

public struct HcFrame: Equatable, Sendable {
    public var channel: UInt32
    public var kind: UInt8
    public var payload: Data

    public init(channel: UInt32, kind: UInt8, payload: Data) {
        self.channel = channel
        self.kind = kind
        self.payload = payload
    }

    public func encoded() -> Data {
        var out = Data(capacity: 9 + payload.count)
        out.appendLE(channel)
        out.append(kind)
        out.appendLE(UInt32(payload.count))
        out.append(payload)
        return out
    }
}

extension Data {
    mutating func appendLE<T: FixedWidthInteger>(_ value: T) {
        Swift.withUnsafeBytes(of: value.littleEndian) { append(contentsOf: $0) }
    }
}

/// Splits a byte stream into frames. Reads end anywhere, so a partial frame waits for the rest.
public struct HcFrameParser {
    private var pending = Data()

    public init() {}

    public mutating func feed(_ bytes: Data) -> [HcFrame] {
        pending.append(bytes)
        var frames: [HcFrame] = []
        var at = pending.startIndex
        while pending.endIndex - at >= 9 {
            let channel = le32(at)
            let kind = pending[at + 4]
            let length = Int(le32(at + 5))
            guard pending.endIndex - at - 9 >= length else { break }
            frames.append(HcFrame(channel: channel, kind: kind, payload: Data(pending[(at + 9)..<(at + 9 + length)])))
            at += 9 + length
        }
        pending = Data(pending[at...])
        return frames
    }

    private func le32(_ at: Data.Index) -> UInt32 {
        UInt32(pending[at]) | UInt32(pending[at + 1]) << 8 | UInt32(pending[at + 2]) << 16 | UInt32(pending[at + 3]) << 24
    }
}

/// Splits a byte stream into lines, for the relay's NDJSON.
public struct LineSplitter {
    private var pending = Data()

    public init() {}

    public mutating func feed(_ bytes: Data) -> [Data] {
        pending.append(bytes)
        var lines: [Data] = []
        var from = pending.startIndex
        while let end = pending[from...].firstIndex(of: 0x0A) {
            if end > from { lines.append(Data(pending[from..<end])) }
            from = end + 1
        }
        pending = Data(pending[from...])
        return lines
    }
}

/// A write to a closed socket or pipe ends the whole program unless SIGPIPE is ignored. The relay
/// closes on any app it doesn't know, often before the first write, so both clients read this first.
let brokenPipesAreErrors: Void = { signal(SIGPIPE, SIG_IGN) }()
