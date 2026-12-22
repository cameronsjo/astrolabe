import Foundation

/// What the relay streams on `session.sock`, one JSON object a line. Only the fields this
/// spike draws; an unknown frame or event is kept as `.other` and drawn as nothing.
public enum RelayFrame {
    case events([RelayEvent], reset: Bool)
    case live(session: String)
    case hello(version: String)
    case ack(op: String)
    case error(String)
    case other

    public init(line: Data) {
        guard let json = (try? JSONSerialization.jsonObject(with: line)) as? [String: Any] else { self = .other; return }
        switch json["frame"] as? String {
        case "seed", "reseed":
            let events = (json["events"] as? [[String: Any]] ?? []).compactMap(RelayEvent.init(logged:))
            self = .events(events, reset: true)
        case "event":
            self = .events((json["event"] as? [String: Any]).flatMap(RelayEvent.init(logged:)).map { [$0] } ?? [], reset: false)
        case "live": self = .live(session: json["session_id"] as? String ?? "")
        case "hello": self = .hello(version: json["relay_version"] as? String ?? "")
        case "ack": self = .ack(op: json["op"] as? String ?? "")
        case "error":
            let hint = json["hint"] as? String
            self = .error([json["error"] as? String ?? "the relay refused", hint].compactMap { $0 }.joined(separator: "\n"))
        default: self = .other
        }
    }
}

public struct RelayEvent {
    public enum Kind {
        case user(text: String, clientID: String?)
        case text(message: String, block: Int, delta: String)
        case thinking(message: String, block: Int, delta: String)
        case toolCall(id: String, name: String, summary: String)
        case toolOutput(id: String, output: String, finished: Bool, failed: Bool)
        case state(String)
        case approval(title: String)
        case notice(String)
        case turnEnd(failed: Bool, seconds: Double?, cost: Double?)
        case other(String)
    }

    public var seq: UInt64
    public var kind: Kind

    /// A `LoggedEvent`: `{seq, tsMs, sessionId, event}`.
    public init?(logged json: [String: Any]) {
        guard let event = json["event"] as? [String: Any] else { return nil }
        self.init(event: event, seq: (json["seq"] as? NSNumber)?.uint64Value ?? 0)
    }

    public init?(event e: [String: Any], seq: UInt64) {
        guard let type = e["type"] as? String else { return nil }
        self.seq = seq
        let string = { (key: String) in e[key] as? String ?? "" }
        let number = { (key: String) in (e[key] as? NSNumber)?.doubleValue }
        switch type {
        case "user.message": kind = .user(text: string("text"), clientID: e["clientId"] as? String)
        case "turn.delta":
            let (message, block) = (string("messageId"), (e["blockIndex"] as? NSNumber)?.intValue ?? 0)
            switch string("kind") {
            case "text": kind = .text(message: message, block: block, delta: string("delta"))
            case "thinking": kind = .thinking(message: message, block: block, delta: string("delta"))
            default: kind = .other(type)  // `input_json`: a tool call's arguments as they are typed
            }
        case "tool.call":
            kind = .toolCall(id: string("toolUseId"), name: string("name"), summary: Self.summary(e["input"] as? [String: Any] ?? [:]))
        case "tool.progress": kind = .toolOutput(id: string("toolUseId"), output: string("output"), finished: false, failed: false)
        case "tool.result":
            kind = .toolOutput(id: string("toolUseId"), output: string("output"), finished: true, failed: e["isError"] as? Bool ?? false)
        case "session.state": kind = .state(string("status"))
        case "approval.request": kind = .approval(title: string("title"))
        case "system.notice": kind = .notice(string("message"))
        case "turn.end": kind = .turnEnd(failed: e["isError"] as? Bool ?? false, seconds: number("durationMs").map { $0 / 1000 }, cost: number("costUsd"))
        default: kind = .other(type)
        }
    }

    /// The one input a person would name the call by.
    static func summary(_ input: [String: Any]) -> String {
        for key in ["command", "file_path", "path", "pattern", "url", "query", "description"] {
            if let value = input[key] as? String { return value }
        }
        return ""
    }
}

/// One row of the transcript.
public struct ChatRow: Identifiable, Equatable, Sendable {
    public enum Body: Equatable, Sendable {
        case user(String)
        case reply(String)
        case thinking(String)
        case tool(name: String, summary: String, output: String, state: ToolState)
        case note(String)
    }

    public enum ToolState: Equatable, Sendable { case running, done, failed }

    public var id: String
    public var body: Body
}

/// Folds relay events into rows. A delta changes only the row it belongs to.
public struct Transcript {
    public private(set) var rows: [ChatRow] = []
    public private(set) var state = "unknown"
    public private(set) var lastSeq: UInt64 = 0
    private var index: [String: Int] = [:]

    public init() {}

    public mutating func reset() { self = Transcript() }

    public mutating func apply(_ event: RelayEvent) {
        if event.seq > 0 {
            guard event.seq > lastSeq else { return }
            lastSeq = event.seq
        }
        switch event.kind {
        case .user(let text, let client): put("u-\(client ?? String(event.seq))", .user(text))
        case .text(let message, let block, let delta):
            update("t-\(message)-\(block)", .reply("")) { if case .reply(let text) = $0 { $0 = .reply(text + delta) } }
        case .thinking(let message, let block, let delta):
            update("k-\(message)-\(block)", .thinking("")) { if case .thinking(let text) = $0 { $0 = .thinking(text + delta) } }
        case .toolCall(let id, let name, let summary):
            put("c-\(id)", .tool(name: name, summary: summary, output: "", state: .running))
        case .toolOutput(let id, let output, let finished, let failed):
            update("c-\(id)", .tool(name: "Tool", summary: "", output: "", state: .running)) {
                guard case .tool(let name, let summary, _, let before) = $0, finished || before == .running else { return }
                $0 = .tool(name: name, summary: summary, output: output, state: failed ? .failed : finished ? .done : .running)
            }
        case .state(let word): state = word
        case .approval(let title): put("a-\(event.seq)", .note("Waiting for approval: \(title). Answer it in Astrolabe."))
        case .notice(let text): if !text.isEmpty { put("n-\(event.seq)", .note(text)) }
        case .turnEnd(let failed, _, _): if failed { put("e-\(event.seq)", .note("The turn ended with an error.")) }
        case .other: break
        }
    }

    private mutating func put(_ id: String, _ body: ChatRow.Body) {
        if let at = index[id] {
            rows[at].body = body
        } else {
            index[id] = rows.count
            rows.append(ChatRow(id: id, body: body))
        }
    }

    private mutating func update(_ id: String, _ fresh: ChatRow.Body, _ change: (inout ChatRow.Body) -> Void) {
        if index[id] == nil { put(id, fresh) }
        change(&rows[index[id]!].body)
    }
}
