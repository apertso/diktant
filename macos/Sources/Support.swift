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

/// Generic passwords in the login keychain.
enum Keychain {
    static let service = "Diktant"

    static func read(_ account: String) -> String? {
        try? saved(account)
    }

    // A locked Keychain must never look like an explicit deletion during sync.
    static func saved(_ account: String) throws -> String? {
        let q: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service,
                                kSecAttrAccount as String: account, kSecReturnData as String: true, kSecMatchLimit as String: kSecMatchLimitOne]
        var out: CFTypeRef?
        var status = SecItemCopyMatching(q as CFDictionary, &out)
        if status == errSecItemNotFound {
            // Migrate the service in place, keeping the key material in Keychain.
            let old = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: Paths.legacyName,
                       kSecAttrAccount as String: account] as [String: Any]
            let moved = SecItemUpdate(old as CFDictionary, [kSecAttrService as String: service] as CFDictionary)
            if moved == errSecItemNotFound { return nil }
            guard moved == errSecSuccess else { throw Failure("Couldn’t migrate Keychain. Unlock it and try again.") }
            status = SecItemCopyMatching(q as CFDictionary, &out)
        }
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess, let d = out as? Data, let value = String(data: d, encoding: .utf8), !value.isEmpty else {
            throw Failure("Couldn’t read Keychain. Unlock it and try again.")
        }
        return value
    }

    @discardableResult static func write(_ account: String, _ value: String) -> Bool {
        var q: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service,
                                kSecAttrAccount as String: account]
        let data = [kSecValueData as String: Data(value.utf8)]
        let result = SecItemUpdate(q as CFDictionary, data as CFDictionary)
        if result != errSecItemNotFound { return result == errSecSuccess }
        q[kSecValueData as String] = Data(value.utf8)
        q[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        return SecItemAdd(q as CFDictionary, nil) == errSecSuccess
    }

    @discardableResult static func delete(_ account: String) -> Bool {
        let q: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: account]
        var old = q
        old[kSecAttrService as String] = Paths.legacyName
        let removed = SecItemDelete(old as CFDictionary)
        guard removed == errSecSuccess || removed == errSecItemNotFound else { return false }
        let result = SecItemDelete(q as CFDictionary)
        return result == errSecSuccess || result == errSecItemNotFound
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
