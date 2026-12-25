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
        app.window = window
        // A cold Chromium page exposes its editor asynchronously after the app role query.
        app.field = Node("AXWebArea")
        let cold = PasteFocus(app)
        if app.roleQueried { app.field = editor }
        precondition(cold.issue(in: app, canFollow: true) == nil)
        precondition(cold.issue(in: app, canFollow: false) != nil)

        let ready = PasteFocus(app)
        precondition(ready.issue(in: app, canFollow: false) == nil)
        editor.onWritable = { app.window = Node(kAXWindowRole) }
        precondition(ready.issue(in: app, canFollow: true) == "Window changed")
        app.window = window
        editor.onWritable = { app.field = Node(kAXGroupRole) }
        precondition(ready.issue(in: app, canFollow: true) == "Text field changed")
        editor.onWritable = nil
        app.field = Node(kAXTextFieldRole, settable: kAXSelectedTextAttribute)
        precondition(ready.issue(in: app, canFollow: false) != nil)
        precondition(ready.issue(in: app, canFollow: true) == nil)

        app.field = editor
        editor.enabled = false
        precondition(ready.issue(in: app, canFollow: true) != nil)
        editor.enabled = true
        editor.secure = true
        precondition(ready.issue(in: app, canFollow: true) != nil)
        editor.secure = false
        editor.settable = nil
        precondition(ready.issue(in: app, canFollow: true) != nil)
        app.field = Node(kAXGroupRole, settable: kAXValueAttribute)
        precondition(ready.issue(in: app, canFollow: true) != nil)
        app.field = nil
        precondition(ready.issue(in: app, canFollow: true) != nil)

        editor.settable = kAXValueAttribute
        app.field = editor
        app.window = Node(kAXWindowRole)
        precondition(ready.issue(in: app, canFollow: true) != nil)
        app.window = nil
        precondition(ready.issue(in: app, canFollow: true) != nil)
        let missing = PasteFocus(app)
        app.window = window
        precondition(missing.issue(in: app, canFollow: true) != nil)
        print("Paste focus checks passed")
    }
}
