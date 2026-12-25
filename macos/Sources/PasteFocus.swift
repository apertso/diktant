import ApplicationServices
import Foundation

/// Only inspect accessibility metadata. In particular, never read the field's value or selection.
protocol PasteElement: Equatable {
    func attribute(_ name: String) -> CFTypeRef?
    func element(_ name: String) -> Self?
    func writable(_ name: String) -> Bool
}

extension AXUIElement: PasteElement {
    func attribute(_ name: String) -> CFTypeRef? {
        var value: CFTypeRef?
        guard AXUIElementCopyAttributeValue(self, name as CFString, &value) == .success else { return nil }
        return value
    }

    func element(_ name: String) -> Self? {
        guard let value = attribute(name), CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
        let element = value as! Self
        AXUIElementSetMessagingTimeout(element, 0.1)
        return element
    }

    func writable(_ name: String) -> Bool {
        var writable = DarwinBoolean(false)
        return AXUIElementIsAttributeSettable(self, name as CFString, &writable) == .success && writable.boolValue
    }
}

struct PasteFocus<Element: PasteElement> {
    private let window: Element?
    private let initial: Element?

    init(_ app: Element) {
        // Chromium starts exposing web content when an assistive client asks for the
        // application's role. Do this at Start so the tree can load while recording.
        _ = app.attribute(kAXRoleAttribute)
        window = app.element(kAXFocusedWindowAttribute)
        initial = Self.editor(app)
    }

    func issue(in app: Element, canFollow: Bool) -> String? {
        guard let window, let current = app.element(kAXFocusedWindowAttribute) else { return "Couldn’t verify the window" }
        guard window == current else { return "Window changed" }
        guard let last = Self.editor(app) else { return "No writable text field in focus" }
        guard initial == last || canFollow else { return "Text field changed" }
        // An app can change focus while answering the writability queries.
        // Never follow a second change without checking the new editor.
        guard app.element(kAXFocusedUIElementAttribute) == last else { return "Text field changed" }
        guard let finalWindow = app.element(kAXFocusedWindowAttribute) else { return "Couldn’t verify the window" }
        return finalWindow == window ? nil : "Window changed"
    }

    private static func editor(_ app: Element) -> Element? {
        guard let field = app.element(kAXFocusedUIElementAttribute),
              (field.attribute(kAXSubroleAttribute) as? String) != kAXSecureTextFieldSubrole,
              (field.attribute(kAXEnabledAttribute) as? Bool) != false,
              let role = field.attribute(kAXRoleAttribute) as? String,
              [kAXTextFieldRole, kAXTextAreaRole, kAXComboBoxRole].contains(role),
              field.writable(kAXValueAttribute) || field.writable(kAXSelectedTextAttribute) else { return nil }
        return field
    }
}
