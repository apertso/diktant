import AppKit
import ApplicationServices
import Combine
import ServiceManagement
import SwiftUI
import UniformTypeIdentifiers

/// Dock and menu bar app with the same window and capsule as Windows. The take pipeline
/// also matches: capture → shared core segmentation → Azure or offline recognition →
/// optional editing → dictionary → paste into the app that was in front at Start.
final class AppDelegate: NSObject, NSApplicationDelegate, ObservableObject {
    enum Stage { case idle, starting, recording, processing }
    enum Model { case loading, missing(UInt64), failed(String), ready }
    enum Tab { case home, dictionary, settings }

    // The window reads these. Every change ends in refresh().
    private(set) var settings = Settings.load()
    private(set) var stage = Stage.idle
    private(set) var model = Model.loading
    private(set) var download: CancelToken?
    private(set) var history: [Dictated] = []
    private(set) var failed: FailedAudio?
    private(set) var retrying = false
    private(set) var flash = ""
    private(set) var shortcutIssue = ""
    private(set) var update: UpdateInfo?
    private(set) var updateNote = ""
    private(set) var updating = false
    private(set) var azureSaved = false
    private(set) var groqSaved = false
    private(set) var groqReady = false
    var tab = Tab.home { didSet { refresh() } }

    private let status = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
    private let keys = HotKeys()
    private let mic = Microphone()
    private var playback: NSSound?
    private var signal: NSSound?
    // The delegate lives on the main thread, which the compiler can't see here.
    private let bar = MainActor.assumeIsolated { FloatingBar() }
    private let work = DispatchQueue(label: "diktant.work")
    // Separate, so a model download never holds up a dictation.
    private let takes = DispatchQueue(label: "diktant.takes", qos: .userInitiated)
    private var engine: Engine?
    private var take: Take?
    // Changes with every take, retry and cancellation, so late results are ignored.
    private var turn = 0
    private var target: PasteTarget?
    private var started = Date()
    private var pressedAt = Date()
    private var progress = ""
    private var window: NSWindow?
    // The old relay's "sync" Keychain entry remains untouched.
    private var sync = Keychain.read("google-sync")
    private var login: GoogleLogin?
    private var account: GoogleAccount?
    private var link: GoogleLink?
    private var prompt: LinkPrompt?
    private var linkTimer: Timer?
    private var syncing = false
    private var reconnect = false
    private var syncNote = ""
    private var conflict: (SyncData, GoogleUpdate)?

    func applicationDidFinishLaunching(_ note: Notification) {
        try? FileManager.default.createDirectory(at: Paths.models, withIntermediateDirectories: true)
        NSApp.mainMenu = editMenu()
        keys.pressed = { [weak self] in self?.hotKeyDown() }
        keys.released = { [weak self] in self?.hotKeyUp() }
        keys.cancel = { [weak self] in
            guard let self, !MainActor.assumeIsolated({ self.bar.cancelDrag() }) else { return }
            self.cancel()
        }
        bar.dragging = { [weak self] moving in
            guard let self else { return }
            self.keys.escapeActive(moving || self.stage != .idle)
        }
        if !keys.choose(settings.shortcut) { shortcutIssue = "\(settings.shortcut) is in use by another app. Choose another shortcut." }
        bar.spot = settings.barCenter.flatMap { $0.count == 2 ? NSPoint(x: $0[0], y: $0[1]) : nil }
        // Old top-edge placements move to the bottom of their saved display.
        bar.edge = settings.barEdge.map { Edge(rawValue: $0) ?? .bottom }
        bar.clicked = { [weak self] in
            guard let self else { return }
            // A click on a message only closes it.
            if self.stage == .idle, !self.flash.isEmpty { self.flash = ""; self.refresh() } else { self.toggle() }
        }
        bar.moved = { [weak self] edge, point in
            self?.settings.barEdge = edge.rawValue
            self?.settings.barCenter = [point.x, point.y]
            self?.settings.save()
        }
        bar.rightClicked = { [weak self] event, view in
            guard let self else { return }
            if self.stage != .idle { self.cancel() }
            else if let menu = self.status.menu { NSMenu.popUpContextMenu(menu, with: event, for: view) }
        }
        loadKeys()
        loadModel()
        syncNow()
        Timer.scheduledTimer(withTimeInterval: 60, repeats: true) { [weak self] _ in
            guard let self, self.stage == .idle else { return }
            self.syncNow()
        }
        // Stay in the background when macOS opens Diktant at login.
        let event = NSAppleEventManager.shared().currentAppleEvent
        let login = event?.eventID == kAEOpenApplication && event?.paramDescriptor(forKeyword: keyAEPropData)?.enumCodeValue == keyAELaunchedAsLogInItem
        if !login { showWindow(.home) }
        if settings.checkUpdates { checkUpdate(manual: false) }
        Timer.scheduledTimer(withTimeInterval: 6 * 3600, repeats: true) { [weak self] _ in
            if self?.settings.checkUpdates == true { self?.checkUpdate(manual: false) }
        }
        refresh()
    }

