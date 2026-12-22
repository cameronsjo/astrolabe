import Foundation

public struct CoreError: Error, CustomStringConvertible {
    public let description: String
    public init(_ text: String) { description = text }
}

/// One terminal as `terminal.list` describes it; only what the sidebar shows.
public struct TerminalRecord: Identifiable, Equatable, Sendable {
    public var id: String
    public var title: String
    public var folder: String
    public var state: String

    public init?(_ json: [String: Any]) {
        guard let address = json["address"] as? String, json["state"] as? String == "live" else { return nil }
        let foreground = json["foreground"] as? [String: Any]
        id = address
        let title = json["title"] as? String ?? ""
        self.title = title.isEmpty ? (foreground?["name"] as? String ?? address) : title
        folder = ((foreground?["cwd"] ?? json["cwd"]) as? String).map { ($0 as NSString).lastPathComponent } ?? ""
        state = (json["status"] as? [String: Any])?["state"] as? String ?? json["status"] as? String ?? "idle"
    }
}

/// A framed connection to herdr-core through `hc connect`. Frames are read on one thread and
/// terminal bytes are handed over there: nothing here touches the main thread.
public final class HcClient: @unchecked Sendable {
    public typealias Reply = (Result<[String: Any], CoreError>) -> Void

    public enum Stream {
        case data(Data)
        case closed(String)
        case lost
    }

    public private(set) var hello: [String: Any] = [:]
    private let process = Process()
    private let input = Pipe()
    private let output = Pipe()
    private let lock = NSLock()
    private let writes = DispatchQueue(label: "hc-writer")
    private var nextID: UInt64 = 1
    private var replies: [UInt64: Reply] = [:]
    private var streams: [UInt32: (Stream) -> Void] = [:]
    /// Frames of a channel whose attach reply was not handled yet.
    private var early: [UInt32: [Stream]] = [:]
    private var down = false

