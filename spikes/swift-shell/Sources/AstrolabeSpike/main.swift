import AppKit
import Combine
import CoreText
import ShellCore
import SwiftUI

/// The window: a system sidebar, the terminal, and the chat as an inspector.
@MainActor
final class ShellWindow: NSObject, NSApplicationDelegate, NSWindowDelegate {
    private(set) var window: NSWindow!
    private(set) var model: ShellModel!
    private(set) var pane: TerminalPane!
    private(set) var split = NSSplitViewController()
    private var watching: Set<AnyCancellable> = []
    private var bench: Bench?
    private let note = NSTextField(labelWithString: "")

    func applicationDidFinishLaunching(_ notification: Notification) {
        let env = ProcessInfo.processInfo.environment
        if let fonts = env["SPIKE_FONTS"] ?? Bundle.main.resourcePath.map({ $0 + "/fonts" }) {
            for name in ["JetBrainsMono-Variable.ttf", "JetBrainsMono-Italic-Variable.ttf", "SymbolsNerdFont-Regular.ttf"] {
                CTFontManagerRegisterFontsForURL(URL(fileURLWithPath: fonts).appendingPathComponent(name) as CFURL, .process, nil)
            }
        }
        // Its own core session unless told otherwise: never the one the everyday app uses.
        let session = env["SPIKE_SESSION"] ?? "swift-spike"
        let core: HcClient
        do { core = try HcClient(executable: env["SPIKE_HC"] ?? "\(NSHomeDirectory())/.local/bin/hc", session: session) } catch {
            FileHandle.standardError.write(Data("Can't reach herdr-core: \(error)\n".utf8))
            NSApp.activate(ignoringOtherApps: true)
            let alert = NSAlert()
            alert.messageText = "Can't reach herdr-core"
            alert.informativeText = "\(error)\n\nSPIKE_HC names the hc program to run."
            alert.runModal()
            return NSApp.terminate(nil)
        }
        let state = URL(fileURLWithPath: env["ASTROLABE_STATE_DIR"] ?? "\(NSHomeDirectory())/.local/state/astrolabe")
        model = ShellModel(core: core, stateDir: state)
        pane = TerminalPane(core: core)
        pane.grid.ended = { [weak self] text in self?.model.terminalNote = text }

        let center = NSViewController()
        center.view = NSView()
        note.textColor = .secondaryLabelColor
        note.isHidden = true
        for view in [pane!, note] as [NSView] {
            view.translatesAutoresizingMaskIntoConstraints = false
            center.view.addSubview(view)
        }
        let guide = center.view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            pane.topAnchor.constraint(equalTo: guide.topAnchor), pane.bottomAnchor.constraint(equalTo: center.view.bottomAnchor),
            pane.leadingAnchor.constraint(equalTo: guide.leadingAnchor), pane.trailingAnchor.constraint(equalTo: guide.trailingAnchor),
            note.centerXAnchor.constraint(equalTo: pane.centerXAnchor), note.bottomAnchor.constraint(equalTo: pane.bottomAnchor, constant: -16),
        ])
        // SwiftUI's ideal height would otherwise shrink the window to a strip.
        let sidebar = NSHostingController(rootView: Sidebar(model: model))
        let transcript = NSHostingController(rootView: ChatPane(model: model))
        (sidebar.sizingOptions, transcript.sizingOptions) = ([], [])
        let side = NSSplitViewItem(sidebarWithViewController: sidebar)
        (side.minimumThickness, side.maximumThickness) = (200, 340)
        let middle = NSSplitViewItem(viewController: center)
        middle.minimumThickness = 320
        let chat = NSSplitViewItem(inspectorWithViewController: transcript)
        (chat.minimumThickness, chat.maximumThickness) = (300, 560)
        [side, middle, chat].forEach(split.addSplitViewItem)

        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1280, height: 820), styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
        window.title = "Astrolabe spike"
        window.contentViewController = split
        window.toolbarStyle = .unified
        let bar = NSToolbar(identifier: "spike")
        bar.delegate = self
        bar.displayMode = .iconOnly
        window.toolbar = bar
        window.appearance = NSAppearance(named: .darkAqua)
        window.contentMinSize = NSSize(width: 640, height: 320)
        window.setContentSize(NSSize(width: 1280, height: 820))
        // SPIKE_PLAIN: one terminal in a 1024 by 674 window, as the shipped app opens it, to compare the two.
        if env["SPIKE_PLAIN"] != nil {
            (side.isCollapsed, chat.isCollapsed) = (true, true)
            window.setFrame(NSRect(x: 0, y: 0, width: 1024, height: 674), display: false)
        }
        window.center()
        if env["SPIKE_BENCH"] == nil, env["SPIKE_PLAIN"] == nil { window.setFrameAutosaveName("spike") }
        window.delegate = self
        window.makeKeyAndOrderFront(nil)
        // `run` starts the program from a terminal, not through the Dock, and macOS may then keep
        // its window behind the terminal's.
        window.orderFrontRegardless()
        NSApp.activate(ignoringOtherApps: true)

        model.$terminal.compactMap { $0 }.removeDuplicates().sink { [weak self] address in
            guard let self else { return }
            self.model.terminalNote = nil
            self.pane.grid.attach(address)
            self.window.makeFirstResponder(self.pane.grid)
        }.store(in: &watching)
        model.$terminalNote.sink { [weak self] text in
            self?.note.stringValue = text ?? ""
            self?.note.isHidden = text == nil
        }.store(in: &watching)

        if let out = env["SPIKE_BENCH"] {
            bench = Bench(shell: self, out: URL(fileURLWithPath: out))
            bench?.start()
        } else {
            // A fresh session has no terminal yet. SPIKE_RUN (a JSON argv) names one to open instead.
            let argv = env["SPIKE_RUN"].flatMap { try? JSONDecoder().decode([String].self, from: Data($0.utf8)) }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) { [weak self] in
                if let argv { self?.model.newTerminal(argv, folder: NSTemporaryDirectory()) } else if self?.model.terminals.isEmpty == true { self?.newTerminal(nil) }
            }
            if let first = model.sessions.first { model.open(session: first.id) }
        }
    }

    @objc func newTerminal(_ sender: Any?) {
        let shell = ProcessInfo.processInfo.environment["SPIKE_SHELL"] ?? ProcessInfo.processInfo.environment["SHELL"] ?? "/bin/zsh"
        model.newTerminal([shell, "-l"], folder: NSHomeDirectory())
    }

    @objc func toggleChat(_ sender: Any?) { split.splitViewItems[2].animator().isCollapsed.toggle() }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    static func menu(_ target: ShellWindow) -> NSMenu {
        let main = NSMenu()
        func add(_ title: String, _ items: [NSMenuItem]) {
            let menu = NSMenu(title: title)
            items.forEach(menu.addItem)
            let item = NSMenuItem()
            item.submenu = menu
            main.addItem(item)
        }
        func item(_ title: String, _ action: Selector, _ key: String, _ mods: NSEvent.ModifierFlags = .command, to: AnyObject? = nil) -> NSMenuItem {
            let i = NSMenuItem(title: title, action: action, keyEquivalent: key)
            (i.keyEquivalentModifierMask, i.target) = (mods, to)
            return i
        }
        add("App", [item("Quit", #selector(NSApplication.terminate(_:)), "q")])
        add("File", [item("New Terminal", #selector(newTerminal(_:)), "t", to: target), item("Close Window", #selector(NSWindow.performClose(_:)), "w")])
        add("Edit", [
            item("Cut", #selector(NSText.cut(_:)), "x"), item("Copy", #selector(NSText.copy(_:)), "c"), item("Paste", #selector(NSText.paste(_:)), "v"),
            item("Select All", #selector(NSText.selectAll(_:)), "a"),
        ])
        add("View", [
            item("Toggle Sidebar", #selector(NSSplitViewController.toggleSidebar(_:)), "s", [.command, .control]),
            item("Toggle Chat", #selector(toggleChat(_:)), "i", [.command, .option], to: target),
            item("Full Screen", #selector(NSWindow.toggleFullScreen(_:)), "f", [.command, .control]),
        ])
        return main
    }
}

extension ShellWindow: NSToolbarDelegate {
    private static let add = NSToolbarItem.Identifier("add")
    private static let chat = NSToolbarItem.Identifier("chat")

    func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
        [.toggleSidebar, .sidebarTrackingSeparator, .flexibleSpace, Self.add, .inspectorTrackingSeparator, .flexibleSpace, Self.chat]
    }

    func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] { toolbarDefaultItemIdentifiers(toolbar) }

    func toolbar(_ toolbar: NSToolbar, itemForItemIdentifier id: NSToolbarItem.Identifier, willBeInsertedIntoToolbar flag: Bool) -> NSToolbarItem? {
        let (symbol, label, action): (String, String, Selector)
        switch id {
        case Self.add: (symbol, label, action) = ("plus", "New Terminal", #selector(newTerminal(_:)))
        case Self.chat: (symbol, label, action) = ("sidebar.right", "Chat", #selector(toggleChat(_:)))
        default: return nil
        }
        let item = NSToolbarItem(itemIdentifier: id)
        item.image = NSImage(systemSymbolName: symbol, accessibilityDescription: label)
        (item.label, item.toolTip, item.target, item.action, item.isBordered) = (label, label, self, action, true)
        return item
    }
}

// SPIKE_PROBE=<file>: write what the relay answers this program, and leave (scripts/ci-check).
if let file = ProcessInfo.processInfo.environment["SPIKE_PROBE"] {
    let socket = (ProcessInfo.processInfo.environment["ASTROLABE_STATE_DIR"] ?? "") + "/session.sock"
    let answered = DispatchSemaphore(value: 0)
    let said = Box<String>()
    let client = try? RelayClient(socket: socket) { frame in
        switch frame {
        case .error(let text): said.value = text
        case .hello(let version): said.value = "hello from relay \(version)"
        default: if said.value == nil { said.value = "closed without a word" }
        }
        answered.signal()
    }
    _ = answered.wait(timeout: .now() + 5)
    try? (said.value ?? (client == nil ? "no relay" : "no answer")).write(toFile: file, atomically: true, encoding: .utf8)
    exit(0)
}

MainActor.assumeIsolated {
    let app = NSApplication.shared
    let shell = ShellWindow()
    app.setActivationPolicy(.regular)
    app.mainMenu = ShellWindow.menu(shell)
    app.delegate = shell
    withExtendedLifetime(shell) { app.run() }
}
