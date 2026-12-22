import Foundation

#if canImport(Darwin)
    import Darwin
#else
    import Glibc
#endif

/// A client of the Astrolabe relay's `session.sock`. The relay answers only the installed
/// Astrolabe app (it checks the caller's executable path), so a refusal is an expected state
/// here and is passed on in the relay's own words.
public final class RelayClient: @unchecked Sendable {
    public static let protocolVersion = 1
    private let fd: Int32
    private let writes = DispatchQueue(label: "relay-writer")

    /// `deliver` runs on the client's own thread; `nil` means the connection ended.
    public init(socket path: String, deliver: @escaping (RelayFrame?) -> Void) throws {
        _ = brokenPipesAreErrors
        #if canImport(Darwin)
            let sock = Darwin.socket(AF_UNIX, SOCK_STREAM, 0)
        #else
            let sock = Glibc.socket(AF_UNIX, Int32(SOCK_STREAM.rawValue), 0)
        #endif
        guard sock >= 0 else { throw CoreError("no socket: \(String(cString: strerror(errno)))") }
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let room = MemoryLayout.size(ofValue: address.sun_path)
        guard path.utf8.count < room else {
            close(sock)
            throw CoreError("the relay's socket path is too long: \(path)")
        }
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: path.utf8) }
        let connected = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(sock, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        guard connected == 0 else {
            let why = String(cString: strerror(errno))
            close(sock)
            throw CoreError("the relay is not answering at \(path): \(why)")
        }
        fd = sock
        let thread = Thread {
            var lines = LineSplitter()
            var buffer = [UInt8](repeating: 0, count: 64 * 1024)
            while true {
                let n = read(sock, &buffer, buffer.count)
                if n <= 0 { break }
                for line in lines.feed(Data(buffer[0..<n])) { deliver(RelayFrame(line: line)) }
            }
            deliver(nil)
        }
        thread.name = "relay-reader"
        thread.start()
        request(["op": "hello", "protocol": Self.protocolVersion])
    }

    deinit { close(fd) }

    public func disconnect() { _ = shutdown(fd, Int32(SHUT_RDWR)) }

    private func request(_ body: [String: Any]) {
        guard let json = try? JSONSerialization.data(withJSONObject: body, options: [.sortedKeys]) else { return }
        let line = json + [0x0A]
        writes.async { [fd] in
            line.withUnsafeBytes { bytes in
                var sent = 0
                while sent < bytes.count {
                    let n = write(fd, bytes.baseAddress! + sent, bytes.count - sent)
                    if n <= 0 { return }
                    sent += n
                }
            }
        }
    }

    public func subscribe(_ session: String, after seq: UInt64 = 0) { request(["op": "subscribe", "session_id": session, "last_seq": seq]) }
    public func send(_ session: String, _ text: String) { request(["op": "send", "session_id": session, "text": text, "client_id": UUID().uuidString]) }
    public func interrupt(_ session: String) { request(["op": "interrupt", "session_id": session, "cancel_queued": false]) }
}

/// The relay's sessions as its `state.json` lists them.
public struct RelaySession: Identifiable, Equatable, Sendable {
    public var id: String
    public var title: String
    public var harness: String
    public var state: String

    public static func list(stateFile: URL) -> [RelaySession] {
        guard let data = try? Data(contentsOf: stateFile),
            let json = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
            let sessions = json["sessions"] as? [String: [String: Any]]
        else { return [] }
        return sessions
            .map { id, s in (s["createdAtMs"] as? NSNumber, RelaySession(id: id, title: s["topic"] as? String ?? id, harness: s["harness"] as? String ?? "", state: s["state"] as? String ?? "unknown")) }
            // Newest first. The id breaks a tie: a dictionary's order changes from one read to the next.
            .sorted { a, b in
                let (x, y) = (a.0?.int64Value ?? 0, b.0?.int64Value ?? 0)
                return x == y ? a.1.id < b.1.id : x > y
            }
            .map(\.1)
    }
}
