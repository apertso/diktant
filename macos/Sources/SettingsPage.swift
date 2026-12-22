import SwiftUI

struct SettingsPage: View {
    @ObservedObject var app: AppDelegate
    @State private var resource = ""
    @State private var azureKey = ""
    @State private var groqKey = ""
    @State private var azureError = ""
    @State private var groqError = ""
    @State private var inputs: [AudioInput] = []
    @State private var removing: Provider?

    enum Provider { case azure, groq }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text("Settings").line(26, bold: true)
            // Tightens the gaps and scrolls only when the page doesn't fit.
            ViewThatFits(in: .vertical) {
                preferences(Gaps()).padding(.top, 20)
                ScrollView { preferences(Gaps(section: 12, field: 34, item: 6, row: 38)).padding(.trailing, 14) }.padding(.top, 8)
            }
        }
        .onAppear {
            resource = app.settings.azureResource ?? ""
            inputs = AudioInput.all()
        }
        // A sync may bring in another resource.
        .onChange(of: app.settings.azureResource) { _, name in resource = name ?? "" }
        .confirmationDialog(removing == .azure ? "Remove the Azure key?" : "Remove the Groq key?",
                            isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } })) {
            Button("Remove key", role: .destructive) {
                if removing == .azure { azureError = app.removeAzure() ?? "" } else { groqError = app.removeGroq() ?? "" }
                removing = nil
            }
        } message: { Text("If sync is on, the key is also removed from your other devices.") }
    }

    private struct Gaps {
        var section: CGFloat = 22
        var field: CGFloat = 38
        var item: CGFloat = 8
        var row: CGFloat = 46
    }

    private func preferences(_ g: Gaps) -> some View {
        VStack(alignment: .leading, spacing: g.section) {
            Columns {
                input(g).disabled(app.stage != .idle)
                Rule(vertical: true)
                speech(g).disabled(app.stage != .idle)
            }
            syncRow(g)
            updatesRow
        }
    }

    /// The left column takes 46% of the width, with a line in the middle of the gutter.
    private struct Columns: Layout {
        private func widths(_ total: CGFloat) -> (left: CGFloat, gutter: CGFloat, right: CGFloat) {
            let gutter: CGFloat = total < 600 ? 32 : 48
            let left = max(floor((total - gutter) * 0.46), 0)
            return (left, gutter, max(total - gutter - left, 0))
        }
        func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
            let total = proposal.width ?? 700
            let w = widths(total)
            return CGSize(width: total, height: max(subviews[0].sizeThatFits(.init(width: w.left, height: nil)).height,
                                                    subviews[2].sizeThatFits(.init(width: w.right, height: nil)).height))
        }
        func placeSubviews(in b: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
            let w = widths(b.width)
            subviews[0].place(at: b.origin, proposal: .init(width: w.left, height: nil))
            subviews[1].place(at: CGPoint(x: b.minX + w.left + w.gutter / 2, y: b.minY + 4), proposal: .init(width: 1, height: max(b.height - 4, 0)))
            subviews[2].place(at: CGPoint(x: b.maxX - w.right, y: b.minY), proposal: .init(width: w.right, height: nil))
        }
    }

    private func title(_ text: String, _ mark: Mark) -> some View {
        HStack(spacing: 7) {
            Icon(mark, 18).foregroundStyle(Palette.green)
            Text(text).type(15, bold: true).lineLimit(1).minimumScaleFactor(0.85)
        }
        .frame(height: 26)
    }

    private func note(_ text: String, _ color: Color = Palette.muted) -> some View {
        Text(text).type(13).foregroundStyle(color).fixedSize(horizontal: false, vertical: true)
    }

    // MARK: Input and Mac preferences

    private func input(_ g: Gaps) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            title("Keyboard shortcut", .keyboard)
            Combo(name: "Keyboard shortcut", options: (HotKeys.options.map { $0.0 } + ["Off"]).map { ($0, HotKeys.caps($0).joined(separator: " + ")) },
                  value: Binding(get: { app.settings.shortcut }, set: { app.chooseShortcut($0) }), height: g.field)
                .padding(.top, g.item - 4)
            if !app.shortcutIssue.isEmpty { note(app.shortcutIssue, Palette.error).padding(.top, 4) }
            else if app.settings.shortcut != "Off" { note("Hold to talk or tap to start and stop.").padding(.top, 4) }

            title("Microphone", .mic).padding(.top, g.section)
            Combo(name: "Microphone", options: microphones, value: Binding(get: { app.settings.microphone }, set: { uid in
                app.chooseMicrophone(inputs.first { $0.uid == uid })
            }), height: g.field)
                .padding(.top, g.item - 4)
            if missing { note("Diktant uses the system default until it is connected.").padding(.top, 4) }

            Rule().padding(EdgeInsets(top: g.section, leading: 0, bottom: g.item, trailing: 0))
            toggle("Show floating bar", g, Binding(get: { app.settings.bar }, set: { app.set(\.bar, $0) }))
            toggle("Dictation sounds", g, Binding(get: { app.settings.sounds != false }, set: app.setSounds))
            toggle("Open at login", g, Binding(get: { app.opensAtLogin }, set: { app.openAtLogin($0) }))
            toggle("Automatic update checks", g, Binding(get: { app.settings.checkUpdates }, set: { app.set(\.checkUpdates, $0) }))
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    private var missing: Bool { app.settings.microphone.map { saved in !inputs.contains { $0.uid == saved } } ?? false }

    private var microphones: [(String?, String)] {
        var list: [(String?, String)] = [(nil, "System default")] + inputs.map { ($0.uid, $0.name) }
        if missing { list.append((app.settings.microphone, "\(app.settings.microphoneName ?? "Saved microphone") (not connected)")) }
        return list
    }

    private func toggle(_ title: String, _ g: Gaps, _ value: Binding<Bool>) -> some View {
        HStack {
            Text(title).type(14)
            Spacer()
            Toggle(title, isOn: value).toggleStyle(Switch())
        }
        .frame(height: g.row)
    }

    // MARK: Speech and editing

    private func speech(_ g: Gaps) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 0) {
                title("Speech recognition", .wave)
                Spacer(minLength: 0)
                if app.settings.useAzure != false { getKey("https://ai.azure.com/") }
            }
            Combo(name: "Speech recognition", options: [(0, "Azure MAI 2.5 Clean (cloud)"), (1, "GigaAM v4 (on device)"), (2, "Cohere Nano (on device)")],
                  value: Binding(get: { app.speechChoice }, set: { app.chooseSpeech($0) }), height: g.field)
                .disabled(app.download != nil)
                .padding(.top, g.item - 4)
            if app.settings.useAzure != false {
                Field(name: "Azure resource name or project URL", hint: "Resource name or project URL", text: $resource, height: g.field).padding(.top, g.item)
                keyRow("Azure API key", "Paste Azure API key", $azureKey, g, saved: app.azureSaved, remove: { removing = .azure }) {
                    azureError = app.saveAzure(resource, azureKey) ?? ""
                    if azureError.isEmpty { azureKey = "" }
                }
                if !azureError.isEmpty { note(azureError, Palette.error).padding(.top, 4) }
                note("Microsoft receives audio. Fees may apply.").padding(.top, 4)
            } else {
                note(app.speechChoice == 2 ? "Automatically detects 14 languages on this Mac." : "Runs on this Mac, in Russian and English.").padding(.top, 4)
            }
            offline

            HStack(spacing: 0) {
                title("Text cleanup", .pen)
                Spacer(minLength: 0)
                if app.settings.editor == "groq" { getKey("https://console.groq.com/keys") }
            }
            .padding(.top, g.section)
            Combo(name: "Text cleanup", options: [("raw", "Raw dictation"), ("ollama", "Ollama (local)"), ("groq", "Groq (cloud)")],
                  value: Binding(get: { app.settings.editor }, set: { app.set(\.editor, $0) }), height: g.field)
                .padding(.top, g.item - 4)
            switch app.settings.editor {
            case "groq":
                keyRow("Groq API key", "Paste Groq API key", $groqKey, g, saved: app.groqSaved, remove: { removing = .groq }) {
                    groqError = app.saveGroq(groqKey) ?? ""
                    if groqError.isEmpty { groqKey = "" }
                }
                if !groqError.isEmpty { note(groqError, Palette.error).padding(.top, 4) }
                note(app.groqReady ? "Groq receives text. Fees may apply." : "Groq needs a key to edit text. Fees may apply.").padding(.top, 4)
            case "ollama": note("Gemma 4 edits text on this Mac. This can take a few seconds.").padding(.top, 4)
            default: note("Insert the transcript without editing.").padding(.top, 4)
            }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    /// The local model is optional with Azure. It takes over when Azure is unavailable.
    @ViewBuilder private var offline: some View {
        if app.download != nil {
            HStack {
                note("Preparing the offline model…")
                Spacer()
                Button("Cancel") { app.cancelDownload() }.buttonStyle(Look(kind: .quiet))
            }
        } else if case .missing(let bytes) = app.model {
            HStack {
                note(app.settings.useAzure != false ? "Optional offline model for when Azure is unavailable." : "\(app.offlineName) needs a one-time download.")
                Spacer()
                Button("Download \(mb(bytes))") { app.prepare() }.buttonStyle(Look(kind: .plain))
            }
        }
    }

    private func getKey(_ address: String) -> some View {
        Button { if let url = URL(string: address) { NSWorkspace.shared.open(url) } } label: { Tag("Get key", .external, 15, tint: Palette.green) }
            .buttonStyle(Look(kind: .plain, height: 26))
    }

    /// Save stays in the same place after saving, clear of the delete button.
    private func keyRow(_ name: String, _ hint: String, _ text: Binding<String>, _ g: Gaps, saved: Bool,
                        remove: @escaping () -> Void, save: @escaping () -> Void) -> some View {
        HStack(spacing: 6) {
            Field(name: name, hint: saved ? "Saved in Keychain" : hint, text: text, secret: true, height: g.field, submit: save)
            if saved { IconButton(mark: .trash, help: "Remove key", kind: .remove, height: g.field, action: remove) }
            Button("Save", action: save).buttonStyle(Look(kind: .primary, height: g.field))
                .disabled(text.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
        .padding(.top, g.item)
    }

    // MARK: Sync and updates

    private func syncRow(_ g: Gaps) -> some View {
        let state = app.syncState
        return HStack(spacing: 4) {
            HStack(alignment: .top, spacing: 11) {
                Icon(.shield, 21).foregroundStyle(Palette.green)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Google Drive sync").line(15, bold: true)
                    if !state.text.isEmpty { note(state.text) }
                }
            }
            Spacer(minLength: 12)
            if let exit = state.exit { Button(exit) { app.syncLeave() }.buttonStyle(Look(kind: .quiet, height: 36)).disabled(!state.exitEnabled) }
            if let primary = state.primary { Button(primary) { app.syncAction() }.buttonStyle(Look(kind: .primary, height: 36)).disabled(!state.primaryEnabled) }
        }
        .padding(.horizontal, 16)
        .padding(.vertical, min(g.section - 2, 16))
        .background(RoundedRectangle(cornerRadius: 13).fill(Palette.rail))
    }

    private var updatesRow: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 4) {
                Text("Diktant \(coreVersion().version) · Build \(coreVersion().build)").type(13).foregroundStyle(Palette.muted).fixedSize().padding(.trailing, 10)
                if app.update != nil {
                    Button("Install update") { app.installUpdate() }.buttonStyle(Look(kind: .primary, height: 34)).disabled(app.updating || app.stage != .idle)
                    if !app.updating { Button("Later") { app.skipUpdate() }.buttonStyle(Look(kind: .quiet, height: 34)) }
                } else {
                    Button { app.checkUpdate(manual: true) } label: { Tag("Check for updates", .sync, 16, tint: Palette.green) }
                        .buttonStyle(Look(kind: .plain, height: 34))
                }
                Spacer()
                Button { NSApp.terminate(nil) } label: { Tag("Quit Diktant", .power, 16) }.buttonStyle(Look(kind: .quiet, height: 34))
            }
            if !app.updateNote.isEmpty { note(app.updateNote) }
        }
    }
}
