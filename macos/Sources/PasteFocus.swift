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

enum PasteFocus {
    static func issue<Element: PasteElement>(frontmost: () -> Element?) -> String? {
        // Focus may move while an app answers accessibility queries. Recheck
        // the new editor before sending the single paste shortcut.
        for _ in 0..<3 {
            guard let app = frontmost() else { break }
            _ = app.attribute(kAXRoleAttribute)
            guard let window = app.element(kAXFocusedWindowAttribute),
                  let field = app.element(kAXFocusedUIElementAttribute) else { continue }
            let writable = isWritable(field)
            guard field == app.element(kAXFocusedUIElementAttribute),
                  window == app.element(kAXFocusedWindowAttribute),
                  app == frontmost() else { continue }
            if writable { return nil }
            break
        }
        return "No writable text field in focus"
    }

    private static func isWritable<Element: PasteElement>(_ field: Element) -> Bool {
        guard (field.attribute(kAXSubroleAttribute) as? String) != kAXSecureTextFieldSubrole,
              (field.attribute(kAXEnabledAttribute) as? Bool) != false,
              let role = field.attribute(kAXRoleAttribute) as? String,
              [kAXTextFieldRole, kAXTextAreaRole, kAXComboBoxRole].contains(role) else { return false }
        return field.writable(kAXValueAttribute) || field.writable(kAXSelectedTextAttribute)
    }
}
