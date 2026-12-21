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
        VStack(alignment: .leading, spacing: 18) {
            Text("Settings").font(.system(size: 25, weight: .semibold))
            ScrollView {
                VStack(alignment: .leading, spacing: 22) {
                    HStack(alignment: .top, spacing: 0) {
                        input.frame(maxWidth: .infinity, alignment: .topLeading)
                        Rectangle().fill(Palette.line).frame(width: 1).padding(.horizontal, 24)
                        speech.frame(maxWidth: .infinity, alignment: .topLeading)
                    }
                    .fixedSize(horizontal: false, vertical: true)
                    .disabled(app.stage != .idle)
                    syncRow
                    updatesRow
                }
                .padding(.trailing, 4)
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

    private func title(_ text: String, _ icon: String) -> some View {
        Label { Text(text).font(.system(size: 14, weight: .semibold)) } icon: { Image(systemName: icon).foregroundStyle(Palette.green) }
            .frame(height: 26)
    }

    private func note(_ text: String, _ color: Color = Palette.muted) -> some View {
        Text(text).font(.system(size: 13)).foregroundStyle(color).fixedSize(horizontal: false, vertical: true)
    }

    // MARK: Input and Mac preferences

    private var input: some View {
        VStack(alignment: .leading, spacing: 8) {
            title("Keyboard shortcut", "keyboard")
            Picker("Keyboard shortcut", selection: Binding(get: { app.settings.shortcut }, set: { app.chooseShortcut($0) })) {
                ForEach(HotKeys.options.map { $0.0 } + ["Off"], id: \.self) { Text($0).tag($0) }
            }
            .labelsHidden()
            if !app.shortcutIssue.isEmpty { note(app.shortcutIssue, Palette.error) }
            else if app.settings.shortcut != "Off" { note("Hold to talk or tap to start and stop.") }

            title("Microphone", "mic").padding(.top, 12)
            Picker("Microphone", selection: Binding(get: { app.settings.microphone }, set: { uid in
                app.chooseMicrophone(inputs.first { $0.uid == uid })
            })) {
                Text("System default").tag(String?.none)
                ForEach(inputs, id: \.uid) { Text($0.name).tag(Optional($0.uid)) }
                if let saved = app.settings.microphone, !inputs.contains(where: { $0.uid == saved }) {
                    Text("\(app.settings.microphoneName ?? "Saved microphone") (not connected)").tag(Optional(saved))
                }
            }
            .labelsHidden()
            if let saved = app.settings.microphone, !inputs.contains(where: { $0.uid == saved }) {
                note("Diktant uses the system default until it is connected.")
            }

            Rectangle().fill(Palette.line).frame(height: 1).padding(.top, 12)
            toggle("Show floating bar", Binding(get: { app.settings.bar }, set: { app.set(\.bar, $0) }))
            toggle("Open at login", Binding(get: { app.opensAtLogin }, set: { app.openAtLogin($0) }))
            toggle("Automatic update checks", Binding(get: { app.settings.checkUpdates }, set: { app.set(\.checkUpdates, $0) }))
        }
    }

    private func toggle(_ title: String, _ value: Binding<Bool>) -> some View {
        HStack {
            Text(title).font(.system(size: 14))
            Spacer()
            Toggle(title, isOn: value).toggleStyle(.switch).labelsHidden()
        }
        .frame(height: 34)
    }

    // MARK: Speech and editing

    private var speech: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                title("Speech recognition", "waveform")
                Spacer()
                if app.settings.useAzure != false { getKey("https://ai.azure.com/") }
            }
            Picker("Speech recognition", selection: Binding(get: { app.speechChoice }, set: { app.chooseSpeech($0) })) {
                Text("Azure MAI 2.5 Clean (cloud)").tag(0)
                Text("GigaAM v4 (on device)").tag(1)
                Text("Cohere Nano (on device)").tag(2)
            }
            .labelsHidden()
            .disabled(app.download != nil || app.stage != .idle)
            if app.speechChoice == 2 { note("Automatically detects 14 languages on this Mac.") }
            if app.settings.useAzure != false {
                TextField("Resource name or Foundry project URL", text: $resource).modifier(Box())
                keyRow("Azure API key", $azureKey, saved: app.azureSaved, remove: { removing = .azure }) {
                    azureError = app.saveAzure(resource, azureKey) ?? ""
                    if azureError.isEmpty { azureKey = "" }
                }
                if !azureError.isEmpty { note(azureError, Palette.error) }
                note("Microsoft receives audio. Fees may apply.")
            } else if app.speechChoice == 1 { note("Runs on this Mac, in Russian and English.") }
            offline

            HStack {
                title("Text cleanup", "pencil")
                Spacer()
                if app.settings.editor == "groq" { getKey("https://console.groq.com/keys") }
            }
            .padding(.top, 12)
            Picker("Text cleanup", selection: Binding(get: { app.settings.editor }, set: { app.set(\.editor, $0) })) {
                Text("Raw dictation").tag("raw")
                Text("Ollama (local)").tag("ollama")
                Text("Groq (cloud)").tag("groq")
            }
            .labelsHidden()
            switch app.settings.editor {
            case "groq":
                keyRow("Groq API key", $groqKey, saved: app.groqSaved, remove: { removing = .groq }) {
                    groqError = app.saveGroq(groqKey) ?? ""
                    if groqError.isEmpty { groqKey = "" }
                }
                if !groqError.isEmpty { note(groqError, Palette.error) }
                note(app.groqReady ? "Groq receives text. Fees may apply." : "Groq needs a key to edit text. Fees may apply.")
            case "ollama": note("Gemma 4 edits text on this Mac. This can take a few seconds.")
            default: note("Insert the transcript without editing.")
            }
        }
    }

    /// The local model is optional with Azure. It takes over when Azure is unavailable.
    @ViewBuilder private var offline: some View {
        if app.download != nil {
            HStack {
                note("Preparing the offline model…")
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
        Button { if let url = URL(string: address) { NSWorkspace.shared.open(url) } } label: { Label("Get key", systemImage: "arrow.up.right.square") }
            .buttonStyle(Look(kind: .quiet))
    }

    private func keyRow(_ name: String, _ text: Binding<String>, saved: Bool, remove: @escaping () -> Void, save: @escaping () -> Void) -> some View {
        HStack(spacing: 6) {
            SecureField(saved ? "Saved in Keychain" : name, text: text).modifier(Box()).onSubmit(save).accessibilityLabel(name)
            if saved { IconButton(icon: "trash", help: "Remove key", action: remove) }
            Button("Save", action: save).buttonStyle(Look(kind: .primary))
                .disabled(text.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
    }

    // MARK: Sync and updates

    private var syncRow: some View {
        let state = app.syncState
        return HStack(spacing: 12) {
            Image(systemName: "checkmark.shield").font(.system(size: 18)).foregroundStyle(Palette.green)
            VStack(alignment: .leading, spacing: 2) {
                Text("Google Drive sync").font(.system(size: 14, weight: .semibold))
                if !state.text.isEmpty { note(state.text) }
            }
            Spacer()
            if let exit = state.exit { Button(exit) { app.syncLeave() }.buttonStyle(Look(kind: .quiet)).disabled(!state.exitEnabled) }
            if let primary = state.primary { Button(primary) { app.syncAction() }.buttonStyle(Look(kind: .primary)).disabled(!state.primaryEnabled) }
        }
        .padding(16)
        .background(RoundedRectangle(cornerRadius: 13).fill(Palette.rail))
    }

    private var updatesRow: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 10) {
                note("Diktant \(coreVersion().version) · Build \(coreVersion().build)").fixedSize()
                if app.update != nil {
                    Button("Install update") { app.installUpdate() }.buttonStyle(Look(kind: .primary)).disabled(app.updating || app.stage != .idle)
                    if !app.updating { Button("Later") { app.skipUpdate() }.buttonStyle(Look(kind: .quiet)) }
                } else {
                    Button { app.checkUpdate(manual: true) } label: { Label("Check for updates", systemImage: "arrow.triangle.2.circlepath") }
                        .buttonStyle(Look(kind: .plain))
                }
                Spacer()
                Button { NSApp.terminate(nil) } label: { Label("Quit Diktant", systemImage: "power") }.buttonStyle(Look(kind: .quiet))
            }
            if !app.updateNote.isEmpty { note(app.updateNote) }
        }
    }
}
