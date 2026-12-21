import SwiftUI

/// Colors from the Windows app.
enum Palette {
    static let ink = Color(hex: 0x162f28)
    static let muted = Color(hex: 0x63726c)
    static let green = Color(hex: 0x105b48)
    static let paper = Color(hex: 0xfdfefd)
    static let rail = Color(hex: 0xf3f6f2)
    static let hero = Color(hex: 0xe6f1e7)
    static let line = Color(hex: 0xe3ebe5)
    static let error = Color(hex: 0x963d2a)
    static let lime = Color(hex: 0xe0ffab)
}

extension Color {
    init(hex: UInt32) {
        self.init(.sRGB, red: Double(hex >> 16 & 255) / 255, green: Double(hex >> 8 & 255) / 255, blue: Double(hex & 255) / 255, opacity: 1)
    }
}

struct Look: ButtonStyle {
    enum Kind { case primary, stop, plain, quiet }
    var kind = Kind.plain
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        let filled = kind == .primary || kind == .stop
        let fill = kind == .primary ? Palette.green : kind == .stop ? Color(hex: 0xb3342b) : kind == .plain ? Color.white : Color.clear
        configuration.label
            .font(.system(size: 13, weight: .semibold))
            .foregroundStyle(filled ? Color.white : kind == .plain ? Palette.green : Palette.muted)
            .padding(.horizontal, 14)
            .frame(minHeight: 34)
            .background(RoundedRectangle(cornerRadius: 9).fill(fill))
            .overlay(RoundedRectangle(cornerRadius: 9).stroke(Palette.line, lineWidth: kind == .plain ? 1 : 0))
            .contentShape(Rectangle())
            .opacity(enabled ? (configuration.isPressed ? 0.75 : 1) : 0.45)
            .fixedSize()
    }
}

/// The five bars from the app icon.
struct Mark: View {
    var body: some View {
        HStack(spacing: 2) {
            ForEach([5.0, 15.0, 22.0, 11.0, 6.0], id: \.self) { height in
                RoundedRectangle(cornerRadius: 1.2).fill(Palette.lime).frame(width: 2.4, height: height)
            }
        }
        .frame(width: 33, height: 33)
        .background(RoundedRectangle(cornerRadius: 10).fill(Palette.green))
        .accessibilityHidden(true)
    }
}

struct IconButton: View {
    let icon: String
    let help: String
    var tint = Palette.muted
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: icon).font(.system(size: 14)).foregroundStyle(tint).frame(width: 32, height: 32).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(help)
        .accessibilityLabel(help)
    }
}

/// A rounded text box that looks the same for text and keys.
struct Box: ViewModifier {
    func body(content: Content) -> some View {
        content
            .textFieldStyle(.plain)
            .font(.system(size: 14))
            .foregroundStyle(Palette.ink)
            .padding(.horizontal, 11)
            .frame(height: 38)
            .background(RoundedRectangle(cornerRadius: 9).fill(Color.white))
            .overlay(RoundedRectangle(cornerRadius: 9).stroke(Palette.line, lineWidth: 1))
    }
}

struct MainView: View {
    @ObservedObject var app: AppDelegate

    var body: some View {
        HStack(spacing: 0) {
            rail
            Rectangle().fill(Palette.line).frame(width: 1)
            page
                .padding(EdgeInsets(top: 44, leading: 40, bottom: 24, trailing: 40))
                .frame(maxWidth: 930, maxHeight: .infinity, alignment: .topLeading)
                .frame(maxWidth: .infinity)
        }
        .background(Palette.paper)
        .foregroundStyle(Palette.ink)
        .tint(Palette.green)
        .ignoresSafeArea()
    }

    @ViewBuilder private var page: some View {
        switch app.tab {
        case .home: HomePage(app: app)
        case .dictionary: DictionaryPage(app: app)
        case .settings: SettingsPage(app: app)
        }
    }

