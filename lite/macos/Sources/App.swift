import AppKit
import ApplicationServices

/// Menu bar app. The take pipeline matches Windows: capture → shared core
/// segmentation and GigaAM → optional editing → dictionary → paste into the
/// field that was focused when recording started.
final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
    enum Stage { case loading, noModel, idle, recording, processing }

    private var settings = Settings.load()
    private let status = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
    private let keys = HotKeys()
    private let mic = Microphone()
    private let work = DispatchQueue(label: "diktant.work")
    private var engine: Engine?
    private var dictation: Dictation?
    private var stage = Stage.loading { didSet { refresh() } }
    private var target: NSRunningApplication?
    private var started = Date()
    private var pressedAt = Date()
    private var download: CancelToken?
    private var update: UpdateInfo?
    private var message = "Loading speech model…"
    private var history: [(time: Date, text: String, original: String)] = []
    private var bar: NSPanel?
    private var barLabel = NSTextField(labelWithString: "")
    private var window: NSWindow?
    private var sync: SyncClient?

    func applicationDidFinishLaunching(_ note: Notification) {
        try? FileManager.default.createDirectory(at: Paths.models, withIntermediateDirectories: true)
        status.button?.image = NSImage(systemSymbolName: "mic", accessibilityDescription: "Diktant Lite")
        keys.pressed = { [weak self] in self?.hotKeyDown() }
        keys.released = { [weak self] in self?.hotKeyUp() }
        keys.cancel = { [weak self] in self?.cancel() }
        if !keys.choose(settings.shortcut) { message = "\(settings.shortcut) is in use · choose another shortcut" }
        if let saved = Keychain.read("sync"), let c = try? SyncClient.restore(state: saved) { sync = c }
        loadModel()
        if settings.checkUpdates { checkUpdate(manual: false) }
        Timer.scheduledTimer(withTimeInterval: 6 * 3600, repeats: true) { [weak self] _ in
            if self?.settings.checkUpdates == true { self?.checkUpdate(manual: false) }
        }
    }

    // MARK: Model

    private var modelDir: String { Paths.models.path }

    private func loadModel() {
        stage = .loading
        let dir = modelDir
        work.async {
            let s = modelStatus(dir: dir)
            if !s.ready && s.missingBytes > 0 {
                // Reuse a verified Hugging Face cache copy if one exists; otherwise ask before downloading.
                let reusable = defaultModelCandidates()
                if reusable.isEmpty { return self.main { self.noModel(s.missingBytes) } }
            }
            self.prepare(silentIfMissing: true)
        }
    }

    private func noModel(_ bytes: UInt64) {
        message = "Download GigaAM once (\(mb(bytes))) for offline recognition and fallback."
        stage = .noModel
    }

    private func prepare(silentIfMissing: Bool = false) {
        let token = CancelToken()
        download = token
        let dir = modelDir
        main { self.stage = .loading }
        work.async {
            do {
                try prepareModels(dir: dir, candidates: defaultModelCandidates(), listener: Progress { done, total in
                    self.main { self.message = "Downloading speech model · \(mb(done)) of \(mb(total))"; self.refresh() }
                }, cancel: token)
                let e = try Engine(dir: dir)
                self.main {
                    self.engine = e
                    self.download = nil
                    self.message = "Ready · \(self.settings.shortcut) to dictate"
                    self.stage = .idle
                }
            } catch {
                self.main {
                    self.download = nil
                    let s = modelStatus(dir: dir)
                    self.message = "Speech model not ready · \(describe(error))"
                    self.stage = s.ready ? .loading : .noModel
                }
            }
        }
    }

    // MARK: Dictation

    private func hotKeyDown() {
        pressedAt = Date()
        switch stage {
        case .idle: start()
        case .recording: stop()
        default: break
        }
    }

    /// Hold longer than 360 ms for push-to-talk, as on Windows.
    private func hotKeyUp() {
        if stage == .recording, Date().timeIntervalSince(started) > 0.36, pressedAt.timeIntervalSince(started) < 0.05 { stop() }
    }

    private func start() {
        guard let engine else { return }
        Microphone.requestAccess { ok in
            guard ok else { return self.notice("Allow microphone access in System Settings → Privacy & Security") }
            self.target = NSWorkspace.shared.frontmostApplication
            let d = Dictation(engine: engine, listener: Preview { _ in })
            if self.settings.useAzure != false, let resource = self.settings.azureResource,
               let key = Keychain.read("azure") {
                d.useAzure(resource: resource, key: key)
            }
            self.dictation = d
            do {
                try self.mic.start { frame in
                    _ = d.add(pcm: frame)
                    if d.atLimit() { self.main { self.stop() } }
                }
            } catch { self.dictation = nil; return self.notice(describe(error)) }
            self.started = Date()
            self.keys.escapeActive(true)
            self.stage = .recording
            self.tick()
        }
    }

    private func tick() {
        guard stage == .recording else { return }
        let s = Int(Date().timeIntervalSince(started))
        barLabel.stringValue = String(format: "● %02d:%02d  · Esc to cancel", s / 60, s % 60)
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) { [weak self] in self?.tick() }
    }

    private func cancel() {
        guard stage == .recording, let d = dictation else { return }
        keys.escapeActive(false)
        mic.stop({ _ in }) { d.cancel() }
        dictation = nil
        notice("Cancelled")
    }

    private func stop() {
        guard stage == .recording, let d = dictation else { return }
        keys.escapeActive(false)
        stage = .processing
        let stopped = Date()
        let editor = settings.editor
        let dictionary = settings.dictionary
        let key = Keychain.groq()?.key ?? ""
        mic.stop({ frame in _ = d.add(pcm: frame) }) {
            self.work.async {
                do {
                    let t = try d.finish()
                    var text = t.text
                    var notes = [t.recognitionIssue]
                    if !text.isEmpty, editor != "raw" {
                        // Groq must answer within the one-second budget from Stop; otherwise keep the draft.
                        let budget = editor == "groq" ? max(0, 940 - Int(Date().timeIntervalSince(stopped) * 1000)) : 8000
                        if budget > 0 {
                            let r = editText(text: text, editor: editor, key: key, deadlineMs: UInt64(budget))
                            text = r.text
                            if !r.issue.isEmpty { notes.append("Kept draft · \(r.issue)") }
                        } else { notes.append("Kept draft · editor timed out") }
                    }
                    text = applyDictionary(text: text, dictionary: dictionary)
                    let original = t.text
                    let note = notes.filter { !$0.isEmpty }.joined(separator: " · ")
                    self.main {
                        self.dictation = nil
                        if text.isEmpty { return self.notice("No speech detected") }
                        self.history.insert((Date(), text, original), at: 0)
                        if self.history.count > 40 { self.history.removeLast() }
                        self.deliver(text, note: note)
                    }
                } catch {
                    self.main { self.dictation = nil; self.notice("Couldn’t transcribe · \(describe(error))") }
                }
            }
        }
    }

    /// Paste only into the app that was frontmost at Start. The clipboard is restored afterwards.
    private func deliver(_ text: String, note: String) {
        guard let target, NSWorkspace.shared.frontmostApplication?.processIdentifier == target.processIdentifier else {
            return notice("Not inserted · focus changed. Copy from the menu.")
        }
        guard AXIsProcessTrusted() else {
            AXIsProcessTrustedWithOptions([kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: true] as CFDictionary)
            return notice("Allow Diktant Lite in Accessibility to insert text. Copy from the menu.")
        }
        let board = NSPasteboard.general
        let saved = board.pasteboardItems?.map { item -> NSPasteboardItem in
            let copy = NSPasteboardItem()
            for t in item.types { if let d = item.data(forType: t) { copy.setData(d, forType: t) } }
            return copy
        } ?? []
        board.clearContents()
        board.setString(text, forType: .string)
        board.setString("", forType: NSPasteboard.PasteboardType("org.nspasteboard.TransientType"))
        let change = board.changeCount
        let src = CGEventSource(stateID: .combinedSessionState)
        for down in [true, false] {
            let e = CGEvent(keyboardEventSource: src, virtualKey: 9, keyDown: down)
            e?.flags = .maskCommand
            e?.post(tap: .cghidEventTap)
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) {
            if board.changeCount == change { board.clearContents(); if !saved.isEmpty { board.writeObjects(saved) } }
        }
        notice(note.isEmpty ? "Inserted" : note)
    }

    private func copy(_ text: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }

    private func notice(_ text: String) {
        message = text
        stage = engine == nil ? (modelStatus(dir: modelDir).ready ? .loading : .noModel) : .idle
        DispatchQueue.main.asyncAfter(deadline: .now() + 3) { [weak self] in
            guard let self, self.message == text, self.stage == .idle else { return }
            self.message = "Ready · \(self.settings.shortcut) to dictate"
            self.refresh()
        }
    }

    // MARK: Updates

    private func checkUpdate(manual: Bool) {
        work.async {
            do {
                let u = try checkForUpdate(platform: "macos")
                self.main {
                    if let u, manual || u.build > self.settings.skippedBuild { self.update = u; self.refresh() }
                    else if manual { self.message = "Diktant Lite is up to date"; self.refresh() }
                }
            } catch { if manual { self.main { self.message = describe(error); self.refresh() } } }
        }
    }

    /// The core verifies the signed metadata and the archive hash; codesign then
    /// checks the new app has the same Team ID before it replaces this one.
    private func installUpdate() {
        guard let u = update, stage == .idle || stage == .noModel else { return }
        let dir = Paths.caches.appendingPathComponent("update", isDirectory: true)
        try? FileManager.default.removeItem(at: dir)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let zip = dir.appendingPathComponent("DiktantLite.zip")
        message = "Downloading update…"
        refresh()
        work.async {
            do {
                try downloadUpdate(info: u, dest: zip.path, listener: Progress { d, t in
                    self.main { self.message = "Downloading update · \(d * 100 / max(t, 1))%"; self.refresh() }
                }, cancel: CancelToken())
                try run("/usr/bin/ditto", ["-x", "-k", zip.path, dir.path])
                let new = dir.appendingPathComponent("Diktant Lite.app")
                let current = Bundle.main.bundleURL
                guard let team = teamID(current), team == teamID(new) else { throw Failure("Update signature does not match") }
                try run("/usr/bin/codesign", ["--verify", "--deep", "--strict", new.path])
                let script = "while kill -0 \(ProcessInfo.processInfo.processIdentifier) 2>/dev/null; do sleep 0.2; done; " +
                    "rm -rf \"\(current.path).old\" && mv \"\(current.path)\" \"\(current.path).old\" && mv \"\(new.path)\" \"\(current.path)\" && rm -rf \"\(current.path).old\"; open \"\(current.path)\""
                let p = Process()
                p.executableURL = URL(fileURLWithPath: "/bin/sh")
                p.arguments = ["-c", script]
                try p.run()
                self.main { NSApp.terminate(nil) }
            } catch {
                self.main { self.message = "Update failed · \(describe(error)). This version keeps working."; self.refresh() }
            }
        }
    }

    // MARK: Menu

    private func refresh() {
        let symbol = stage == .recording ? "mic.fill" : stage == .processing ? "ellipsis.circle" : "mic"
        status.button?.image = NSImage(systemSymbolName: symbol, accessibilityDescription: "Diktant Lite")
        let menu = NSMenu()
        menu.addItem(disabled(message))
        menu.addItem(.separator())
        switch stage {
        case .idle: menu.addItem(item("Start dictation (\(settings.shortcut))") { $0.start() })
        case .recording:
            menu.addItem(item("Stop and insert") { $0.stop() })
            menu.addItem(item("Cancel") { $0.cancel() })
        case .noModel: menu.addItem(item("Download speech model") { $0.prepare() })
        case .loading:
            if let d = download { menu.addItem(item("Cancel download") { _ in d.cancel() }) }
        case .processing: break
        }
        if !history.isEmpty {
            let h = NSMenu()
            let f = DateFormatter()
            f.timeStyle = .short
            for entry in history.prefix(10) {
                let title = "\(f.string(from: entry.time)) · \(entry.text.prefix(60))"
                h.addItem(item(title) { $0.copy(entry.text) })
                if entry.original != entry.text {
                    h.addItem(item("    Original · \(entry.original.prefix(56))") { $0.copy(entry.original) })
                }
            }
            let parent = NSMenuItem(title: "Copy recent", action: nil, keyEquivalent: "")
            parent.submenu = h
            menu.addItem(parent)
        }
        if let u = update {
            menu.addItem(.separator())
            menu.addItem(item("Update to \(u.version)") { $0.installUpdate() })
            menu.addItem(item("Later") { me in me.settings.skippedBuild = u.build; me.settings.save(); me.update = nil; me.refresh() })
        }
        menu.addItem(.separator())
        menu.addItem(item("Settings…") { $0.showSettings() })
        menu.addItem(item("Check for updates") { $0.checkUpdate(manual: true) })
        menu.addItem(item("Quit Diktant Lite") { _ in NSApp.terminate(nil) })
        status.menu = menu
        updateBar()
    }

    private func updateBar() {
        let show = settings.bar && (stage == .recording || stage == .processing)
        if !show { bar?.orderOut(nil); return }
        if bar == nil {
            let p = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 260, height: 36), styleMask: [.nonactivatingPanel, .borderless], backing: .buffered, defer: false)
            p.level = .statusBar
            p.isOpaque = false
            p.backgroundColor = NSColor.black.withAlphaComponent(0.78)
            p.hasShadow = true
            p.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
            p.ignoresMouseEvents = true
            barLabel.textColor = .white
            barLabel.alignment = .center
            barLabel.frame = NSRect(x: 8, y: 9, width: 244, height: 18)
            p.contentView?.addSubview(barLabel)
            p.contentView?.wantsLayer = true
            p.contentView?.layer?.cornerRadius = 18
            bar = p
        }
        if stage == .processing { barLabel.stringValue = "Transcribing…" }
        if let screen = NSScreen.main, let p = bar {
            let f = screen.visibleFrame
            p.setFrameOrigin(NSPoint(x: f.midX - 130, y: f.minY + 28))
            p.orderFrontRegardless()
        }
    }

    private func disabled(_ title: String) -> NSMenuItem {
        let i = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        i.isEnabled = false
        return i
    }

    private var actions: [ObjectIdentifier: (AppDelegate) -> Void] = [:]
    private func item(_ title: String, _ action: @escaping (AppDelegate) -> Void) -> NSMenuItem {
        let i = NSMenuItem(title: title, action: #selector(menuAction(_:)), keyEquivalent: "")
        i.target = self
        actions[ObjectIdentifier(i)] = action
        return i
    }
    @objc private func menuAction(_ sender: NSMenuItem) { actions[ObjectIdentifier(sender)]?(self) }

    // MARK: Settings window

    private func showSettings() {
        window?.close()
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 500, height: 640), styleMask: [.titled, .closable], backing: .buffered, defer: false)
        w.title = "Diktant Lite"
        w.isReleasedWhenClosed = false
        w.delegate = self
        let stack = NSStackView()
        stack.orientation = .vertical
        stack.alignment = .leading
        stack.spacing = 8
        stack.edgeInsets = NSEdgeInsets(top: 18, left: 18, bottom: 18, right: 18)

        let shortcut = NSPopUpButton()
        shortcut.addItems(withTitles: HotKeys.options.map { $0.0 } + ["Off"])
        shortcut.selectItem(withTitle: settings.shortcut)
        shortcut.target = self
        shortcut.action = #selector(shortcutChanged(_:))
        stack.addArrangedSubview(row("Shortcut", shortcut))

        let speech = NSPopUpButton()
        speech.addItems(withTitles: ["Azure MAI 2.5 Clean (cloud)", "GigaAM v4 (on device)"])
        speech.selectItem(at: settings.useAzure == false ? 1 : 0)
        speech.target = self
        speech.action = #selector(speechChanged(_:))
        stack.addArrangedSubview(row("Recognition", speech))
        let help = NSTextField(wrappingLabelWithString: "Azure sends audio to Microsoft after Stop for multilingual recognition. Charges may apply. Without a key or connection, Diktant uses GigaAM on this Mac.")
        help.widthAnchor.constraint(equalToConstant: 452).isActive = true
        stack.addArrangedSubview(help)
        let resource = NSTextField(string: settings.azureResource ?? "")
        resource.placeholderString = "Resource name or Foundry project URL"
        resource.widthAnchor.constraint(equalToConstant: 330).isActive = true
        stack.addArrangedSubview(row("Azure resource", resource))
        let azureKey = NSSecureTextField()
        azureKey.placeholderString = Keychain.read("azure") == nil ? "Azure API key" : "Saved in Keychain"
        azureKey.widthAnchor.constraint(equalToConstant: 176).isActive = true
        let save = button("Save") { me in
            let name = azureResourceName(value: resource.stringValue)
            let value = azureKey.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !name.isEmpty, !value.isEmpty, value.utf8.allSatisfy({ (33...126).contains($0) }),
                  Keychain.write("azure", value) else {
                let alert = NSAlert()
                alert.messageText = "Couldn’t save Azure credentials"
                alert.informativeText = "Check your resource name, API key and Keychain access."
                alert.runModal()
                return
            }
            me.settings.azureResource = name
            me.settings.save()
            resource.stringValue = name
            azureKey.stringValue = ""
            azureKey.placeholderString = "Saved in Keychain"
        }
        let remove = button("Remove") { me in
            Keychain.delete("azure")
            resource.stringValue = ""
            azureKey.stringValue = ""
            azureKey.placeholderString = "Azure API key"
            me.settings.azureResource = nil
            speech.selectItem(at: 1)
            me.speechChanged(speech)
        }
        stack.addArrangedSubview(row("Azure key", NSStackView(views: [azureKey, save, remove])))

        let editor = NSPopUpButton()
        editor.addItems(withTitles: ["Raw transcript", "Local Ollama", "Groq"])
        editor.selectItem(at: ["raw", "ollama", "groq"].firstIndex(of: settings.editor) ?? 0)
        editor.target = self
        editor.action = #selector(editorChanged(_:))
        stack.addArrangedSubview(row("Editing", editor))

        let key = NSSecureTextField()
        key.placeholderString = Keychain.groq()?.saved == true ? "Saved in Keychain" : "Groq API key"
        key.target = self
        key.action = #selector(keyEntered(_:))
        key.widthAnchor.constraint(equalToConstant: 260).isActive = true
        stack.addArrangedSubview(row("Groq key", key))

        stack.addArrangedSubview(check("Show floating bar while dictating", settings.bar, #selector(barChanged(_:))))
        stack.addArrangedSubview(check("Check for updates automatically", settings.checkUpdates, #selector(updatesChanged(_:))))

        let dict = NSTextField()
        dict.placeholderString = "heard = written, one per line"
        dict.stringValue = settings.dictionary.sorted { $0.key < $1.key }.map { "\($0.key) = \($0.value)" }.joined(separator: "\n")
        dict.usesSingleLineMode = false
        dict.target = self
        dict.action = #selector(dictionaryChanged(_:))
        dict.widthAnchor.constraint(equalToConstant: 300).isActive = true
        dict.heightAnchor.constraint(equalToConstant: 70).isActive = true
        stack.addArrangedSubview(row("Dictionary", dict))

        stack.addArrangedSubview(NSTextField(labelWithString: "Key sync (optional, end-to-end encrypted)"))
        stack.addArrangedSubview(NSTextField(wrappingLabelWithString: syncSummary()))
        let syncRow = NSStackView()
        if sync?.paired() == true {
            syncRow.addArrangedSubview(button("Invite device") { $0.syncInvite() })
            syncRow.addArrangedSubview(button("Sync now") { $0.syncNow() })
            syncRow.addArrangedSubview(button("Leave") { $0.syncLeave() })
        } else {
            syncRow.addArrangedSubview(button("Create group") { $0.syncCreate() })
            syncRow.addArrangedSubview(button("Join with invitation…") { $0.syncJoin() })
        }
        stack.addArrangedSubview(syncRow)
        stack.addArrangedSubview(check("Use the Groq key from sync on this Mac", settings.syncGroq, #selector(syncGroqChanged(_:))))
        stack.addArrangedSubview(NSTextField(labelWithString: "Version \(coreVersion().version)"))

        w.contentView = stack
        w.center()
        window = w
        NSApp.activate(ignoringOtherApps: true)
        w.makeKeyAndOrderFront(nil)
    }

    func windowWillClose(_ notification: Notification) {
        buttons.removeAll()
        window = nil
    }

    private func row(_ label: String, _ view: NSView) -> NSView {
        let r = NSStackView(views: [NSTextField(labelWithString: label), view])
        r.views[0].widthAnchor.constraint(equalToConstant: 106).isActive = true
        return r
    }

    private func check(_ title: String, _ on: Bool, _ action: Selector) -> NSButton {
        let b = NSButton(checkboxWithTitle: title, target: self, action: action)
        b.state = on ? .on : .off
        return b
    }

    private var buttons: [ObjectIdentifier: (AppDelegate) -> Void] = [:]
    private func button(_ title: String, _ action: @escaping (AppDelegate) -> Void) -> NSButton {
        let b = NSButton(title: title, target: self, action: #selector(buttonAction(_:)))
        buttons[ObjectIdentifier(b)] = action
        return b
    }
    @objc private func buttonAction(_ sender: NSButton) { buttons[ObjectIdentifier(sender)]?(self) }

    @objc private func shortcutChanged(_ sender: NSPopUpButton) {
        let label = sender.titleOfSelectedItem ?? "Off"
        if keys.choose(label) { settings.shortcut = label; settings.save(); message = label == "Off" ? "Shortcut off" : "Ready · \(label) to dictate" }
        else { message = "\(label) is in use by another app"; _ = keys.choose(settings.shortcut); sender.selectItem(withTitle: settings.shortcut) }
        refresh()
    }
    @objc private func speechChanged(_ sender: NSPopUpButton) {
        settings.useAzure = sender.indexOfSelectedItem == 0
        settings.save()
    }
    @objc private func editorChanged(_ sender: NSPopUpButton) {
        settings.editor = ["raw", "ollama", "groq"][max(0, sender.indexOfSelectedItem)]
        settings.save()
    }
    @objc private func keyEntered(_ sender: NSSecureTextField) {
        let k = sender.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        if k.isEmpty { Keychain.delete("groq") } else { Keychain.write("groq", k) }
        sender.stringValue = ""
        sender.placeholderString = k.isEmpty ? "Groq API key" : "Saved in Keychain"
        if !k.isEmpty, sync?.paired() == true, settings.syncGroq { pushGroq(k) }
    }
    @objc private func barChanged(_ sender: NSButton) { settings.bar = sender.state == .on; settings.save() }
    @objc private func updatesChanged(_ sender: NSButton) { settings.checkUpdates = sender.state == .on; settings.save() }
    @objc private func syncGroqChanged(_ sender: NSButton) { settings.syncGroq = sender.state == .on; settings.save() }
    @objc private func dictionaryChanged(_ sender: NSTextField) {
        var d: [String: String] = [:]
        for line in sender.stringValue.split(separator: "\n") {
            let parts = line.split(separator: "=", maxSplits: 1).map { $0.trimmingCharacters(in: .whitespaces) }
            if parts.count == 2, !parts[0].isEmpty { d[parts[0]] = parts[1] }
        }
        settings.dictionary = d
        settings.save()
    }

    // MARK: Key sync

    private func syncSummary() -> String {
        guard let s = sync, s.paired() else {
            return settings.relay.isEmpty && (Bundle.main.object(forInfoDictionaryKey: "DiktantRelay") as? String ?? "").isEmpty
                ? "Sync is off. Keys stay in this Mac's Keychain." : "Not paired. Keys stay in this Mac's Keychain."
        }
        return "Paired. The relay stores only encrypted keys. Audio and transcripts are never synced."
    }

    private var relay: String {
        settings.relay.isEmpty ? (Bundle.main.object(forInfoDictionaryKey: "DiktantRelay") as? String ?? "") : settings.relay
    }

    private func saveSync() { if let s = sync { Keychain.write("sync", s.state()) } }

    private func syncTask(_ label: String, _ body: @escaping () throws -> String) {
        message = label
        refresh()
        work.async {
            let text: String
            do { text = try body() } catch { text = describe(error) }
            self.main { self.saveSync(); self.message = text; self.refresh(); if self.window != nil { self.showSettings() } }
        }
    }

    private func syncCreate() {
        let r = relay
        guard !r.isEmpty else { return notice("No sync relay configured") }
        syncTask("Creating sync group…") {
            self.sync = try SyncClient.create(relay: r, deviceName: Host.current().localizedName ?? "Mac")
            return "Sync group created"
        }
    }

    private func syncJoin() {
        let alert = NSAlert()
        alert.messageText = "Join a sync group"
        alert.informativeText = "Paste the invitation from your other device. It works once and expires after 10 minutes."
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 300, height: 24))
        alert.accessoryView = field
        alert.addButton(withTitle: "Join")
        alert.addButton(withTitle: "Cancel")
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        let invite = field.stringValue.trimmingCharacters(in: .whitespacesAndNewlines)
        syncTask("Joining…") {
            self.sync = try SyncClient.join(invitation: invite, deviceName: Host.current().localizedName ?? "Mac")
            return "Request sent · approve this Mac on the other device"
        }
    }

    private func syncInvite() {
        guard let s = sync else { return }
        syncTask("Creating invitation…") {
            let invite = try s.invite()
            self.main { self.copy(invite) }
            return "Invitation copied · paste it on the new device within 10 minutes, then approve it here"
        }
    }

    private func syncNow() {
        guard let s = sync else { return }
        syncTask("Syncing…") {
            for d in try s.devices() where !d.approved { try s.approve(id: d.id) }
            for change in try s.pull() where change.name == "groq" {
                // Received keys are used only when this Mac opted in. Editing mode is never changed.
                if self.settings.syncGroq { if let v = change.value { Keychain.write("groq", v) } else { Keychain.delete("groq") } }
            }
            return "Synced"
        }
    }

    private func pushGroq(_ key: String) {
        guard let s = sync else { return }
        syncTask("Syncing Groq key…") { try s.push(name: "groq", value: key); return "Groq key synced" }
    }

    private func syncLeave() {
        guard let s = sync else { return }
        syncTask("Leaving…") {
            try? s.leave()
            self.sync = nil
            Keychain.delete("sync")
            return "Left sync group · keys on this Mac are kept"
        }
    }

    private func main(_ block: @escaping () -> Void) { DispatchQueue.main.async(execute: block) }
}

final class Progress: ProgressListener, @unchecked Sendable {
    let block: (UInt64, UInt64) -> Void
    init(_ block: @escaping (UInt64, UInt64) -> Void) { self.block = block }
    func onProgress(done: UInt64, total: UInt64) { block(done, total) }
}

final class Preview: TextListener, @unchecked Sendable {
    let block: (String) -> Void
    init(_ block: @escaping (String) -> Void) { self.block = block }
    func onText(text: String) { block(text) }
}

struct Failure: LocalizedError {
    let errorDescription: String?
    init(_ s: String) { errorDescription = s }
}

func mb(_ bytes: UInt64) -> String { String(format: "%.0f MB", Double(bytes) / 1e6) }

@discardableResult
func run(_ tool: String, _ args: [String]) throws -> String {
    let p = Process()
    let pipe = Pipe()
    p.executableURL = URL(fileURLWithPath: tool)
    p.arguments = args
    p.standardOutput = pipe
    p.standardError = pipe
    try p.run()
    let out = String(data: pipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
    p.waitUntilExit()
    if p.terminationStatus != 0 { throw Failure("\(URL(fileURLWithPath: tool).lastPathComponent) failed") }
    return out
}

func teamID(_ app: URL) -> String? {
    guard let out = try? run("/usr/bin/codesign", ["-dv", "--verbose=2", app.path]) else { return nil }
    return out.split(separator: "\n").first { $0.hasPrefix("TeamIdentifier=") }.map { String($0.dropFirst(15)) }
        .flatMap { $0 == "not set" ? nil : $0 }
}
