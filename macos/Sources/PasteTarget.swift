import AppKit
import ApplicationServices

/// A page may create or replace its editor while loading. Follow that change
/// only in the same window and only if the user did not interact with another app.
final class PasteTarget {
    private let pid: pid_t
    private let app: AXUIElement
    private var window: AXUIElement?
    private var initial: AXUIElement?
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
        window = Self.element(app, kAXFocusedWindowAttribute)
        initial = Self.editor(app)
    }

    deinit {
        if let input { NSEvent.removeMonitor(input) }
        if let activation { NSWorkspace.shared.notificationCenter.removeObserver(activation) }
    }

    func canPaste() -> Bool {
        guard !leftApp, NSWorkspace.shared.frontmostApplication?.processIdentifier == pid,
              let window, let lastWindow = Self.element(app, kAXFocusedWindowAttribute), CFEqual(window, lastWindow),
              let last = Self.editor(app) else { return false }
        if let initial, CFEqual(initial, last) { return true }
        return input != nil && !touched
    }

    private static func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success else { return nil }
        return value
    }

    private static func element(_ app: AXUIElement, _ name: String) -> AXUIElement? {
        guard let value = attribute(app, name), CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
        return (value as! AXUIElement)
    }

    private static func editor(_ app: AXUIElement) -> AXUIElement? {
        guard let field = element(app, kAXFocusedUIElementAttribute) else { return nil }
        AXUIElementSetMessagingTimeout(field, 0.1)
        guard (attribute(field, kAXSubroleAttribute) as? String) != kAXSecureTextFieldSubrole,
              (attribute(field, kAXEnabledAttribute) as? Bool) != false,
              let role = attribute(field, kAXRoleAttribute) as? String,
              [kAXTextFieldRole, kAXTextAreaRole, kAXComboBoxRole].contains(role) else { return nil }
        for name in [kAXValueAttribute, kAXSelectedTextAttribute] {
            var writable = DarwinBoolean(false)
            if AXUIElementIsAttributeSettable(field, name as CFString, &writable) == .success, writable.boolValue { return field }
        }
        return nil
    }
}