    private var rail: some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack(spacing: 10) {
                Mark()
                Text("Diktant").font(.system(size: 21, weight: .semibold))
            }
            .padding(EdgeInsets(top: 48, leading: 12, bottom: 20, trailing: 0))
            nav("Home", "house", .home)
            nav("Dictionary", "book", .dictionary)
            Spacer()
            nav("Settings", "gearshape", .settings)
            Divider().padding(.vertical, 6)
            Label(privacy.0, systemImage: privacy.1)
                .font(.system(size: 12))
                .foregroundStyle(Palette.muted)
                .padding(.leading, 12)
        }
        .padding(EdgeInsets(top: 0, leading: 14, bottom: 18, trailing: 14))
        .frame(width: 193)
        .frame(maxHeight: .infinity)
        .background(Palette.rail)
    }

    private func nav(_ title: String, _ icon: String, _ tab: AppDelegate.Tab) -> some View {
        Button { app.tab = tab } label: {
            HStack(spacing: 10) {
                Image(systemName: icon).frame(width: 20)
                Text(title)
                Spacer()
            }
            .font(.system(size: 14, weight: app.tab == tab ? .semibold : .regular))
            .padding(.horizontal, 12)
            .frame(height: 41)
            .background(RoundedRectangle(cornerRadius: 10).fill(app.tab == tab ? Color(hex: 0xdfebe1) : Color.clear))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(app.tab == tab ? .isSelected : [])
    }

    private var privacy: (String, String) {
        switch (app.settings.useAzure != false, app.settings.editor == "groq") {
        case (true, true): return ("Azure + Groq", "cloud")
        case (true, false): return ("Azure · Cloud", "cloud")
        case (false, true): return ("Groq · Cloud", "cloud")
        case (false, false): return ("On-device", "checkmark.shield")
        }
    }
}

// MARK: Home

