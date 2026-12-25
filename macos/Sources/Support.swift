import AppKit
import Carbon.HIToolbox
import Security

/// Human-readable text for core errors (CoreError.Failed carries the message).
func describe(_ error: Error) -> String {
    switch error {
    case CoreError.Failed(let reason): return reason
    case CoreError.GoogleAuth: return "Google access expired. Sign in again."
    case CoreError.Cancelled: return "Cancelled"
    default: return error.localizedDescription
    }
}

enum Paths {
    static let legacyName = "Diktant Lite"
    static let support: URL = {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let current = base.appendingPathComponent("Diktant", isDirectory: true)
        let previous = base.appendingPathComponent(legacyName, isDirectory: true)
        let fm = FileManager.default
        if !fm.fileExists(atPath: current.path), fm.fileExists(atPath: previous.path) {
            do { try fm.moveItem(at: previous, to: current) }
            catch { return previous }
        }
        return current
    }()
    static var models: URL { support.appendingPathComponent("models", isDirectory: true) }
    static var caches: URL {
        FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0].appendingPathComponent("Diktant", isDirectory: true)
    }
}

/// All credentials share one generic password in the login keychain. macOS may ask for the login
/// password for every entry after an update, so separate entries would mean separate prompts.
enum Keychain {
    static let service = "Diktant"
    private static let entry = "credentials"
    /// Accounts that earlier versions stored as separate entries.
    private static let separate = ["azure", "groq", "google-sync"]

    // Read once per launch: sync needs the keys every minute, and "Allow" covers a single read.
    // The lock also stops two threads from asking together.
    private static let lock = NSLock()
    private static var credentials: [String: String]?
    private static var moving: [String: String] = [:]
    private static var refused = false

    static func read(_ account: String) -> String? {
        try? saved(account)
    }

    // A locked Keychain must never look like an explicit deletion during sync.
    static func saved(_ account: String) throws -> String? {
        lock.lock()
        defer { lock.unlock() }
        return try load()[account]
    }

    @discardableResult static func write(_ account: String, _ value: String) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        guard var all = try? load() else { return false }
        all[account] = value
        guard store(all) else { return false }
        // The separate copy is out of date now, and is never read again.
        _ = removeSeparate(account)
        return true
    }

    @discardableResult static func delete(_ account: String) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        guard var all = try? load(), removeSeparate(account) else { return false }
        all[account] = nil
        // Keep the entry even when empty, so older separate entries are not imported again.
        return store(all)
    }

    private static func load() throws -> [String: String] {
        if let credentials { return credentials }
        // Do not ask again and again after the user said no.
        if refused { throw Failure("Keychain access was denied. Restart Diktant and choose Always Allow.") }
        if let data = try item(entry) {
            guard let all = try? JSONDecoder().decode([String: String].self, from: data) else {
                throw Failure("Couldn’t read the saved keys in Keychain.")
            }
            credentials = all
            return all
        }
        // Import the separate entries only once all of them could be read. They stay in Keychain
        // until their key changes, so an earlier version still works.
        for account in separate where moving[account] == nil {
            guard let data = try item(account) else { continue }
            guard let value = String(data: data, encoding: .utf8), !value.isEmpty else {
                throw Failure("Couldn’t read the saved keys in Keychain.")
            }
            moving[account] = value
        }
        if moving.isEmpty { credentials = [:] }
        else if !store(moving) { throw Failure("Couldn’t update Keychain. Unlock it and try again.") }
        return moving
    }

    private static func query(_ account: String, _ service: String = service) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: account]
    }

    private static func item(_ account: String) throws -> Data? {
        var q = query(account)
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var out: CFTypeRef?
        var status = SecItemCopyMatching(q as CFDictionary, &out)
        if status == errSecItemNotFound {
            // Migrate the service in place, keeping the key material in Keychain.
            let moved = SecItemUpdate(query(account, Paths.legacyName) as CFDictionary, [kSecAttrService as String: service] as CFDictionary)
            if moved == errSecItemNotFound { return nil }
            status = moved == errSecSuccess ? SecItemCopyMatching(q as CFDictionary, &out) : moved
        }
        if status == errSecItemNotFound { return nil }
        if status == errSecUserCanceled || status == errSecAuthFailed { refused = true }
        guard status == errSecSuccess, let data = out as? Data else {
            throw Failure("Couldn’t read Keychain. Unlock it and try again.")
        }
        return data
    }

    private static func store(_ all: [String: String]) -> Bool {
        guard let data = try? JSONEncoder().encode(all) else { return false }
        var q = query(entry)
        var status = SecItemUpdate(q as CFDictionary, [kSecValueData as String: data] as CFDictionary)
        if status == errSecItemNotFound {
            q[kSecValueData as String] = data
            q[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            status = SecItemAdd(q as CFDictionary, nil)
        }
        guard status == errSecSuccess else { return false }
        credentials = all
        return true
    }

    private static func removeSeparate(_ account: String) -> Bool {
        [Paths.legacyName, service].allSatisfy {
            let status = SecItemDelete(query(account, $0) as CFDictionary)
            return status == errSecSuccess || status == errSecItemNotFound
        }
    }

    /// Saved credential first, then the environment (never synced).
    static func groq() -> (key: String, saved: Bool)? {
        if let k = read("groq"), !k.isEmpty { return (k, true) }
        if let k = ProcessInfo.processInfo.environment["GROQ_API_KEY"], !k.isEmpty { return (k, false) }
        return nil
    }
}

