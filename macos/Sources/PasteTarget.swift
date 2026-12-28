import AppKit
import ApplicationServices

enum PasteTarget {
    static func frontmost() -> AXUIElement? {
        guard let front = NSWorkspace.shared.frontmostApplication,
              front.processIdentifier != ProcessInfo.processInfo.processIdentifier else { return nil }
        let app = AXUIElementCreateApplication(front.processIdentifier)
        AXUIElementSetMessagingTimeout(app, 0.1)
        return app
    }

    // Chromium begins exposing web content when asked for the application's role.
    static func warmUp() {
        guard AXIsProcessTrusted() else { return }
        _ = frontmost()?.attribute(kAXRoleAttribute)
    }
}