struct HomePage: View {
    @ObservedObject var app: AppDelegate
    @State private var clearing = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text(greeting).font(.system(size: 24, weight: .semibold)).lineLimit(1)
                Spacer()
                Text(app.statusText)
                    .font(.system(size: 13, weight: .semibold))
                    .lineLimit(1)
                    .foregroundStyle(tone.1)
                    .padding(.horizontal, 12)
                    .frame(height: 28)
                    .background(RoundedRectangle(cornerRadius: 14).fill(tone.0))
            }
            banner.padding(.top, 24)
            if !app.canInsert { access.padding(.top, 14) }
            HStack {
                Text("Recent dictations").font(.system(size: 16, weight: .semibold))
                Spacer()
                if !app.history.isEmpty { Button("Clear all") { clearing = true }.buttonStyle(Look(kind: .quiet)) }
            }
            .frame(height: 34)
            .padding(.top, 22)
            Rectangle().fill(Palette.line).frame(height: 1).padding(.top, 8)
            if app.history.isEmpty && app.failed == nil { empty } else { list }
        }
        .confirmationDialog("Clear recent dictations?", isPresented: $clearing) {
            Button("Clear all", role: .destructive) { app.clearHistory() }
        } message: { Text("This deletes every dictation in this list.") }
    }

    private var greeting: String {
        let hour = Calendar.current.component(.hour, from: Date())
        let part = hour < 12 ? "Good morning" : hour < 18 ? "Good afternoon" : "Good evening"
        let name = NSFullUserName().split(separator: " ").first.map(String.init) ?? ""
        return name.isEmpty ? part : "\(part), \(name)"
    }

    private var tone: (Color, Color) {
        if app.stage == .recording || (app.stage == .idle && !app.usable && app.download == nil) { return (Color(hex: 0xfbece7), Palette.error) }
        if app.stage == .idle && app.usable { return (Color(hex: 0xe3f3e8), Palette.green) }
        return (Color(hex: 0xeef2ef), Color(hex: 0x536961))
    }

    private var banner: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("Dictate anywhere").font(.system(size: 31, design: .serif)).foregroundStyle(Color(hex: 0x143b2e))
            hint.padding(.top, 10)
            HStack(spacing: 10) { actions }.padding(.top, 20)
        }
        .padding(.horizontal, 29)
        .frame(maxWidth: .infinity, minHeight: 190, alignment: .leading)
        .background(alignment: .trailing) {
            HStack(spacing: 9) {
                ForEach(Array([26.0, 62.0, 104.0, 74.0, 128.0, 88.0, 50.0, 24.0].enumerated()), id: \.offset) { _, height in
                    RoundedRectangle(cornerRadius: 4).fill(Palette.green.opacity(0.1)).frame(width: 8, height: height)
                }
            }
            .padding(.trailing, 34)
            .accessibilityHidden(true)
        }
        .background(RoundedRectangle(cornerRadius: 18).fill(Palette.hero))
    }

    private var hint: some View {
        HStack(spacing: 6) {
            if app.settings.shortcut != "Off" {
                Text("Hold or press")
                Text(app.settings.shortcut)
                    .font(.system(size: 13, weight: .semibold))
                    .padding(.horizontal, 7)
                    .frame(height: 23)
                    .background(RoundedRectangle(cornerRadius: 5).fill(Color(hex: 0xf8fcf6)))
                    .overlay(RoundedRectangle(cornerRadius: 5).stroke(Color(hex: 0xbdcec1), lineWidth: 1))
                Text("to speak")
            } else if app.settings.bar { Text("Click the floating bar to speak.") }
            else { Text("Set a shortcut in Settings to dictate anywhere.") }
        }
        .font(.system(size: 14))
    }

    @ViewBuilder private var actions: some View {
        switch app.stage {
        case .recording:
            Button { app.stop() } label: { Label("Stop", systemImage: "stop.fill") }.buttonStyle(Look(kind: .stop))
            Button("Cancel") { app.cancel() }.buttonStyle(Look(kind: .plain))
        case .processing:
            Button("Processing…") {}.buttonStyle(Look(kind: .primary)).disabled(true)
            Button("Cancel") { app.cancel() }.buttonStyle(Look(kind: .plain))
        case .idle:
            if app.usable {
                Button { app.toggle() } label: { Label("Start dictation", systemImage: "mic.fill") }.buttonStyle(Look(kind: .primary))
            } else if app.download != nil {
                Button("Cancel download") { app.cancelDownload() }.buttonStyle(Look(kind: .plain))
            } else {
                if app.needsSetup {
                    Button { app.tab = .settings } label: { Label("Set up Azure", systemImage: "gearshape") }.buttonStyle(Look(kind: .primary))
                }
                modelButton
            }
        }
    }

    @ViewBuilder private var modelButton: some View {
        let kind: Look.Kind = app.needsSetup ? .plain : .primary
        switch app.model {
        case .missing(let bytes): Button("Download \(app.offlineName) (\(mb(bytes)))") { app.prepare() }.buttonStyle(Look(kind: kind))
        case .failed: Button("Retry") { app.prepare() }.buttonStyle(Look(kind: kind))
        default: Button("Loading…") {}.buttonStyle(Look(kind: kind)).disabled(true)
        }
    }

    /// Diktant can record without this permission, but it can't paste.
    private var access: some View {
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text("Allow Diktant to insert text").font(.system(size: 14, weight: .semibold))
                Text("Turn on Diktant in Privacy & Security → Accessibility. Until then, copy dictations from here.")
                    .font(.system(size: 13)).foregroundStyle(Palette.muted).fixedSize(horizontal: false, vertical: true)
            }
            Spacer()
            Button("Allow") { app.allowAccessibility() }.buttonStyle(Look(kind: .primary))
        }
        .padding(14)
        .background(RoundedRectangle(cornerRadius: 13).fill(Palette.rail))
    }

    private var empty: some View {
        VStack(spacing: 6) {
            Image(systemName: "waveform").font(.system(size: 34)).foregroundStyle(Palette.green.opacity(0.5)).padding(.bottom, 8)
            Text("No dictations yet").font(.system(size: 15, weight: .semibold))
            Text("Your transcripts stay here until you quit Diktant.").font(.system(size: 13)).foregroundStyle(Palette.muted)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var list: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                if let failed = app.failed { failedRow(failed) }
                ForEach(app.history) { entry in EntryRow(app: app, entry: entry) }
            }
        }
        .frame(maxHeight: .infinity)
    }

    private func failedRow(_ failed: FailedAudio) -> some View {
        VStack(spacing: 0) {
            HStack {
                VStack(alignment: .leading, spacing: 4) {
                    Text(app.retrying ? "Retrying Azure…" : "\(failed.reason) · \(failed.length)")
                        .font(.system(size: 14, weight: .semibold)).foregroundStyle(Palette.error)
                    Text(app.cloud ? "Only the latest failed recording is kept until you quit." : "Set up Azure in Settings to retry this recording.")
                        .font(.system(size: 13)).foregroundStyle(Palette.muted)
                }
                Spacer()
                Button("Discard") { app.discardFailed() }.buttonStyle(Look(kind: .quiet)).disabled(app.stage != .idle)
                Button("Retry") { app.retry() }.buttonStyle(Look(kind: .plain)).disabled(app.stage != .idle || !app.cloud)
            }
            .padding(.vertical, 12)
            Rectangle().fill(Palette.line).frame(height: 1)
        }
    }
}

struct EntryRow: View {
    @ObservedObject var app: AppDelegate
    let entry: Dictated

