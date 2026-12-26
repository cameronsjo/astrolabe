import ShellCore
import SwiftUI

struct Sidebar: View {
    @ObservedObject var model: ShellModel

    var body: some View {
        List {
            Section("Terminals") {
                ForEach(model.terminals) { t in
                    row(t.title, t.folder, state: t.state, symbol: "terminal", selected: model.terminal == t.id) { model.terminal = t.id }
                }
            }
            Section("Chats") {
                if model.sessions.isEmpty { Text("No relay sessions").foregroundStyle(.secondary) }
                ForEach(model.sessions) { s in
                    row(s.title, s.harness, state: s.state, symbol: "bubble.left", selected: model.session == s.id) { model.open(session: s.id) }
                }
            }
        }
        .listStyle(.sidebar)
    }

    private func row(_ title: String, _ detail: String, state: String, symbol: String, selected: Bool, open: @escaping () -> Void) -> some View {
        Button(action: open) {
            HStack(spacing: 8) {
                Image(systemName: symbol).foregroundStyle(.secondary).frame(width: 16)
                VStack(alignment: .leading, spacing: 1) {
                    Text(title).lineLimit(1)
                    if !detail.isEmpty { Text(detail).font(.caption).foregroundStyle(.secondary).lineLimit(1) }
                }
                Spacer(minLength: 4)
                StateDot(state: state)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .listRowBackground(selected ? RoundedRectangle(cornerRadius: 6).fill(.selection.opacity(0.35)).padding(.horizontal, 8) : nil)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

private struct StateDot: View {
    var state: String
    var body: some View {
        Circle().fill(color).frame(width: 7, height: 7).help(state).accessibilityLabel(state)
    }
    private var color: Color {
        switch state {
        case "working", "starting": .yellow
        case "blocked": .red
        case "done": .green
        default: .secondary.opacity(0.4)
        }
    }
}

struct ChatPane: View {
    @ObservedObject var model: ShellModel
    @State private var draft = ""

    var body: some View {
        VStack(spacing: 0) {
            if model.session == nil {
                ContentUnavailableView("No chat open", systemImage: "bubble.left.and.bubble.right", description: Text("Pick one in the sidebar."))
            } else {
                transcript
                if let note = model.relayNote {
                    Label(note, systemImage: "exclamationmark.triangle").font(.callout).foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, alignment: .leading).padding(12).textSelection(.enabled)
                }
                composer
            }
        }
        .frame(minWidth: 280)
    }

    private var transcript: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 14) {
                ForEach(model.rows) { ChatRowView(row: $0).equatable() }
            }
            .padding(16)
        }
        .defaultScrollAnchor(.bottom)
    }

    private var composer: some View {
        HStack(alignment: .bottom, spacing: 8) {
            TextField("Message", text: $draft, axis: .vertical)
                .textFieldStyle(.plain).lineLimit(1...8).onSubmit(send)
            if model.sessionState == "working" {
                Button(action: model.interrupt) { Image(systemName: "stop.circle.fill").font(.title2) }.buttonStyle(.plain).help("Stop")
            }
            Button(action: send) { Image(systemName: "arrow.up.circle.fill").font(.title2) }
                .buttonStyle(.plain).disabled(draft.isEmpty || !model.connected).help("Send")
        }
        .padding(10)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 10))
        .padding(12)
    }

    private func send() {
        let text = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, model.connected else { return }
        model.say(text)
        draft = ""
    }
}

/// Agent text is untrusted: Markdown is styled, but links are not live and nothing is fetched.
struct ChatRowView: View, Equatable {
    var row: ChatRow
    @State private var open = false
    nonisolated static func == (a: Self, b: Self) -> Bool { a.row == b.row }

    var body: some View {
        switch row.body {
        case .user(let text):
            Text(verbatim: text).textSelection(.enabled).padding(.horizontal, 12).padding(.vertical, 8)
                .background(.tint.opacity(0.18), in: RoundedRectangle(cornerRadius: 12))
                .frame(maxWidth: .infinity, alignment: .trailing)
        case .reply(let text): Text(styled(text)).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
        case .thinking(let text): Text(verbatim: text).font(.callout).italic().foregroundStyle(.secondary).lineLimit(4)
        case .note(let text): Text(verbatim: text).font(.callout).foregroundStyle(.secondary)
        case .tool(let name, let summary, let output, let state):
            DisclosureGroup(isExpanded: $open) {
                Text(verbatim: String(output.prefix(4000))).font(.system(.caption, design: .monospaced)).textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading).padding(.top, 6)
            } label: {
                HStack(spacing: 6) {
                    switch state {
                    case .running: ProgressView().controlSize(.mini)
                    case .done: Image(systemName: "checkmark").foregroundStyle(.green)
                    case .failed: Image(systemName: "xmark").foregroundStyle(.red)
                    }
                    Text(verbatim: name).fontWeight(.medium)
                    Text(verbatim: summary).font(.system(.callout, design: .monospaced)).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                }
            }
            .padding(10)
            .background(.quaternary.opacity(0.4), in: RoundedRectangle(cornerRadius: 8))
        }
    }

    private func styled(_ text: String) -> AttributedString {
        let options = AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace)
        guard var styled = try? AttributedString(markdown: text, options: options) else { return AttributedString(text) }
        for run in styled.runs where run.link != nil { styled[run.range].link = nil }
        return styled
    }
}
