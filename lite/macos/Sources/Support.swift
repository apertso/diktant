import AppKit
import Carbon.HIToolbox
import Security

/// Human-readable text for core errors (CoreError.Failed carries the message).
func describe(_ error: Error) -> String {
    switch error {
    case CoreError.Failed(let reason): return reason
    case CoreError.Cancelled: return "Cancelled"
    default: return error.localizedDescription
    }
}

enum Paths {
    static let support: URL = {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        return base.appendingPathComponent("Diktant Lite", isDirectory: true)
    }()
    static var models: URL { support.appendingPathComponent("models", isDirectory: true) }
    static var caches: URL {
        FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0].appendingPathComponent("Diktant Lite", isDirectory: true)
    }
}

/// Generic passwords in the login keychain. Separate from any other Diktant app.
enum Keychain {
    static let service = "Diktant Lite"

    static func read(_ account: String) -> String? {
        let q: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service,
                                kSecAttrAccount as String: account, kSecReturnData as String: true, kSecMatchLimit as String: kSecMatchLimitOne]
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let d = out as? Data else { return nil }
        return String(data: d, encoding: .utf8)
    }

    @discardableResult static func write(_ account: String, _ value: String) -> Bool {
        delete(account)
        let q: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service,
                                kSecAttrAccount as String: account, kSecValueData as String: Data(value.utf8),
                                kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly]
        return SecItemAdd(q as CFDictionary, nil) == errSecSuccess
    }

    static func delete(_ account: String) {
        let q: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: account]
        SecItemDelete(q as CFDictionary)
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
    var azureResource: String?
    var editor = "raw"
    var bar = true
    var checkUpdates = true
    var dictionary: [String: String] = [:]
    var relay = ""
    var syncGroq = false
    var skippedBuild: UInt32 = 0

    static let url = Paths.support.appendingPathComponent("settings.json")

    static func load() -> Settings {
        guard let d = try? Data(contentsOf: url), let s = try? JSONDecoder().decode(Settings.self, from: d) else { return Settings() }
        return s
    }

    func save() {
        try? FileManager.default.createDirectory(at: Paths.support, withIntermediateDirectories: true)
        if let d = try? JSONEncoder().encode(self) { try? d.write(to: Settings.url, options: .atomic) }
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
