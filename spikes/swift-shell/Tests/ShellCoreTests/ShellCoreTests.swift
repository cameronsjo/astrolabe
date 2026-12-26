import Foundation
import XCTest

@testable import ShellCore

final class ShellCoreTests: XCTestCase {
    private var fixtures: URL {
        URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("../../../../astrolabe/tests/fixtures").standardizedFileURL
    }

    func testFramesSurviveAnyReadBoundary() {
        let frames = [
            HcFrame(channel: 0, kind: HcKind.data, payload: Data(#"{"id":1}"#.utf8)),
            HcFrame(channel: 7, kind: HcKind.close, payload: Data()),
            HcFrame(channel: 0x0102_0304, kind: HcKind.data, payload: Data(repeating: 0xFF, count: 300)),
        ]
        let bytes = frames.reduce(Data()) { $0 + $1.encoded() }
        for step in [1, 2, 8, 9, 10, 64, bytes.count] {
            var parser = HcFrameParser()
            var got: [HcFrame] = []
            for at in stride(from: 0, to: bytes.count, by: step) { got += parser.feed(Data(bytes[at..<min(at + step, bytes.count)])) }
            XCTAssertEqual(got, frames, "reads of \(step)")
        }
    }

    func testLinesSurviveAnyReadBoundary() {
        let bytes = Data("one\ntwo\n\nthree\npart".utf8)
        for step in 1...bytes.count {
            var split = LineSplitter()
            var got: [String] = []
            for at in stride(from: 0, to: bytes.count, by: step) {
                got += split.feed(Data(bytes[at..<min(at + step, bytes.count)])).map { String(decoding: $0, as: UTF8.self) }
            }
            XCTAssertEqual(got, ["one", "two", "three"], "reads of \(step)")
        }
    }

    /// The relay's own fixture shows every event it can send: none may be dropped as unreadable.
    func testEveryRelayEventIsRead() throws {
        let lines = try String(contentsOf: fixtures.appendingPathComponent("relay-events.jsonl"), encoding: .utf8).split(separator: "\n")
        XCTAssertGreaterThan(lines.count, 15)
        var transcript = Transcript()
        for (i, line) in lines.enumerated() {
            let frame = RelayFrame(line: Data(#"{"frame":"event","event":{"seq":\#(i + 1),"event":\#(line)}}"#.utf8))
            guard case .events(let events, false) = frame, let event = events.first else { return XCTFail("unread: \(line)") }
            transcript.apply(event)
        }
        XCTAssertEqual(transcript.state, "working")
        XCTAssertEqual(transcript.rows.first?.body, .reply("hello"))
        // The fixture's progress line comes after the result: a finished call stays finished.
        XCTAssertTrue(transcript.rows.contains { $0.body == .tool(name: "Bash", summary: "ls", output: "ok", state: .failed) })
        XCTAssertTrue(transcript.rows.contains { $0.body == .user("hi") })
    }

    func testDeltasGrowOneRowAndAReplayedEventIsIgnored() throws {
        func delta(_ seq: UInt64, _ text: String) throws -> RelayEvent {
            try XCTUnwrap(RelayEvent(event: ["type": "turn.delta", "messageId": "m", "kind": "text", "delta": text, "blockIndex": 0], seq: seq))
        }
        var transcript = Transcript()
        transcript.apply(try delta(1, "a"))
        transcript.apply(try delta(2, "b"))
        transcript.apply(try delta(2, "b"))
        XCTAssertEqual(transcript.rows.map(\.body), [.reply("ab")])
    }

    func testAToolCallsArgumentsAreNotDrawnAsThinking() throws {
        var transcript = Transcript()
        transcript.apply(try XCTUnwrap(RelayEvent(event: ["type": "turn.delta", "messageId": "m", "kind": "input_json", "delta": "{", "blockIndex": 1], seq: 1)))
        XCTAssertEqual(transcript.rows, [])
    }

    func testSessionsComeFromTheRelaysStateFile() {
        let sessions = RelaySession.list(stateFile: fixtures.appendingPathComponent("state-sessions.json"))
        XCTAssertGreaterThanOrEqual(sessions.count, 6)
        let login = sessions.first { $0.id == "cc-5e6f7a8b" }
        XCTAssertEqual(login?.title, "Fix the login test")
        XCTAssertEqual(login?.state, "working")
        // Newest first: the lockfile session is older.
        let ids = sessions.map(\.id)
        XCTAssertLessThan(ids.firstIndex(of: "cc-5e6f7a8b") ?? .max, ids.firstIndex(of: "cc-2b3c4d5e") ?? -1)
    }

    /// The relay hangs up on an app it doesn't know, before that app has said a word.
    func testARelayThatHangsUpIsAnAnswerAndNotACrash() throws {
        let path = "/tmp/spike-\(getpid()).sock"
        let server = listener(at: path)
        defer { close(server); unlink(path) }
        let ended = expectation(description: "the connection ends")
        let client = try RelayClient(socket: path) { if $0 == nil { ended.fulfill() } }
        close(accept(server, nil, nil))
        wait(for: [ended], timeout: 5)
        // Written after the hang-up for certain.
        client.send("s", "hello")
        client.send("s", "hello again")
        Thread.sleep(forTimeInterval: 0.2)
    }
}

/// A listening Unix socket. Outside the class, whose own `bind` would hide the C one.
private func listener(at path: String) -> Int32 {
    unlink(path)
    #if canImport(Darwin)
        let server = socket(AF_UNIX, SOCK_STREAM, 0)
    #else
        let server = socket(AF_UNIX, Int32(SOCK_STREAM.rawValue), 0)
    #endif
    var address = sockaddr_un()
    address.sun_family = sa_family_t(AF_UNIX)
    withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: path.utf8) }
    let bound = withUnsafePointer(to: &address) {
        $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { bind(server, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
    }
    precondition(bound == 0 && listen(server, 1) == 0, "no listener at \(path)")
    return server
}