    public init(executable: String, session: String?) throws {
        _ = brokenPipesAreErrors
        process.executableURL = URL(fileURLWithPath: executable)
        process.arguments = ["connect"]
        var env = ProcessInfo.processInfo.environment
        if let session { env["HC_SESSION"] = session }
        for key in ["HC_SOCKET", "HC_TERMINAL_ID", "HC_TERMINAL_SOCKET", "HC_SCOPE"] { env[key] = nil }
        process.environment = env
        process.standardInput = input
        process.standardOutput = output
        try process.run()

        input.fileHandleForWriting.write(Data(#"{"jsonrpc":"2.0","id":0,"method":"hello","params":{"framed":true}}"#.utf8) + [0x0A])
        // The hello reply is a plain line; every byte after it is frames.
        var line = Data()
        while true {
            let byte = output.fileHandleForReading.readData(ofLength: 1)
            guard let b = byte.first else { throw CoreError("herdr-core closed the connection before it said hello") }
            if b == 0x0A { break }
            line.append(b)
        }
        let reply = (try? JSONSerialization.jsonObject(with: line)) as? [String: Any] ?? [:]
        if let error = reply["error"] as? [String: Any] { throw CoreError("herdr-core refused: \(error["message"] ?? error)") }
        hello = reply["result"] as? [String: Any] ?? [:]

        let thread = Thread { [weak self] in self?.readLoop() }
        thread.name = "hc-reader"
        thread.qualityOfService = .userInteractive
        thread.start()
    }

    deinit { if process.isRunning { process.terminate() } }

    private func readLoop() {
        var parser = HcFrameParser()
        let fd = output.fileHandleForReading.fileDescriptor
        var buffer = [UInt8](repeating: 0, count: 256 * 1024)
        while true {
            let n = read(fd, &buffer, buffer.count)
            if n <= 0 { break }
            for frame in parser.feed(Data(buffer[0..<n])) { handle(frame) }
        }
        lock.lock()
        down = true
        let (waiting, open) = (replies, streams)
        replies = [:]
        streams = [:]
        lock.unlock()
        waiting.values.forEach { $0(.failure(CoreError("lost the core"))) }
        open.values.forEach { $0(.lost) }
    }

    private func handle(_ frame: HcFrame) {
        if frame.channel == 0 {
            guard let message = (try? JSONSerialization.jsonObject(with: frame.payload)) as? [String: Any],
                let id = (message["id"] as? NSNumber)?.uint64Value
            else { return }
            lock.lock()
            let reply = replies.removeValue(forKey: id)
            lock.unlock()
            if let error = message["error"] as? [String: Any] {
                reply?(.failure(CoreError("\(error["message"] ?? "core call failed")")))
            } else {
                reply?(.success(message["result"] as? [String: Any] ?? [:]))
            }
            return
        }
        let item: Stream
        switch frame.kind {
        case HcKind.data: item = .data(frame.payload)
        case HcKind.close: item = .closed(String(decoding: frame.payload, as: UTF8.self))
        default: return
        }
        lock.lock()
        let deliver = streams[frame.channel]
        if deliver == nil { early[frame.channel, default: []].append(item) }
        if case .closed = item { streams[frame.channel] = nil }
        lock.unlock()
        deliver?(item)
    }

    /// Replies arrive on the reader thread.
    public func call(_ method: String, _ params: [String: Any], _ reply: @escaping Reply) {
        lock.lock()
        if down {
            lock.unlock()
            return reply(.failure(CoreError("lost the core")))
        }
        let id = nextID
        nextID += 1
        replies[id] = reply
        lock.unlock()
        let request: [String: Any] = ["jsonrpc": "2.0", "id": id, "method": method, "params": params]
        send(0, HcKind.data, (try? JSONSerialization.data(withJSONObject: request)) ?? Data())
    }

    public func send(_ channel: UInt32, _ kind: UInt8, _ payload: Data) {
        let bytes = HcFrame(channel: channel, kind: kind, payload: payload).encoded()
        writes.async { [input] in try? input.fileHandleForWriting.write(contentsOf: bytes) }
    }

    private func open(_ channel: UInt32, _ deliver: @escaping (Stream) -> Void) {
        lock.lock()
        let waiting = early.removeValue(forKey: channel) ?? []
        lock.unlock()
        // Called on the reader thread (from the reply), so no frame can come in between.
        waiting.forEach(deliver)
        lock.lock()
        streams[channel] = deliver
        lock.unlock()
    }

    /// Attaches to a terminal. `ready` and `deliver` run on the reader thread.
    public func attach(
        _ terminal: String, cols: UInt16, rows: UInt16, display: [String: Any],
        ready: @escaping (Result<UInt32, CoreError>) -> Void, deliver: @escaping (Stream) -> Void
    ) {
        call("terminal.attach", ["terminal": terminal, "cols": cols, "rows": rows, "history": 2000, "display": display]) { [weak self] result in
            switch result {
            case .failure(let error): ready(.failure(error))
            case .success(let r):
                guard let self, let channel = (r["channel"] as? NSNumber)?.uint32Value else {
                    return ready(.failure(CoreError("attach returned no channel")))
                }
                ready(.success(channel))
                self.open(channel, deliver)
            }
        }
    }

    /// Runs `changed` on the reader thread whenever the core reports any event.
    public func watch(_ changed: @escaping () -> Void) {
        call("events.subscribe", [:]) { [weak self] result in
            guard let self, case .success(let r) = result, let channel = (r["channel"] as? NSNumber)?.uint32Value else { return }
            self.open(channel) { [weak self] item in
                guard case .data(let bytes) = item else { return }
                self?.credit(channel, bytes.count)
                changed()
            }
            self.credit(channel, 1 << 20)
            changed()
        }
    }

    public func input(_ channel: UInt32, _ bytes: Data) { if !bytes.isEmpty { send(channel, HcKind.data, bytes) } }

    /// The terminal engine's own answers to the program, which are not typing.
    public func engineReply(_ channel: UInt32, _ bytes: Data) {
        let automatic = (hello["features"] as? [String])?.contains("automatic_input") == true
        if !bytes.isEmpty { send(channel, automatic ? HcKind.automaticInput : HcKind.data, bytes) }
    }

    public func credit(_ channel: UInt32, _ count: Int) {
        var p = Data()
        p.appendLE(UInt32(count))
        send(channel, HcKind.credit, p)
    }

    public func resize(_ channel: UInt32, cols: UInt16, rows: UInt16) {
        var p = Data()
        p.appendLE(cols)
        p.appendLE(rows)
        send(channel, HcKind.resize, p)
    }

    public func focus(_ channel: UInt32, _ focused: Bool) { send(channel, HcKind.focus, Data([focused ? 1 : 0])) }

    public func detach(_ channel: UInt32) {
        lock.lock()
        streams[channel] = { _ in }
        lock.unlock()
        send(channel, HcKind.close, Data())
    }
}