    var body: some View {
        VStack(spacing: 0) {
            HStack(alignment: .top, spacing: 6) {
                Text(entry.time, format: .dateTime.hour().minute())
                    .font(.system(size: 13)).foregroundStyle(Palette.muted)
                    .frame(width: 62, alignment: .leading)
                    .padding(.top, 8)
                VStack(alignment: .leading, spacing: 5) {
                    Text(entry.text).font(.system(size: 14)).textSelection(.enabled)
                    if !entry.issue.isEmpty { Text(entry.issue).font(.system(size: 13)).foregroundStyle(Palette.muted) }
                    if let edit = entry.suggestion {
                        HStack(alignment: .top) {
                            VStack(alignment: .leading, spacing: 3) {
                                Text("Suggested edit").font(.system(size: 13, weight: .semibold)).foregroundStyle(Palette.green)
                                Text(edit).font(.system(size: 14)).textSelection(.enabled)
                            }
                            Spacer()
                            IconButton(icon: "doc.on.doc", help: "Copy suggested edit", tint: Palette.green) { app.copy(edit) }
                        }
                        .padding(.top, 4)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.top, 7)
                IconButton(icon: "doc.on.doc", help: "Copy") { app.copy(entry.text) }
                Menu {
                    Button("Copy original") { app.copy(entry.original) }
                    if entry.audio != nil { Button("Retry with Azure") { app.retry(entry) }.disabled(app.stage != .idle || !app.cloud) }
                    Divider()
                    Button("Delete dictation", role: .destructive) { app.remove(entry) }
                } label: { Image(systemName: "ellipsis") }
                    .menuStyle(.borderlessButton)
                    .menuIndicator(.hidden)
                    .frame(width: 32, height: 32)
                    .accessibilityLabel("More actions")
            }
            .padding(.vertical, 8)
            Rectangle().fill(Palette.line).frame(height: 1)
        }
    }
}

// MARK: Dictionary

struct DictionaryPage: View {
    @ObservedObject var app: AppDelegate
    @State private var heard = ""
    @State private var written = ""

    private var phrase: String { heard.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var spelling: String { written.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("Dictionary").font(.system(size: 25, weight: .semibold))
            Text("Set how Diktant writes names, terms and phrases after transcription.")
                .font(.system(size: 14)).foregroundStyle(Palette.muted).padding(.top, 10)
            HStack(alignment: .bottom, spacing: 14) {
                field("What Diktant hears", $heard)
                field("How to write it", $written)
                Button(action: add) {
                    Label(app.settings.dictionary[phrase] == nil ? "Add" : "Update", systemImage: app.settings.dictionary[phrase] == nil ? "plus" : "checkmark")
                }
                .buttonStyle(Look(kind: .primary))
                .disabled(phrase.isEmpty || spelling.isEmpty || app.stage != .idle)
            }
            .padding(.top, 24)
            Rectangle().fill(Palette.line).frame(height: 1).padding(.top, 26)
            if app.settings.dictionary.isEmpty { empty } else { list }
        }
    }

    private func field(_ title: String, _ text: Binding<String>) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title).font(.system(size: 13, weight: .semibold))
            TextField("", text: text).modifier(Box()).onSubmit(add).accessibilityLabel(title)
        }
    }

    private func add() {
        guard !phrase.isEmpty, !spelling.isEmpty, app.stage == .idle else { return }
        var words = app.settings.dictionary
        words[phrase] = spelling
        app.set(\.dictionary, words)
        heard = ""
        written = ""
    }

    private var empty: some View {
        VStack(spacing: 6) {
            Image(systemName: "book").font(.system(size: 24)).foregroundStyle(Palette.green)
                .frame(width: 54, height: 54)
                .background(RoundedRectangle(cornerRadius: 17).fill(Palette.hero)).padding(.bottom, 8)
            Text("No custom phrases yet").font(.system(size: 15, weight: .semibold))
            Text("Try adding a name you often have to correct.").font(.system(size: 13)).foregroundStyle(Palette.muted)
        }
        .frame(maxWidth: .infinity)
        .padding(.top, 66)
    }

    private var list: some View {
        ScrollView {
            LazyVStack(spacing: 0) {
                ForEach(app.settings.dictionary.sorted { $0.key < $1.key }, id: \.key) { word in
                    HStack(spacing: 12) {
                        // Selecting a phrase puts it back in the fields for editing.
                        Button { heard = word.key; written = word.value } label: {
                            HStack(spacing: 12) {
                                Text(word.key).foregroundStyle(Palette.muted).frame(maxWidth: .infinity, alignment: .leading)
                                Image(systemName: "arrow.right").foregroundStyle(Palette.muted)
                                Text(word.value).frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .font(.system(size: 14))
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .help("Edit")
                        IconButton(icon: "trash", help: "Delete \(word.key)") {
                            var words = app.settings.dictionary
                            words[word.key] = nil
                            app.set(\.dictionary, words)
                        }
                        .disabled(app.stage != .idle)
                    }
                    .padding(.vertical, 10)
                    Rectangle().fill(Palette.line).frame(height: 1)
                }
            }
        }
    }
}