struct Settings: Codable {
    var shortcut = "⌃⌥Space"
    // Missing in older preference files. Azure is the default when configured.
    var useAzure: Bool?
    var cohere: Bool? // Offline choice stays on this device.
    var azureResource: String?
    var editor = "raw"
    var bar = true
    var sounds: Bool? // Device-local. Missing in older files means enabled.
    // Where the user dropped the bar, which picks the screen, and the edge it landed on. Missing until then.
    var barCenter: [Double]?
    var barEdge: String?
    // Input device identifier. Missing means the system default. Belongs to this Mac, so it is never synced.
    var microphone: String?
    var microphoneName: String?
    var checkUpdates = true
    var dictionary: [String: String] = [:]
    var relay = ""
    var skippedBuild: UInt32 = 0

    static let url = Paths.support.appendingPathComponent("settings.json")

    static func load() -> Settings {
        guard let d = try? Data(contentsOf: url), let s = try? JSONDecoder().decode(Settings.self, from: d) else { return Settings() }
        return s
    }

    func save() { try? persist() }

    private func persist() throws {
        try FileManager.default.createDirectory(at: Paths.support, withIntermediateDirectories: true)
        try JSONEncoder().encode(self).write(to: Settings.url, options: .atomic)
    }

    func syncData() throws -> SyncData {
        let azure = try Keychain.saved("azure").map { AzureCredential(resource: azureResource ?? "", key: $0) }
        if azure == nil && !(azureResource ?? "").isEmpty { throw Failure("Check the saved Azure resource and key.") }
        return SyncData(groq: try Keychain.saved("groq"), azure: azure, useAzure: useAzure ?? true,
                        editor: editor, bar: bar, checkUpdates: checkUpdates, dictionary: dictionary)
    }

    mutating func applySync(_ data: SyncData, before: SyncData, state: String) throws {
        func store(_ name: String, _ key: String?) throws {
            guard key.map({ Keychain.write(name, $0) }) ?? Keychain.delete(name) else {
                throw Failure("Couldn’t save synced settings to Keychain.")
            }
        }
        let old = self
        let groq = data.groq != before.groq
        let azure = data.azure != before.azure
        do {
            if groq { try store("groq", data.groq) }
            if azure { try store("azure", data.azure?.key) }
            if before != data {
                azureResource = data.azure?.resource
                useAzure = data.useAzure
                editor = data.editor
                bar = data.bar
                checkUpdates = data.checkUpdates
                dictionary = data.dictionary
                try persist()
            }
            try store("google-sync", state)
        } catch {
            if groq { try? store("groq", before.groq) }
            if azure { try? store("azure", before.azure?.key) }
            self = old
            if before != data { save() }
            throw error
        }
    }
}

/// Carbon hot keys: the only global shortcut API that needs no extra permission.
final class HotKeys {
    static let options: [(String, UInt32, UInt32)] = [
        ("⌃⌥Space", UInt32(kVK_Space), UInt32(controlKey | optionKey)),
        ("⌥Space", UInt32(kVK_Space), UInt32(optionKey)),
        ("⌃⇧Space", UInt32(kVK_Space), UInt32(controlKey | shiftKey)),
        ("F8", UInt32(kVK_F8), 0),
        ("F9", UInt32(kVK_F9), 0),
    ]
    /// "⌃⌥Space" as separate keys.
    static func caps(_ label: String) -> [String] {
        let modifiers = label.prefix { "⌃⌥⇧⌘".contains($0) }
        return modifiers.map(String.init) + [String(label.dropFirst(modifiers.count))]
    }

    private var main: EventHotKeyRef?
    private var escape: EventHotKeyRef?
    var pressed: (() -> Void)?
    var released: (() -> Void)?
    var cancel: (() -> Void)?

    init() {
        var types = [EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed)),
                     EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyReleased))]
        let me = Unmanaged.passUnretained(self).toOpaque()
        InstallEventHandler(GetApplicationEventTarget(), { _, event, user in
            guard let event, let user else { return noErr }
            let keys = Unmanaged<HotKeys>.fromOpaque(user).takeUnretainedValue()
            var id = EventHotKeyID()
            GetEventParameter(event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID), nil,
                              MemoryLayout<EventHotKeyID>.size, nil, &id)
            let down = GetEventKind(event) == UInt32(kEventHotKeyPressed)
            DispatchQueue.main.async {
                if id.id == 2 { if down { keys.cancel?() } }
                else if down { keys.pressed?() } else { keys.released?() }
            }
            return noErr
        }, 2, &types, me, nil)
    }

    func choose(_ label: String) -> Bool {
        if let m = main { UnregisterEventHotKey(m); main = nil }
        guard let o = HotKeys.options.first(where: { $0.0 == label }) else { return label == "Off" }
        let status = RegisterEventHotKey(o.1, o.2, EventHotKeyID(signature: OSType(0x444b4c54), id: 1), GetApplicationEventTarget(), 0, &main)
        return status == noErr
    }

    func escapeActive(_ on: Bool) {
        if on, escape == nil {
            RegisterEventHotKey(UInt32(kVK_Escape), 0, EventHotKeyID(signature: OSType(0x444b4c54), id: 2), GetApplicationEventTarget(), 0, &escape)
        } else if !on, let e = escape { UnregisterEventHotKey(e); escape = nil }
    }
}
