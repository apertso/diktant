import AppKit
import SwiftUI

/// Colors from the Windows app.
enum Palette {
    static let ink = Color(hex: 0x162f28)
    static let muted = Color(hex: 0x63726c)
    static let green = Color(hex: 0x105b48)
    static let paper = Color(hex: 0xfdfefd)
    static let rail = Color(hex: 0xf3f6f2)
    static let hero = Color(hex: 0xe6f1e7)
    static let line = Color(hex: 0xdfe7e1)
    static let border = Color(hex: 0xd2ded7)
    static let borderHover = Color(hex: 0xa5bbb0)
    static let focus = Color(hex: 0x478f76)
    static let placeholder = Color(hex: 0x74857d)
    static let error = Color(hex: 0x97432f)
}

extension Color {
    init(hex: UInt32) {
        self.init(.sRGB, red: Double(hex >> 16 & 255) / 255, green: Double(hex >> 8 & 255) / 255, blue: Double(hex & 255) / 255, opacity: 1)
    }
}

extension View {
    /// Windows text sizes with the system font. The line height is the one the Windows layout uses.
    func type(_ size: CGFloat, bold: Bool = false) -> some View { font(.system(size: size, weight: bold ? .semibold : .regular)) }
    func line(_ size: CGFloat, bold: Bool = false) -> some View { type(size, bold: bold).lineLimit(1).frame(height: ceil(size * 1.3301)) }
}

struct Rule: View {
    var vertical = false
    var body: some View { Rectangle().fill(Palette.line).frame(width: vertical ? 1 : nil, height: vertical ? nil : 1) }
}

struct Look: ButtonStyle {
    enum Kind { case primary, stop, plain, quiet, icon, remove, nav(Bool) }
    var kind = Kind.plain
    var height: CGFloat?

    func makeBody(configuration: Configuration) -> some View { Face(kind: kind, height: height, configuration: configuration) }

    private struct Face: View {
        let kind: Kind
        let height: CGFloat?
        let configuration: Configuration
        @Environment(\.isEnabled) private var enabled
        @State private var hover = false

        var body: some View {
            let look = colors
            sized
                .foregroundStyle(look.text)
                .background(RoundedRectangle(cornerRadius: radius).fill(look.fill))
                .contentShape(Rectangle())
                .onHover { hover = $0 }
        }

        @ViewBuilder private var sized: some View {
            switch kind {
            case .primary, .stop: configuration.label.type(14, bold: true).lineLimit(1).padding(.horizontal, 18).frame(height: height ?? 39).fixedSize()
            case .plain: configuration.label.type(14).lineLimit(1).padding(.horizontal, 10).frame(height: height ?? 31).fixedSize()
            case .quiet: configuration.label.type(13).lineLimit(1).padding(.horizontal, 10).frame(height: height ?? 30).fixedSize()
            case .icon, .remove: configuration.label.frame(width: 32, height: height ?? 32)
            case .nav(let on): configuration.label.type(15, bold: on).padding(.horizontal, 14).frame(width: 166, height: 41, alignment: .leading)
            }
        }

        private var radius: CGFloat {
            switch kind { case .primary, .stop: return 9; default: return 8 }
        }

        private var colors: (fill: Color, text: Color) {
            func pick(_ rest: Color, _ over: UInt32, _ pressed: UInt32) -> Color {
                enabled && configuration.isPressed ? Color(hex: pressed) : enabled && hover ? Color(hex: over) : rest
            }
            let faded = Color(hex: 0x91a099)
            switch kind {
            case .primary where !enabled, .stop where !enabled: return (Color(hex: 0xe5ede8), Color(hex: 0x526a5e))
            case .primary: return (pick(Palette.green, 0x074a3b, 0x053f32), .white)
            case .stop: return (pick(Color(hex: 0x923d2c), 0x823224, 0x823224), .white)
            case .plain: return (pick(.clear, 0xeaf1ec, 0xdfebe4), enabled ? Palette.ink : faded)
            case .icon: return (pick(.clear, 0xeaf1ec, 0xdfebe4), Palette.muted)
            case .quiet: return (pick(.clear, 0xfbefec, 0xfbefec), !enabled ? faded : hover ? Color(hex: 0x923d2c) : Color(hex: 0x536961))
            case .remove: return (pick(.clear, 0xfbe4df, 0xf5ccc3), Palette.muted)
            case .nav(true): return (Color(hex: 0xdcece3), Color(hex: 0x0c5844))
            case .nav(false): return (pick(.clear, 0xe8eee8, 0xdfebe4), Palette.ink)
            }
        }
    }
}

/// A button label with a mark before the text.
struct Tag: View {
    let text: String
    let mark: Mark
    let size: CGFloat
    var tint: Color?
    init(_ text: String, _ mark: Mark, _ size: CGFloat, tint: Color? = nil) { self.text = text; self.mark = mark; self.size = size; self.tint = tint }
    var body: some View {
        HStack(spacing: 6) {
            if let tint { Icon(mark, size).foregroundStyle(tint) } else { Icon(mark, size) }
            Text(text)
        }
    }
}

struct IconButton: View {
    let mark: Mark
    let help: String
    var size: CGFloat = 17
    var tint: Color?
    var kind = Look.Kind.icon
    var height: CGFloat?
    let action: () -> Void

