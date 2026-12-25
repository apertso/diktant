import AppKit
import ApplicationServices

/// A page may create or replace its editor while loading. Follow that change
/// only in the same window and only if the user did not interact with another app.
final class PasteTarget {
    private let pid: pid_t
    private let app: AXUIElement
    private var focus: PasteFocus<AXUIElement>?
    private var touched = false
    private var leftApp = false
    private var input: Any?
    private var activation: NSObjectProtocol?

    init?(shortcut: String) {
        guard let front = NSWorkspace.shared.frontmostApplication,
              front.processIdentifier != ProcessInfo.processInfo.processIdentifier else { return nil }
        pid = front.processIdentifier
        app = AXUIElementCreateApplication(pid)
        let binding = HotKeys.options.first { $0.0 == shortcut }
        var flags: NSEvent.ModifierFlags = []
        if shortcut.contains("⌃") { flags.insert(.control) }
        if shortcut.contains("⌥") { flags.insert(.option) }
        if shortcut.contains("⇧") { flags.insert(.shift) }
        // Global events exclude Diktant's own buttons. Never collect typed text.
        input = NSEvent.addGlobalMonitorForEvents(matching: [.keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown]) { [weak self] event in
            if event.type == .keyDown, UInt32(event.keyCode) == binding?.1,
               event.modifierFlags.intersection([.command, .control, .option, .shift]) == flags { return }
            self?.touched = true
        }
        activation = NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.didActivateApplicationNotification,
            object: nil, queue: .main) { [weak self] note in
                guard let self, let active = note.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication else { return }
                if active.processIdentifier != self.pid { self.leftApp = true }
            }
    }

    // Let the microphone start before querying an app that may be busy.
    func inspect() {
        guard AXIsProcessTrusted() else { return }
        AXUIElementSetMessagingTimeout(app, 0.1)
        focus = PasteFocus(app)
    }

    deinit {
        if let input { NSEvent.removeMonitor(input) }
        if let activation { NSWorkspace.shared.notificationCenter.removeObserver(activation) }
    }

    func pasteIssue() -> String? {
        guard !leftApp, NSWorkspace.shared.frontmostApplication?.processIdentifier == pid else { return "App changed" }
        guard let focus else { return "Couldn’t verify focus at start" }
        if let issue = focus.issue(in: app, canFollow: input != nil && !touched) { return issue }
        // A busy app can take time to answer accessibility queries.
        return !leftApp && NSWorkspace.shared.frontmostApplication?.processIdentifier == pid ? nil : "App changed"
    }
}
