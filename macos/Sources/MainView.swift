import AppKit
import SwiftUI

/// The Windows window (windows/src/pages.rs) with Mac window buttons.
struct MainView: View {
    static let size = NSSize(width: 988, height: 664)
    static let minimum = NSSize(width: 820, height: 556)
    @ObservedObject var app: AppDelegate

    var body: some View {
        GeometryReader { space in
            // Page, centered up to 930 wide with 40 margins.
            let free = space.size.width - 194
            let width = min(floor(free * 100 / 102), 930)
            HStack(spacing: 0) {
                rail
                Rectangle().fill(Color(hex: 0xe3ebe5)).frame(width: 1)
                page
                    .frame(width: max(width - 80, 0), height: max(space.size.height - 80, 0), alignment: .topLeading)
                    .padding(.top, 55)
                    .frame(width: max(free, 0), height: space.size.height, alignment: .top)
            }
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

    /// Starts a little lower than on Windows to clear the window buttons.
    private var rail: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 10) {
                Logo()
                Text("Diktant").type(22, bold: true)
            }
            .padding(EdgeInsets(top: 42, leading: 12, bottom: 27, trailing: 0))
            nav("Home", .home, .home)
            nav("Dictionary", .book, .dictionary).padding(.top, 5)
            Spacer(minLength: 0)
            nav("Settings", .gear, .settings)
            Rule().padding(.top, 13)
            HStack(spacing: 9) {
                Icon(privacy.1, 18).foregroundStyle(Palette.green)
                Text(privacy.0).type(13).foregroundStyle(Palette.muted)
            }
            .frame(height: 18)
            .padding(EdgeInsets(top: 14, leading: 14, bottom: 23, trailing: 0))
        }
        .frame(width: 166)
        .frame(width: 193)
        .background(Palette.rail)
    }

    private func nav(_ title: String, _ mark: Mark, _ tab: AppDelegate.Tab) -> some View {
        let on = app.tab == tab
        return Button { app.tab = tab } label: {
            HStack(spacing: 12) {
                Icon(mark, 19).foregroundStyle(Palette.ink)
                Text(title)
            }
        }
        .buttonStyle(Look(kind: .nav(on)))
        .accessibilityAddTraits(on ? .isSelected : [])
    }

    private var privacy: (String, Mark) {
        switch (app.settings.useAzure != false, app.settings.editor == "groq") {
        case (true, true): return ("Azure + Groq", .cloud)
        case (true, false): return ("Azure · Cloud", .cloud)
        case (false, true): return ("Groq · Cloud", .cloud)
        case (false, false): return ("On-device", .shield)
        }
    }
}

// MARK: Home

