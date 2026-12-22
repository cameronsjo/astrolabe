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
}