    /// Clicking the Dock icon or opening the app again shows its window.
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        showWindow(window?.isVisible == true || window?.isMiniaturized == true ? tab : .home)
        return false
    }

    /// Without this menu ⌘C and ⌘V do nothing in the window's text fields.
    private func editMenu() -> NSMenu {
        let edit = NSMenu(title: "Edit")
        edit.addItem(withTitle: "Undo", action: Selector(("undo:")), keyEquivalent: "z")
        edit.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        edit.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        edit.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        let app = NSMenu(title: "Diktant")
        app.addItem(withTitle: "Settings…", action: #selector(openSettings), keyEquivalent: ",").target = self
        app.addItem(.separator())
        app.addItem(withTitle: "Close Window", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        app.addItem(withTitle: "Minimize", action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
        app.addItem(withTitle: "Hide Diktant", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        app.addItem(.separator())
        app.addItem(withTitle: "Quit Diktant", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        let menu = NSMenu()
        for part in [app, edit] {
            let item = NSMenuItem()
            item.submenu = part
            menu.addItem(item)
        }
        return menu
    }

    @objc private func openSettings() { showWindow(.settings) }

    // MARK: Model

    private var modelDir: String { Paths.models.path }

    /// Azure needs no model on this Mac. The offline model then only covers for it when it is available.
    var cloud: Bool { settings.useAzure != false && azureSaved && !(settings.azureResource ?? "").isEmpty }
    var usable: Bool { engine != nil || cloud }
    /// Azure is chosen but not set up, and there is no local model to use instead.
    var needsSetup: Bool {
        if case .loading = model { return false }
        return !usable && download == nil && settings.useAzure != false
    }

    var offlineName: String { settings.cohere == true ? "Cohere Nano" : "GigaAM" }
    var speechChoice: Int { settings.useAzure != false ? 0 : (settings.cohere == true ? 2 : 1) }

    func chooseSpeech(_ choice: Int) {
        guard stage == .idle, download == nil else { return }
        let previous = settings.cohere == true
        if choice != 0 { settings.cohere = choice == 2 }
        let changed = previous != (settings.cohere == true)
        if changed { engine = nil }
        set(\.useAzure, choice == 0)
        if changed { loadModel() }
    }

    private func loadModel() {
        model = .loading
        refresh()
        let dir = modelDir
        let cohere = settings.cohere == true
        work.async {
            let s = cohere ? cohereStatus(dir: dir) : modelStatus(dir: dir)
            // Reuse a verified Hugging Face cache copy if one exists; otherwise ask before downloading.
            if !s.ready, cohere || modelNeedsDownload(dir: dir, candidates: defaultModelCandidates()) {
                return self.main {
                    guard cohere == (self.settings.cohere == true) else { return }
                    self.model = .missing(s.missingBytes)
                    self.refresh()
                    if !self.cloud { self.showWindow(.home) }
                }
            }
            self.main { if cohere == (self.settings.cohere == true) { self.prepare() } }
        }
    }

    func prepare() {
        guard download == nil else { return }
        let token = CancelToken()
        download = token
        progress = ""
        refresh()
        let dir = modelDir
        let cohere = settings.cohere == true
        work.async {
            do {
                let listener = Progress { done, total in
                    self.main { self.progress = "Downloading speech model… \(done * 100 / max(total, 1))%"; self.refresh() }
                }
                let e: Engine
                if cohere {
                    try prepareCohere(dir: dir, listener: listener, cancel: token)
                    e = try loadCohere(dir: dir)
                } else {
                    try prepareModels(dir: dir, candidates: defaultModelCandidates(), listener: listener, cancel: token)
                    e = try Engine(dir: dir)
                }
                self.main {
                    self.engine = e
                    self.download = nil
                    self.model = .ready
                    self.refresh()
                }
            } catch {
                let s = cohere ? cohereStatus(dir: dir) : modelStatus(dir: dir)
                self.main {
                    self.download = nil
                    self.model = s.ready ? .failed(describe(error)) : .missing(s.missingBytes)
                    if !token.isCancelled() { self.notice("Speech model not ready · \(describe(error))") }
                    self.refresh()
                }
            }
        }
    }

    func cancelDownload() { download?.cancel() }

    // MARK: Dictation

    private func hotKeyDown() {
        pressedAt = Date()
        toggle()
    }

    /// Hold longer than 360 ms for push-to-talk, as on Windows.
    private func hotKeyUp() {
        if stage == .starting || stage == .recording, Date().timeIntervalSince(started) > 0.36, pressedAt.timeIntervalSince(started) < 0.05 { stop() }
    }

    func toggle() {
        switch stage {
        case .starting, .recording: stop()
        case .processing: break
        case .idle:
            if usable { start() } else { showWindow(needsSetup ? .settings : .home) }
        }
    }

    private func azureLogin() -> (resource: String, key: String)? {
        guard cloud, let resource = settings.azureResource, let key = Keychain.read("azure") else { return nil }
        return (resource, key)
    }

    private func start() {
        Microphone.requestAccess { ok in
            guard self.stage == .idle else { return }
            guard ok else { return self.problem("Allow microphone access in System Settings → Privacy & Security") }
            let login = self.azureLogin()
            guard self.engine != nil || login != nil else { return self.problem("Couldn’t read the Azure key from Keychain") }
            self.stopPlayback()
            self.signal?.stop()
            self.target = PasteTarget(shortcut: self.settings.shortcut)
            let take = Take(engine: self.engine, azure: login, sounds: self.settings.sounds != false)
            self.started = Date()
            do {
                try self.mic.start(device: self.settings.microphone, failed: { error in
                    if self.take === take { self.problem(describe(error)) }
                }) { frame in
                    let level = take.add(frame)
                    let full = take.dictation.atLimit()
                    self.main {
                        guard self.take === take else { return }
                        if self.stage == .starting {
                            self.stage = .recording
                            if take.sounds { self.cue(.start) }
                            self.refresh()
                        }
                        guard self.stage == .recording else { return }
                        MainActor.assumeIsolated { self.bar.push(level) }
                        if full { self.stop() }
                    }
                }
            } catch { return self.problem(describe(error)) }
            if self.settings.editor == "groq" { warmGroq() }
            self.take = take
            self.flash = ""
            self.keys.escapeActive(true)
            self.stage = .starting
            self.refresh()
            self.target?.inspect()
        }
    }

    func cancel() {
        guard stage != .idle else { return }
        if stage == .starting || stage == .recording, let take { mic.stop({ _ in }) { take.dictation.cancel() } }
        notice("")
    }

    private func cleanup(stopped: DispatchTime = .now()) -> Cleanup {
        Cleanup(editor: settings.editor, dictionary: settings.dictionary, stopped: stopped)
    }

    func stop() {
        guard stage == .starting || stage == .recording, let take else { return }
        let stopped = DispatchTime.now()
        let listening = stage == .recording
        stage = .processing
        turn += 1
        let current = turn
        let job = cleanup(stopped: stopped)
        mic.stop({ frame in _ = take.add(frame) }) {
            self.takes.async {
                let result = Result { try job.run(take.dictation.finish(filterCue: take.sounds)) }
                self.main { if self.turn == current { self.finished(take, result) } }
            }
        }
        if listening { cue(.stop) }
        refresh()
    }

    private func finished(_ take: Take, _ result: Result<Cleanup.Result, Error>) {
        switch result {
        case .failure(let error):
            guard take.azure, let audio = take.dictation.recording() else { return problem("Couldn’t transcribe · \(describe(error))") }
            failed = FailedAudio(audio: audio, reason: describe(error))
            problem("\(describe(error)) · Retry from Home")
        case .success(let r):
            guard !r.text.isEmpty else { return problem("No speech detected") }
            var entry = Dictated(original: r.original, text: r.text, issue: "", audio: take.dictation.recording(),
                                 retryAzure: take.azure && !r.recognition.isEmpty)
            if entry.retryAzure { failed = nil }
            let deliveryIssue = deliver(r.text)
            entry.issue = [deliveryIssue ?? "", r.recognition, r.issue].filter { !$0.isEmpty }.joined(separator: " · ")
            add(entry, r.late)
            if let deliveryIssue { problem(target == nil ? "Text ready · Copy it from Home" : "\(deliveryIssue). Copy it from Home") }
            else if r.late != nil { notice("Draft inserted · Check Home for edits") }
            else { notice(entry.issue.isEmpty ? "" : "Inserted · \(entry.issue)") }
        }
    }

    private func add(_ entry: Dictated, _ late: LateEdit?) {
        for i in history.indices { history[i].audio = nil; history[i].retryAzure = false }
        history.insert(entry, at: 0)
        if history.count > 40 { history.removeLast() }
        offer(late, for: entry)
    }

    /// Shows a late edit next to the text it belongs to. It never replaces that text.
    private func offer(_ late: LateEdit?, for entry: Dictated) {
        let (id, original) = (entry.id, entry.text)
        late?.suggest(unless: original) { text in
            self.main {
                guard let i = self.history.firstIndex(where: { $0.id == id }), self.history[i].text == original else { return }
                self.history[i].suggestion = text
                self.refresh()
            }
        }
    }

    /// Sends the kept recording to Azure again. The result stays on Home, because the text field has moved on.
    func retry(_ entry: Dictated? = nil) {
        let recording: Recording?
        if let entry { recording = history.first { $0.id == entry.id && $0.retryAzure }?.audio }
        else { recording = failed?.audio }
        guard stage == .idle, let recording, let login = azureLogin() else { return }
        stopPlayback()
        stage = .processing
        retrying = true
        turn += 1
        let current = turn
        let job = cleanup()
        refresh()
        takes.async {
            let result = Result { () throws -> Cleanup.Result in
                let take = Take(engine: nil, azure: login)
                take.dictation.replay(recording: recording)
                return try job.run(take.dictation.finish(filterCue: false))
            }
            self.main { if self.turn == current { self.retried(entry, recording, result) } }
        }
    }

    private func retried(_ entry: Dictated?, _ recording: Recording, _ result: Result<Cleanup.Result, Error>) {
        switch result {
        case .failure(let error):
            if entry == nil, failed != nil { failed = FailedAudio(audio: recording, reason: describe(error)) }
            problem("\(describe(error)) · Recording kept")
        case .success(let r):
            guard !r.text.isEmpty else { return problem("No speech detected") }
            if let entry {
                guard let i = history.firstIndex(where: { $0.id == entry.id }) else { return notice("") }
                history[i].original = r.original
                history[i].text = r.text
                history[i].issue = r.issue
                history[i].suggestion = nil
                history[i].retryAzure = false
                offer(r.late, for: history[i])
            } else {
                failed = nil
                add(Dictated(original: r.original, text: r.text, issue: r.issue, audio: recording), r.late)
            }
            notice("Text ready · Copy it from Home")
        }
    }

    /// Pastes only into the app that was in front at Start. The clipboard is restored afterwards.
    /// Returns why the text was not inserted.
    private func deliver(_ text: String) -> String? {
        guard let target else { return "Not inserted · No text field at start" }
        guard AXIsProcessTrusted() else {
            allowAccessibility()
            return "Not inserted · Accessibility access is off"
        }
        let board = NSPasteboard.general
        let saved = board.pasteboardItems?.map { item -> NSPasteboardItem in
            let copy = NSPasteboardItem()
            for t in item.types { if let d = item.data(forType: t) { copy.setData(d, forType: t) } }
            return copy
        } ?? []
        guard target.canPaste() else { return "Not inserted · Couldn’t verify the text field" }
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
        return nil
    }

    var canInsert: Bool { AXIsProcessTrusted() }

    func allowAccessibility() {
        AXIsProcessTrustedWithOptions([kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: true] as CFDictionary)
    }

    /// macOS shows its prompt only once, so the button also opens the list itself.
    func openAccessibility() {
        allowAccessibility()
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility") { NSWorkspace.shared.open(url) }
    }

    func copy(_ text: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }

    func setSounds(_ enabled: Bool) {
        set(\.sounds, enabled, sync: false)
        if enabled, stage == .idle { cue(.start) }
    }

    private func cue(_ cue: Cue) {
        guard settings.sounds != false else { return }
        signal?.stop()
        signal = NSSound(data: cueWav(cue: cue))
        signal?.play()
    }

    private func problem(_ message: String) {
        cue(.problem)
        notice(message)
    }

    private func stopPlayback() {
        playback?.stop()
        playback = nil
    }

    func play(_ id: UUID) {
        guard stage == .idle, let audio = history.first(where: { $0.id == id })?.audio else { return }
        stopPlayback()
        playback = NSSound(data: audio.wav())
        if playback?.play() != true { notice("Couldn’t play recording") }
    }

    func saveRecording(_ id: UUID) {
        guard let entry = history.first(where: { $0.id == id }), let audio = entry.audio else { return }
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.wav]
        let date = DateFormatter()
        date.locale = Locale(identifier: "en_US_POSIX")
        date.dateFormat = "yyyy-MM-dd-HH-mm-ss"
        panel.nameFieldStringValue = "Diktant-\(date.string(from: entry.time)).wav"
        panel.begin { response in
            guard response == .OK, let url = panel.url else { return }
            self.work.async {
                let saved = (try? audio.wav().write(to: url, options: .atomic)) != nil
                self.main {
                    if self.stage == .idle { self.notice(saved ? "Recording saved" : "Couldn’t save recording") }
                }
            }
        }
    }

    func remove(_ entry: Dictated) {
        if entry.audio != nil { stopPlayback() }
        history.removeAll { $0.id == entry.id }
        refresh()
    }
    func clearHistory() { stopPlayback(); history.removeAll(); refresh() }
    func discardFailed() { failed = nil; refresh() }

    /// Ends the current take and shows a short message in the capsule and on Home.
    private func notice(_ text: String) {
        turn += 1
        take = nil
        target = nil
        retrying = false
        keys.escapeActive(false)
        stage = .idle
        flash = text
        refresh()
        guard !text.isEmpty else { return }
        DispatchQueue.main.asyncAfter(deadline: .now() + 2.7) { [weak self] in
            guard let self, self.flash == text else { return }
            self.flash = ""
            self.refresh()
        }
    }

    // MARK: Settings

    /// Reading Keychain can be slow, so only look when something may have changed.
    private func loadKeys() {
        azureSaved = Keychain.read("azure") != nil
        groqSaved = Keychain.read("groq") != nil
        groqReady = Keychain.groq() != nil
    }

    /// Saves a preference. Those shared with other devices also start a sync.
    func set<T>(_ key: WritableKeyPath<Settings, T>, _ value: T, sync shared: Bool = true) {
        settings[keyPath: key] = value
        settings.save()
        refresh()
        if shared { syncNow() }
    }

    func chooseShortcut(_ label: String) {
        if keys.choose(label) {
            shortcutIssue = ""
            set(\.shortcut, label, sync: false)
        } else {
            shortcutIssue = "\(label) is in use by another app."
            _ = keys.choose(settings.shortcut)
            refresh()
        }
    }

    func chooseMicrophone(_ input: AudioInput?) {
        settings.microphone = input?.uid
        set(\.microphoneName, input?.name, sync: false)
    }

    /// Returns what is wrong, or nil once the key is saved.
    func saveAzure(_ resource: String, _ key: String) -> String? {
        let name = azureResourceName(value: resource)
        let value = key.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty else { return "Enter an Azure resource name or Foundry project URL." }
        guard !value.isEmpty, value.utf8.allSatisfy({ (33...126).contains($0) }) else { return "Enter the API key for this resource." }
        guard Keychain.write("azure", value) else { return "Couldn’t save the key in Keychain." }
        loadKeys()
        set(\.azureResource, name)
        return nil
    }

    func removeAzure() -> String? {
        guard Keychain.delete("azure") else { return "Couldn’t remove the key from Keychain." }
        loadKeys()
        settings.azureResource = nil
        set(\.useAzure, false)
        return nil
    }

    func saveGroq(_ key: String) -> String? {
        let value = key.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty, value.utf8.allSatisfy({ (33...126).contains($0) }) else { return "Enter your Groq API key." }
        guard Keychain.write("groq", value) else { return "Couldn’t save the key in Keychain." }
        loadKeys()
        refresh()
        syncNow()
        return nil
    }

    func removeGroq() -> String? {
        guard Keychain.delete("groq") else { return "Couldn’t remove the key from Keychain." }
        loadKeys()
        refresh()
        syncNow()
        return nil
    }

    var opensAtLogin: Bool { SMAppService.mainApp.status == .enabled }

    func openAtLogin(_ on: Bool) {
        do { if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() } }
        catch { notice("Couldn’t change Login Items · \(describe(error))") }
        refresh()
    }

    // MARK: Updates

    func checkUpdate(manual: Bool) {
        if manual { updateNote = "Checking for updates…"; refresh() }
        work.async {
            do {
                let u = try checkForUpdate(platform: "macos")
                self.main {
                    if let u, manual || u.build > self.settings.skippedBuild { self.update = u; self.updateNote = "Diktant \(u.version) is available." }
                    else if manual { self.updateNote = "Diktant is up to date" }
                    self.refresh()
                }
            } catch { if manual { self.main { self.updateNote = describe(error); self.refresh() } } }
        }
    }

    /// The core verifies the signed metadata and the archive hash; codesign then
    /// checks the new app has the same Team ID before it replaces this one.
    func installUpdate() {
        guard let u = update, stage == .idle, !updating else { return }
        updating = true
        let dir = Paths.caches.appendingPathComponent("update", isDirectory: true)
        try? FileManager.default.removeItem(at: dir)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let zip = dir.appendingPathComponent("Diktant.zip")
        updateNote = "Downloading update…"
        refresh()
        work.async {
            do {
                try downloadUpdate(info: u, dest: zip.path, listener: Progress { d, t in
                    self.main { self.updateNote = "Downloading update · \(d * 100 / max(t, 1))%"; self.refresh() }
                }, cancel: CancelToken())
                try run("/usr/bin/ditto", ["-x", "-k", zip.path, dir.path])
                let new = dir.appendingPathComponent("Diktant.app")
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
                self.main {
                    self.updating = false
                    self.updateNote = "Update failed · \(describe(error)). This version keeps working."
                    self.refresh()
                }
            }
        }
    }

    func skipUpdate() {
        guard let u = update else { return }
        settings.skippedBuild = u.build
        settings.save()
        update = nil
        updateNote = ""
        refresh()
    }

    // MARK: Menu and window

    /// What Diktant is doing now, for the menu and the pill on Home.
    var statusText: String {
        if !flash.isEmpty { return flash }
        switch stage {
        case .starting: return "Starting microphone…"
        case .recording: return "Recording"
        case .processing: return retrying ? "Retrying Azure…" : "Processing…"
        case .idle:
            if usable { return "Ready" }
            if download != nil { return progress.isEmpty ? "Loading speech model…" : progress }
            if needsSetup { return "Azure setup required" }
            if case .loading = model { return "Loading speech model…" }
            return "Speech model unavailable"
        }
    }

    private func refresh() {
        objectWillChange.send()
        let symbol = stage == .recording ? "mic.fill" : stage == .processing ? "ellipsis.circle" : "mic"
        status.button?.image = NSImage(systemSymbolName: symbol, accessibilityDescription: "Diktant")
        let menu = NSMenu()
        menu.addItem(disabled(statusText))
        menu.addItem(.separator())
        actions.removeAll()
        switch stage {
        case .idle where usable:
            menu.addItem(item(settings.shortcut == "Off" ? "Start dictation" : "Start dictation (\(settings.shortcut))") { $0.start() })
        case .starting, .recording:
            menu.addItem(item("Stop and insert") { $0.stop() })
            menu.addItem(item("Cancel") { $0.cancel() })
        case .processing: menu.addItem(item("Cancel") { $0.cancel() })
        default: break
        }
        if !history.isEmpty {
            let h = NSMenu()
            let f = DateFormatter()
            f.timeStyle = .short
            for entry in history.prefix(10) {
                h.addItem(item("\(f.string(from: entry.time)) · \(entry.text.prefix(60))") { $0.copy(entry.text) })
            }
            let parent = NSMenuItem(title: "Copy recent", action: nil, keyEquivalent: "")
            parent.submenu = h
            menu.addItem(parent)
        }
        if let u = update, !updating {
            menu.addItem(.separator())
            menu.addItem(item("Update to \(u.version)") { $0.installUpdate() })
            menu.addItem(item("Later") { $0.skipUpdate() })
        }
        menu.addItem(.separator())
        if link != nil && sync != nil {
            menu.addItem(item("Review device request…") { $0.showWindow(.settings) })
        }
        menu.addItem(item("Open Diktant") { $0.showWindow(.home) })
        menu.addItem(item("Settings…") { $0.showWindow(.settings) })
        menu.addItem(item("Quit Diktant") { _ in NSApp.terminate(nil) })
        status.menu = menu
        let look = barLook
        MainActor.assumeIsolated { bar.look = look }
    }

    private var barLook: FloatingBar.Look {
        guard settings.bar else { return .hidden }
        switch stage {
        case .recording: return .recording
        case .starting, .processing: return .pulse
        case .idle:
            if !flash.isEmpty { return .notice(flash) }
            return !usable && download != nil ? .loading : .idle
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

    func showWindow(_ page: Tab) {
        tab = page
        if window == nil {
            let w = NSWindow(contentRect: NSRect(origin: .zero, size: MainView.size),
                             styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
            w.title = "Diktant"
            w.titleVisibility = .hidden
            w.titlebarAppearsTransparent = true
            w.isReleasedWhenClosed = false
            // The palette is light, as on Windows.
            w.appearance = NSAppearance(named: .aqua)
            // The page must not change the window's size, so it gets a plain container.
            let view = NSHostingView(rootView: MainView(app: self))
            view.sizingOptions = []
            view.frame = NSRect(origin: .zero, size: MainView.size)
            view.autoresizingMask = [.width, .height]
            let container = NSView(frame: view.frame)
            container.addSubview(view)
            w.contentView = container
            w.contentMinSize = MainView.minimum
            w.center()
            window = w
        }
        NSApp.activate(ignoringOtherApps: true)
        window?.deminiaturize(nil)
        window?.makeKeyAndOrderFront(nil)
    }

    // Permissions may have changed in System Settings meanwhile.
    func applicationDidBecomeActive(_ notification: Notification) { refresh() }

    // MARK: Sync

    struct SyncState {
        let text: String
        let primary: String?
        let primaryEnabled: Bool
        let exit: String?
        let exitEnabled: Bool
    }

    var syncState: SyncState {
        let email = account?.email() ?? sync.flatMap { try? googleEmail(state: $0) }
        let consent = sync.map { !googleAutomatic(state: $0) } ?? false
        let hint = consent ? "Sync paused. Start to include this Mac’s keys, dictionary and preferences."
            : sync == nil && account == nil ? "Keys, dictionary and settings encrypted end to end" : ""
        let primary: String?
        if let prompt { primary = prompt.poll && sync != nil ? nil : prompt.button.isEmpty ? "No device?" : prompt.button }
        else if conflict != nil { primary = "Review changes…" }
        else if reconnect { primary = "Reconnect" }
        else if sync != nil { primary = consent ? "Start sync" : "Sync now" }
        else { primary = account == nil ? "Sign in with Google" : "Try again" }
        let exit = login == nil && account == nil && sync == nil ? nil
            : sync == nil || login != nil ? "Cancel" : link == nil ? "Sign out" : "Decline"
        return SyncState(text: [email ?? "", syncNote.isEmpty ? hint : syncNote].filter { !$0.isEmpty }.joined(separator: "\n"),
                         primary: primary, primaryEnabled: !syncing && login == nil, exit: exit, exitEnabled: !syncing)
    }

    func syncAction() {
        guard !syncing else { return }
        if let prompt {
            if prompt.poll { recover(prompt) } else { advanceLink(confirm: true) }
            return
        }
        if conflict != nil { reviewChanges(); return }
        if sync != nil && !reconnect { syncNow(automatic: false); return }
        if account != nil { connectGoogle(); return }
        do {
            let flow = try GoogleLogin(configDir: Paths.support.path)
            guard let url = URL(string: flow.url()), NSWorkspace.shared.open(url) else {
                throw Failure("Couldn’t open your browser.")
            }
            login = flow
            syncNote = "Finish signing in with Google in your browser."
            refresh()
            DispatchQueue.global(qos: .userInitiated).async {
                let result = Result { try flow.finish() }
                self.main {
                    self.login = nil
                    do {
                        self.account = try result.get()
                        self.connectGoogle()
                    } catch { self.syncNote = describe(error) }
                    self.refresh()
                }
            }
        } catch { syncNote = describe(error); refresh() }
    }

    private func connectGoogle() {
        guard let account else { return }
        if let saved = sync {
            self.account = nil
            do {
                let state = try account.reconnect(state: saved)
                guard Keychain.write("google-sync", state) else { throw Failure("Couldn’t save your renewed Google session.") }
                sync = state
                reconnect = false
                syncNow(automatic: false)
            } catch { syncNote = describe(error); refresh() }
            return
        }
        if account.existing() {
            syncNote = "Requesting device approval…"
            linkWork { try account.request() }
            return
        }
        do {
            let state = try account.create()
            guard Keychain.write("google-sync", state) else { throw Failure("Couldn’t save the sync key in Keychain.") }
            sync = state
            self.account = nil
            syncNow()
        } catch { syncNote = describe(error); refresh() }
    }

    private func clearLink() {
        linkTimer?.invalidate()
        linkTimer = nil
        link = nil
        prompt = nil
        refresh()
    }

    private func showLink(_ request: GoogleLink) {
        let view = request.prompt()
        syncNote = view.message
        if view.closed { clearLink(); return }
        link = request
        prompt = view
        if linkTimer == nil {
            linkTimer = Timer.scheduledTimer(withTimeInterval: 2.5, repeats: true) { [weak self] _ in
                self?.advanceLink(confirm: false)
            }
            refresh()
        }
    }

    private func linkWork(_ operation: @escaping () throws -> GoogleLink) {
        syncing = true
        refresh()
        DispatchQueue.global(qos: .userInitiated).async {
            let result = Result { try operation() }
            self.main {
                self.syncing = false
                do { self.showLink(try result.get()) }
                catch { self.clearLink(); self.syncNote = describe(error) }
                self.refresh()
            }
        }
    }

    private func advanceLink(confirm: Bool) {
        guard !syncing, let link, let prompt else { return }
        if link.expired() {
            clearLink()
            syncNote = "Device request expired."
            refresh()
            return
        }
        guard confirm != prompt.poll else { return }
        if prompt.finish {
            do {
                let local = try settings.syncData()
                clearLink()
                performSync(local) { try link.finish(local: local) }
            } catch { syncNote = describe(error); refresh() }
        } else {
            linkWork { try link.advance(confirm: confirm); return link }
        }
    }

    private func cancelLink() {
        guard let link else { return }
        clearLink()
        DispatchQueue.global(qos: .userInitiated).async { try? link.cancel() }
    }

    private func recover(_ prompt: LinkPrompt) {
        guard let account else { return }
        let alert = NSAlert()
        if !prompt.legacy {
            alert.messageText = "Lost all trusted devices?"
            alert.informativeText = "Without a trusted device, the encrypted copy cannot be recovered. To start over, delete Diktant’s hidden app data in Google Drive → Settings → Manage apps, then sign in again. This permanently deletes the synced copy. Local settings stay on each device."
            alert.runModal()
            return
        }
        alert.messageText = "Recover synced settings"
        alert.informativeText = "Use your old sync passphrase for \(account.email())."
        let pass = NSSecureTextField(frame: NSRect(x: 0, y: 0, width: 300, height: 26))
        pass.placeholderString = "Previous sync passphrase"
        alert.accessoryView = pass
        alert.window.initialFirstResponder = pass
        alert.addButton(withTitle: "Recover")
        alert.addButton(withTitle: "Cancel")
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        let text = pass.stringValue
        do {
            let local = try settings.syncData()
            cancelLink()
            performSync(local) { try account.recover(passphrase: text, local: local) }
        } catch { syncNote = describe(error); refresh() }
    }

    func syncNow(automatic: Bool = true) {
        guard !syncing, !reconnect, login == nil, link == nil || prompt?.review == true,
              conflict == nil, let state = sync, !automatic || googleAutomatic(state: state) else { return }
        do {
            let local = try settings.syncData()
            performSync(local) { try googleSync(state: state, local: local) }
        } catch { syncNote = describe(error); refresh() }
    }

    private func performSync(_ input: SyncData, _ operation: @escaping () throws -> GoogleUpdate) {
        guard !syncing else { return }
        syncing = true
        syncNote = "Syncing with Google Drive…"
        refresh()
        DispatchQueue.global(qos: .userInitiated).async {
            let result = Result { try operation() }
            self.main {
                self.syncing = false
                do {
                    let update = try result.get()
                    if self.link != nil && update.request == nil { self.clearLink() }
                    if update.alternative != nil {
                        self.conflict = (input, update)
                        self.syncNote = "Review conflicting changes to \(update.conflicts)."
                    } else {
                        try self.applySync(input, update, update.data)
                    }
                } catch CoreError.GoogleAuth {
                    self.clearLink()
                    self.reconnect = self.sync != nil
                    self.syncNote = self.reconnect ? "Reconnect to Google to resume sync on this Mac." : "Google access expired. Cancel and sign in again."
                } catch { self.syncNote = describe(error) }
                self.refresh()
            }
        }
    }

    private func reviewChanges() {
        guard let (input, update) = conflict, let alternative = update.alternative else { return }
        let alert = NSAlert()
        alert.messageText = "Choose which changes to keep"
        alert.informativeText = "Conflicting changes to \(update.conflicts). Other changes will be merged."
        alert.addButton(withTitle: "Use Drive copy")
        alert.addButton(withTitle: "Use local copy")
        alert.addButton(withTitle: "Cancel")
        let answer = alert.runModal()
        guard answer == .alertFirstButtonReturn || answer == .alertSecondButtonReturn else { return }
        conflict = nil
        do {
            try applySync(input, update, answer == .alertFirstButtonReturn ? update.data : alternative)
        } catch { syncNote = describe(error) }
        refresh()
    }

    private func applySync(_ before: SyncData, _ update: GoogleUpdate, _ data: SyncData) throws {
        if try settings.syncData() != before {
            syncNote = "Local settings changed. Sync again."
            syncNow()
            return
        }
        if sync != update.state || data != before {
            try settings.applySync(data, before: before, state: update.state)
        }
        sync = update.state
        account = nil
        if data != before {
            loadKeys()
            refresh()
        }
        syncNote = "Settings synced. Changes sync automatically."
        if let request = update.request {
            if link == nil { NSApp.requestUserAttention(.informationalRequest) }
            showLink(request)
        }
        if update.alternative != nil { syncNow() }
    }

    func syncLeave() {
        if let login { login.cancel(); return }
        guard !syncing else { return }
        if link != nil {
            cancelLink()
            if sync != nil {
                syncNote = "Device request declined."
                refresh()
                return
            }
        }
        if sync != nil {
            let alert = NSAlert()
            alert.messageText = "Sign out of sync?"
            alert.informativeText = "This removes the sync key from this Mac. Make sure another device can approve you before signing out. Your local settings stay here."
            alert.addButton(withTitle: "Cancel")
            alert.addButton(withTitle: "Sign out")
            guard alert.runModal() == .alertSecondButtonReturn else { return }
        }
        guard sync == nil || Keychain.delete("google-sync") else {
            syncNote = "Couldn’t remove the Google session from Keychain."
            refresh()
            return
        }
        sync = nil
        reconnect = false
        account = nil
        conflict = nil
        syncNote = "Local settings and the encrypted Drive copy are kept."
        refresh()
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
