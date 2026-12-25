// swiftc macos/Sources/Update.swift macos/Tests/UpdateTests.swift -o target/update-tests && target/update-tests
import Foundation

@main
enum UpdateTests {
    static let files = FileManager.default

    /// A minimal ad-hoc signed app, like the ones a build without a certificate makes.
    static func app(_ dir: URL, _ version: String) throws -> URL {
        let app = dir.appendingPathComponent("Diktant.app")
        let macos = app.appendingPathComponent("Contents/MacOS")
        try files.createDirectory(at: macos, withIntermediateDirectories: true)
        try files.copyItem(at: URL(fileURLWithPath: CommandLine.arguments[0]), to: macos.appendingPathComponent("Diktant"))
        let info = ["CFBundleExecutable": "Diktant", "CFBundleIdentifier": "app.diktant.test", "CFBundleShortVersionString": version]
        try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
            .write(to: app.appendingPathComponent("Contents/Info.plist"))
        try run("/usr/bin/codesign", ["--force", "--options", "runtime", "--sign", "-", app.path])
        return app
    }

    static func version(_ app: URL) -> String? {
        NSDictionary(contentsOf: app.appendingPathComponent("Contents/Info.plist"))?["CFBundleShortVersionString"] as? String
    }

    static func fails(_ body: () throws -> Void) -> Bool {
        do { try body(); return false } catch { return true }
    }

    static func main() throws {
        let root = files.temporaryDirectory.appendingPathComponent("diktant update \(UUID().uuidString)")
        defer { try? files.removeItem(at: root) }
        let current = try app(root.appendingPathComponent("installed"), "1.0.0")
        let new = try app(root.appendingPathComponent("download"), "1.0.1")
        let team = try teamID(current)
        precondition(team == nil)
        try verifySigner(of: new, replacing: current)

        // A changed file breaks the signature.
        let broken = try app(root.appendingPathComponent("broken"), "1.0.1")
        try Data("changed".utf8).write(to: broken.appendingPathComponent("Contents/Info.plist"))
        precondition(fails { try verifySigner(of: broken, replacing: current) })

        // An unreadable signature on either side is an error, never an ad-hoc app.
        let missing = root.appendingPathComponent("missing.app")
        precondition(fails { try verifySigner(of: new, replacing: missing) })
        precondition(fails { try verifySigner(of: missing, replacing: current) })

        // An app signed by a team refuses an ad-hoc update.
        let xcode = URL(fileURLWithPath: "/Applications/Xcode.app").resolvingSymlinksInPath()
        if let signed = try? teamID(xcode) {
            precondition(fails { try verifySigner(of: new, replacing: xcode) })
            print("Checked against team \(signed)")
        } else {
            print("Skipped the team check: no team-signed Xcode here")
        }

        // A failed swap keeps the installed app. A good one replaces it.
        try run("/bin/sh", ["-c", swapScript(current: current.path, new: missing.path)])
        precondition(version(current) == "1.0.0")
        try run("/bin/sh", ["-c", swapScript(current: current.path, new: new.path)])
        precondition(version(current) == "1.0.1")
        precondition(!files.fileExists(atPath: current.path + ".old") && !files.fileExists(atPath: new.path))
        try run("/usr/bin/codesign", ["--verify", "--deep", "--strict", current.path])
        print("Update checks passed")
    }
}
