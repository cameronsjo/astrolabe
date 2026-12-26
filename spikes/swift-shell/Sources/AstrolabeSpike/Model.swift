import Darwin
import Foundation
import ShellCore
import SwiftUI

/// The sidebar's lists and the open relay session. Everything arrives on other threads and is
/// folded here in batches, so a fast stream costs one update a frame and not one an event.
@MainActor
final class ShellModel: ObservableObject {
    @Published var terminals: [TerminalRecord] = []
    @Published var sessions: [RelaySession] = []
    @Published var terminal: String?
    @Published var session: String?
    @Published private(set) var rows: [ChatRow] = []
    @Published private(set) var sessionState = ""
    @Published private(set) var relayNote: String?
    @Published var terminalNote: String?

    let core: HcClient
    private let stateDir: URL
    private var relay: RelayClient?
    private var transcript = Transcript()
    private let inbox = Inbox()
    private var stateWatch: DispatchSourceFileSystemObject?
    var folds = 0

    init(core: HcClient, stateDir: URL) {
        (self.core, self.stateDir) = (core, stateDir)
        let changed = Flag()
        core.watch { [weak self] in
            if changed.raise() {
                DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) {
                    changed.clear()
                    self?.refreshTerminals()
                }
            }
        }
        refreshSessions()
        watchState()
    }

    func refreshTerminals() {
        core.call("terminal.list", [:]) { [weak self] result in
            guard case .success(let r) = result else { return }
            let list = (r["terminals"] as? [[String: Any]] ?? []).compactMap(TerminalRecord.init)
            DispatchQueue.main.async {
                guard let self else { return }
                if self.terminals != list { self.terminals = list }
                if self.terminal == nil || !list.contains(where: { $0.id == self.terminal }) { self.terminal = list.first?.id }
            }
        }
    }

    func newTerminal(_ argv: [String], folder: String, then: @escaping @MainActor (String) -> Void = { _ in }) {
        let env = ["TERM": "xterm-256color", "COLORTERM": "truecolor", "TERM_PROGRAM": "astrolabe-spike"]
        core.call("terminal.run", ["argv": argv, "cwd": folder, "env": env, "keep": true, "labels": [String: String]()]) { [weak self] result in
            DispatchQueue.main.async {
                switch result {
                case .success(let r):
                    guard let address = r["address"] as? String else { return }
                    self?.terminal = address
                    self?.refreshTerminals()
                    then(address)
                case .failure(let error): self?.terminalNote = error.description
                }
            }
        }
    }

    // MARK: the relay

    private func refreshSessions() {
        let list = RelaySession.list(stateFile: stateDir.appendingPathComponent("state.json"))
        if sessions != list { sessions = list }
    }

    /// The relay replaces state.json, so the folder is watched and not the file.
    private func watchState() {
        let fd = Darwin.open(stateDir.path, O_EVTONLY)
        guard fd >= 0 else { return }
        let source = DispatchSource.makeFileSystemObjectSource(fileDescriptor: fd, eventMask: .write, queue: .main)
        source.setEventHandler { [weak self] in self?.refreshSessions() }
        source.setCancelHandler { Darwin.close(fd) }
        source.resume()
        stateWatch = source
    }

    func open(session id: String) {
        guard session != id || relay == nil else { return }
        relay?.disconnect()
        relay = nil
        session = id
        transcript.reset()
        (rows, sessionState, relayNote) = ([], "", nil)
        let inbox = inbox
        inbox.start(id)
        do {
            let client = try RelayClient(socket: stateDir.appendingPathComponent("session.sock").path) { [weak self] frame in
                if inbox.put(frame, for: id) { DispatchQueue.main.async { self?.fold() } }
            }
            client.subscribe(id)
            relay = client
        } catch { relayNote = "\(error)" }
    }

    private func fold() {
        let frames = inbox.take()
        folds += 1
        for frame in frames {
            switch frame {
            case .events(let events, let reset):
                if reset { transcript.reset() }
                events.forEach { transcript.apply($0) }
            case .error(let text): relayNote = text
            case nil: relay = nil; if relayNote == nil { relayNote = "The relay closed the connection." }
            default: break
            }
        }
        if rows != transcript.rows { rows = transcript.rows }
        if sessionState != transcript.state { sessionState = transcript.state }
    }

    /// The bench feeds events through the same fold as the socket.
    func feed(_ events: [RelayEvent]) {
        if inbox.put(.events(events, reset: false), for: session ?? "") { fold() }
    }

    func say(_ text: String) {
        guard let session, let relay else { return }
        relayNote = nil
        relay.send(session, text)
    }

    func interrupt() { if let session { relay?.interrupt(session) } }
    var connected: Bool { relay != nil }
}

/// Frames waiting for the main thread. The first one in asks for a fold; the rest ride along.
private final class Inbox: @unchecked Sendable {
    private let lock = NSLock()
    private var frames: [RelayFrame?] = []
    private var session = ""
    func start(_ id: String) { lock.withLock { (session, frames) = (id, []) } }
    func put(_ frame: RelayFrame?, for id: String) -> Bool {
        lock.withLock {
            guard id == session else { return false }
            frames.append(frame)
            return frames.count == 1
        }
    }
    func take() -> [RelayFrame?] { lock.withLock { defer { frames = [] }; return frames } }
}
