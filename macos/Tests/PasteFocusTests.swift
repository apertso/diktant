// swiftc macos/Sources/PasteFocus.swift macos/Tests/PasteFocusTests.swift -o target/paste-tests && target/paste-tests
import ApplicationServices
import Foundation

private final class Node: PasteElement {
    let role: String
    var window: Node?
    var field: Node?
    var enabled = true
    var secure = false
    var settable: String?
    var roleQueried = false
    var onWritable: (() -> Void)?

    init(_ role: String, settable: String? = nil) {
        self.role = role
        self.settable = settable
    }

    static func == (lhs: Node, rhs: Node) -> Bool { lhs === rhs }

    func attribute(_ name: String) -> CFTypeRef? {
        switch name {
        case kAXRoleAttribute: roleQueried = true; return role as CFString
        case kAXSubroleAttribute: return secure ? kAXSecureTextFieldSubrole as CFString : nil
        case kAXEnabledAttribute: return enabled ? kCFBooleanTrue : kCFBooleanFalse
        default: fatalError("Unexpected read of \(name)")
        }
    }

    func element(_ name: String) -> Node? {
        switch name {
        case kAXFocusedWindowAttribute: return window
        case kAXFocusedUIElementAttribute: return field
        default: fatalError("Unexpected lookup of \(name)")
        }
    }

    func writable(_ name: String) -> Bool {
        onWritable?()
        return name == settable
    }
}

@main
enum PasteFocusTests {
    static func main() {
        let app = Node(kAXApplicationRole)
        let window = Node(kAXWindowRole)
        let editor = Node(kAXTextAreaRole, settable: kAXValueAttribute)
        var active: Node? = app
        func canPaste() -> Bool { PasteFocus.issue(frontmost: { active }) == nil }

        // There need not be an editor or even a window at recording start.
        precondition(!canPaste())
        app.window = window
        app.field = Node("AXWebArea")
        precondition(!canPaste() && app.roleQueried)
        app.field = editor
        precondition(canPaste())
        app.window = Node(kAXWindowRole)
        app.field = Node(kAXTextFieldRole, settable: kAXSelectedTextAttribute)
        precondition(canPaste())

        // Changes while checking writability must trigger a new check.
        let other = Node(kAXApplicationRole)
        other.window = Node(kAXWindowRole)
        other.field = Node(kAXTextFieldRole, settable: kAXValueAttribute)
        app.field = editor
        editor.onWritable = { active = other }
        precondition(canPaste() && other.roleQueried)
        active = app
        other.field?.secure = true
        precondition(!canPaste())
        active = app
        editor.onWritable = { app.field = Node(kAXGroupRole, settable: kAXValueAttribute) }
        precondition(!canPaste())
        app.field = editor
        editor.onWritable = { app.window = Node(kAXWindowRole) }
        precondition(!canPaste())
        editor.onWritable = nil

        editor.enabled = false
        precondition(!canPaste())
        editor.enabled = true
        editor.secure = true
        precondition(!canPaste())
        editor.secure = false
        editor.settable = nil
        precondition(!canPaste())
        app.field = nil
        precondition(!canPaste())
        editor.settable = kAXValueAttribute
        app.field = editor
        app.window = nil
        precondition(!canPaste())
        app.window = window
        precondition(canPaste())
        active = nil
        precondition(!canPaste())
        print("Paste focus checks passed")
    }
}