struct HomePage: View {
    @ObservedObject var app: AppDelegate
    @State private var clearing = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 10) {
                Text(greeting).line(25, bold: true)
                Spacer(minLength: 0)
                Text(app.statusText)
                    .type(13, bold: true)
                    .lineLimit(1)
                    .foregroundStyle(tone.1)
                    .padding(.horizontal, 12)
                    .frame(height: 28)
                    .background(Capsule().fill(tone.0))
            }
            banner.padding(.top, 24)
            if !app.canInsert { access.padding(.top, 14) }
            HStack {
                Text("Recent dictations").type(17, bold: true)
                Spacer()
                if !app.history.isEmpty { Button("Clear all") { clearing = true }.buttonStyle(Look(kind: .quiet)) }
            }
            .frame(height: 32)
            .padding(.top, app.canInsert ? 27 : 18)
            Rule().padding(.top, 9)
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
        if app.stage == .recording || (app.stage == .idle && !app.usable && app.download == nil) { return (Color(hex: 0xfbece7), Color(hex: 0x963d2a)) }
        if app.stage == .idle && app.usable { return (Color(hex: 0xe3f3e8), Palette.green) }
        return (Color(hex: 0xeef2ef), Color(hex: 0x536961))
    }

    private var banner: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("Dictate anywhere").font(.custom("Georgia", fixedSize: 32)).foregroundStyle(Color(hex: 0x143b2e)).frame(height: 37)
            hint.frame(height: 25).padding(.top, 10)
            HStack(spacing: 7) { actions }.frame(height: 39).padding(.top, 22)
        }
        .padding(.leading, 29)
        .frame(maxWidth: .infinity, minHeight: 195, maxHeight: 195, alignment: .leading)
        .background { Landscape() }
    }

    private var hint: some View {
        HStack(spacing: 5) {
            if app.settings.shortcut != "Off" {
                Text("Hold or press").type(14)
                ForEach(Array(HotKeys.caps(app.settings.shortcut).enumerated()), id: \.offset) { i, key in
                    if i > 0 { Text("+").type(13).foregroundStyle(Palette.muted) }
                    cap(key)
                }
                Text("to speak").type(14)
            } else if app.settings.bar { Text("Click the floating bar to speak.").type(14) }
            else { Text("Set a shortcut in Settings to dictate anywhere.").type(14) }
        }
    }

    private func cap(_ key: String) -> some View {
        Text(key)
            .type(13, bold: true)
            .padding(.horizontal, 7)
            .frame(height: 23)
            .background(RoundedRectangle(cornerRadius: 4).fill(Color(hex: 0xf8fcf6)).padding(1))
            .background(RoundedRectangle(cornerRadius: 5).fill(Color(hex: 0xc5d5c9)))
            .padding(.bottom, 2)
            .background(RoundedRectangle(cornerRadius: 5).fill(Color(hex: 0xbdcec1)))
    }

    @ViewBuilder private var actions: some View {
        switch app.stage {
        case .starting, .recording:
            Button { app.stop() } label: { Tag("Stop dictation", .stop, 18) }.buttonStyle(Look(kind: .stop))
            Button("Cancel") { app.cancel() }.buttonStyle(Look(kind: .plain))
        case .processing:
            Button {} label: { Tag("Finishing…", .mic, 18) }.buttonStyle(Look(kind: .primary)).disabled(true)
            Button("Cancel") { app.cancel() }.buttonStyle(Look(kind: .plain))
        case .idle:
            if app.usable {
                Button { app.toggle() } label: { Tag("Start dictation", .mic, 18) }.buttonStyle(Look(kind: .primary))
            } else if app.download != nil {
                Button {} label: { Tag("Loading…", .mic, 18) }.buttonStyle(Look(kind: .primary)).disabled(true)
                Button("Cancel") { app.cancelDownload() }.buttonStyle(Look(kind: .plain))
            } else {
                if app.needsSetup {
                    Button { app.tab = .settings } label: { Tag("Set up recognition", .gear, 18) }.buttonStyle(Look(kind: .primary))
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
        default: Button {} label: { Tag("Loading…", .mic, 18) }.buttonStyle(Look(kind: kind)).disabled(true)
        }
    }

    /// Diktant can record without this permission, but it can't paste.
    private var access: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Allow Diktant to insert text").type(15, bold: true)
                Text("Turn on Diktant in Privacy & Security → Accessibility. Until then, copy dictations from here.")
                    .type(13).foregroundStyle(Palette.muted).lineLimit(2)
            }
            Spacer(minLength: 0)
            Button("Allow") { app.openAccessibility() }.buttonStyle(Look(kind: .primary, height: 36))
        }
        .padding(.horizontal, 16)
        .frame(height: 68)
        .background(RoundedRectangle(cornerRadius: 13).fill(Palette.rail))
    }

    private var empty: some View {
        let message = VStack(spacing: 5) {
            Text("No dictations yet").line(16, bold: true)
            Text("Your transcripts stay here until you quit Diktant.").line(14).foregroundStyle(Palette.muted)
        }
        // A small window has no room for the picture.
        return ViewThatFits(in: .vertical) {
            VStack(spacing: 9) { EmptyArt(); message }
            message
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var list: some View {
        ScrollView {
            // Not lazy: with rows of varying height, SwiftUI could re-estimate a lazy list forever
            // and hang the app. The history has at most 40 rows.
            VStack(alignment: .leading, spacing: 0) {
                if let failed = app.failed { failedRow(failed) }
                ForEach(app.history) { entry in EntryRow(app: app, entry: entry) }
            }
        }
        .frame(maxHeight: .infinity)
    }

    private func failedRow(_ failed: FailedAudio) -> some View {
        VStack(spacing: 0) {
            HStack(spacing: 6) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(app.retrying ? "Retrying Azure…" : "\(failed.reason) · \(failed.length)").type(15, bold: true).foregroundStyle(Palette.error)
                    Text(app.cloud ? "Only the latest failed recording is kept until you quit." : "Set up Azure in Settings to retry this recording.")
                        .type(13).foregroundStyle(Palette.muted)
                }
                Spacer(minLength: 14)
                Button("Discard") { app.discardFailed() }.buttonStyle(Look(kind: .quiet)).disabled(app.stage != .idle)
                Button("Retry") { app.retry() }.buttonStyle(Look(kind: .plain)).disabled(app.stage != .idle || !app.cloud)
            }
            .padding(.vertical, 12)
            Rule()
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
                    .type(13).lineLimit(1).foregroundStyle(Palette.muted)
                    .frame(width: 55, height: 32, alignment: .leading)
                VStack(alignment: .leading, spacing: 5) {
                    Text(entry.text).type(15).textSelection(.enabled)
                    if !entry.issue.isEmpty { Text(entry.issue).type(13).foregroundStyle(Palette.muted) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(EdgeInsets(top: 7, leading: 0, bottom: 5, trailing: 0))
                IconButton(mark: .copy, help: "Copy") { app.copy(entry.text) }
                more
            }
            .padding(.top, 12)
            if let edit = entry.suggestion {
                HStack(alignment: .top, spacing: 6) {
                    VStack(alignment: .leading, spacing: 3) {
                        Text("Suggested edit").type(13, bold: true).foregroundStyle(Palette.green)
                        Text(edit).type(15).textSelection(.enabled)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    IconButton(mark: .copy, help: "Copy suggested edit", tint: Palette.green) { app.copy(edit) }.padding(.top, 14)
                }
                .padding(EdgeInsets(top: 6, leading: 61, bottom: 0, trailing: 38))
            }
            Rule().padding(.top, 12)
        }
    }

    private var more: some View {
        IconButton(mark: .dots, help: "More actions", size: 18) {
            let menu = ActionMenu()
            menu.add("Copy original") { app.copy(entry.original) }
            if entry.audio != nil {
                menu.add("Play recording") { app.play(entry.id) }
                menu.add("Save recording…") { app.saveRecording(entry.id) }
                if entry.retryAzure, app.stage == .idle, app.cloud { menu.add("Retry with Azure") { app.retry(entry) } }
            }
            menu.addItem(.separator())
            menu.add("Delete dictation") { app.remove(entry) }
            menu.popUp(positioning: nil, at: NSEvent.mouseLocation, in: nil)
        }
    }
}

/// A menu whose items run closures.
final class ActionMenu: NSMenu {
    private var actions: [() -> Void] = []
    func add(_ title: String, _ action: @escaping () -> Void) {
        let item = NSMenuItem(title: title, action: #selector(run(_:)), keyEquivalent: "")
        item.target = self
        item.tag = actions.count
        actions.append(action)
        addItem(item)
    }
    @objc private func run(_ item: NSMenuItem) { actions[item.tag]() }
}

// MARK: Dictionary

struct DictionaryPage: View {
    @ObservedObject var app: AppDelegate
    @State private var heard = ""
    @State private var written = ""

    private var phrase: String { heard.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var spelling: String { written.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        let update = app.settings.dictionary[phrase] != nil
        VStack(alignment: .leading, spacing: 0) {
            Text("Dictionary").line(26, bold: true)
            Text("Set how Diktant writes names, terms and phrases after transcription.")
                .line(14).foregroundStyle(Palette.muted).padding(.top, 14)
            HStack(alignment: .bottom, spacing: 0) {
                field("What Diktant hears", "git hub", $heard)
                Color.clear.frame(width: 40, height: 1)
                field("How to write it", "GitHub", $written)
                Button(action: add) { Tag(update ? "Update" : "Add", update ? .check : .plus, 18).frame(width: 72) }
                    .buttonStyle(Look(kind: .primary))
                    .disabled(phrase.isEmpty || spelling.isEmpty || app.stage != .idle)
                    .padding(.leading, 12)
            }
            .padding(.top, 24)
            Rule().padding(.top, 28)
            if app.settings.dictionary.isEmpty { empty } else { list }
        }
    }

    private func field(_ title: String, _ hint: String, _ text: Binding<String>) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title).line(14, bold: true)
            Field(name: title, hint: hint, text: text, submit: add).disabled(app.stage != .idle)
        }
        .frame(maxWidth: .infinity)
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
        VStack(spacing: 0) {
            Icon(.book, 26).foregroundStyle(Palette.green)
                .frame(width: 54, height: 54)
                .background(RoundedRectangle(cornerRadius: 17).fill(Palette.hero))
            Text("No custom phrases yet").line(16, bold: true).padding(.top, 14)
            Text("Try adding a name you often have to correct.").line(14).foregroundStyle(Palette.muted).padding(.top, 5)
        }
        .frame(maxWidth: .infinity)
        .padding(.top, 66)
    }

    private var list: some View {
        ScrollView {
            LazyVStack(spacing: 0) {
                ForEach(app.settings.dictionary.sorted { $0.key < $1.key }, id: \.key) { word in
                    HStack(spacing: 0) {
                        // Selecting a phrase puts it back in the fields for editing.
                        Button { heard = word.key; written = word.value } label: {
                            HStack(spacing: 12) {
                                Text(word.key).foregroundStyle(Palette.muted).frame(maxWidth: .infinity, alignment: .leading)
                                Icon(.arrow, 16).foregroundStyle(Palette.muted)
                                Text(word.value).foregroundStyle(Palette.ink).frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .type(15)
                            .multilineTextAlignment(.leading)
                            .frame(minHeight: 32)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .help("Edit")
                        .padding(.trailing, 88)
                        IconButton(mark: .trash, help: "Delete \(word.key)", kind: .remove) {
                            var words = app.settings.dictionary
                            words[word.key] = nil
                            app.set(\.dictionary, words)
                        }
                        .disabled(app.stage != .idle)
                    }
                    .padding(.vertical, 12)
                    Rule()
                }
            }
        }
    }
}