    var body: some View {
        Button(action: action) { if let tint { Icon(mark, size).foregroundStyle(tint) } else { Icon(mark, size) } }
            .buttonStyle(Look(kind: kind, height: height))
            .help(help)
            .accessibilityLabel(help)
    }
}

/// A rounded text box that looks the same for text and keys.
struct Field: View {
    let name: String
    let hint: String
    @Binding var text: String
    var secret = false
    var height: CGFloat = 39
    var submit: () -> Void = {}
    @FocusState private var focused: Bool
    @State private var hover = false
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        Group {
            if secret { SecureField(name, text: $text, prompt: Text("")) } else { TextField(name, text: $text, prompt: Text("")) }
        }
        .labelsHidden()
        .textFieldStyle(.plain)
        .type(14)
        .foregroundStyle(Palette.ink)
        .focused($focused)
        .onSubmit(submit)
        // A system prompt would take the text's own color here.
        .background(alignment: .leading) {
            if text.isEmpty { Text(hint).type(14).lineLimit(1).minimumScaleFactor(0.85).foregroundStyle(Palette.placeholder).accessibilityHidden(true) }
        }
        .padding(.horizontal, 13)
        .frame(height: height)
        .background(RoundedRectangle(cornerRadius: 9).fill(enabled ? Color.white : Color(hex: 0xf5f7f5)))
        .overlay(RoundedRectangle(cornerRadius: 9).strokeBorder(focused ? Palette.focus : hover ? Palette.borderHover : Palette.border, lineWidth: 1))
        .onHover { hover = $0 }
        .accessibilityLabel(name)
        .accessibilityHint(text.isEmpty ? hint : "")
    }
}

/// The Windows choice box. The list itself is a normal Mac menu.
struct Combo<Value: Hashable>: View {
    let name: String
    let options: [(Value, String)]
    @Binding var value: Value
    var height: CGFloat = 38
    @State private var hover = false
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        HStack {
            Text(options.first { $0.0 == value }?.1 ?? "").type(14).lineLimit(1).foregroundStyle(enabled ? Palette.ink : Palette.muted)
            Spacer(minLength: 8)
            Icon(.down, 16).foregroundStyle(Palette.muted)
        }
        .padding(.horizontal, 12)
        .frame(height: height)
        .background(RoundedRectangle(cornerRadius: 9.5).fill(enabled ? Color.white : Color(hex: 0xf5f7f5)))
        .overlay(RoundedRectangle(cornerRadius: 9.5).strokeBorder(hover ? Palette.borderHover : Palette.border, lineWidth: 1))
        .onHover { hover = $0 && enabled }
        .overlay {
            ChoiceMenu(name: name, titles: options.map { $0.1 }, selected: options.firstIndex { $0.0 == value }, enabled: enabled) { value = options[$0].0 }
        }
    }
}

/// An invisible pop-up button over the painted box, so keyboard and VoiceOver work as usual.
private struct ChoiceMenu: NSViewRepresentable {
    let name: String
    let titles: [String]
    let selected: Int?
    let enabled: Bool
    let choose: (Int) -> Void

    final class Target: NSObject {
        var choose: (Int) -> Void = { _ in }
        @objc func picked(_ sender: NSPopUpButton) { choose(sender.indexOfSelectedItem) }
    }
    final class Button: NSPopUpButton {
        override func draw(_ dirtyRect: NSRect) {}
        override var intrinsicContentSize: NSSize { NSSize(width: NSView.noIntrinsicMetric, height: NSView.noIntrinsicMetric) }
    }

    func makeCoordinator() -> Target { Target() }
    func makeNSView(context: Context) -> Button {
        let button = Button(frame: .zero, pullsDown: false)
        button.isBordered = false
        button.target = context.coordinator
        button.action = #selector(Target.picked)
        button.setAccessibilityLabel(name)
        return button
    }
    func updateNSView(_ button: Button, context: Context) {
        context.coordinator.choose = choose
        if button.itemTitles != titles {
            button.removeAllItems()
            // addItem(withTitle:) would drop devices that share a name.
            for title in titles { button.menu?.addItem(NSMenuItem(title: title, action: nil, keyEquivalent: "")) }
        }
        button.selectItem(at: selected ?? -1)
        button.isEnabled = enabled
    }
    func sizeThatFits(_ proposal: ProposedViewSize, nsView: Button, context: Context) -> CGSize? {
        CGSize(width: proposal.width ?? 0, height: proposal.height ?? 0)
    }
}

struct Switch: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View { Face(configuration: configuration) }

    private struct Face: View {
        let configuration: Configuration
        @State private var hover = false
        @Environment(\.isEnabled) private var enabled
        var body: some View {
            Button { configuration.isOn.toggle() } label: {
                Capsule().fill(Color(hex: configuration.isOn ? 0x105b48 : 0x93a59d))
                    .brightness(hover && enabled ? -0.05 : 0)
                    .overlay(alignment: configuration.isOn ? .trailing : .leading) { Circle().fill(.white).frame(width: 16, height: 16).padding(3) }
                    .frame(width: 36, height: 22)
                    .padding(4)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .opacity(enabled ? 1 : 0.52)
            .onHover { hover = $0 }
            .accessibilityRepresentation { Toggle(isOn: configuration.$isOn) { configuration.label } }
        }
    }
}
