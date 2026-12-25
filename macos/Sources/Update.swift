import Foundation

struct Failure: LocalizedError {
    let errorDescription: String?
    init(_ s: String) { errorDescription = s }
}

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

/// The Apple developer team that signed an app, or nil for an ad-hoc signature.
/// An unreadable signature throws, so it can never pass for an ad-hoc one.
func teamID(_ app: URL) throws -> String? {
    let out = try run("/usr/bin/codesign", ["-dv", "--verbose=2", app.path])
    let key = "TeamIdentifier="
    guard let line = out.split(separator: "\n").first(where: { $0.hasPrefix(key) }) else { throw Failure("Update signature unreadable") }
    let team = String(line.dropFirst(key.count))
    return team == "not set" ? nil : team
}

/// Call only after the core has verified the signed metadata and the archive hash.
/// An ad-hoc signed app has no team to compare, so those checks vouch for its update.
/// An app signed by a team accepts updates from that team alone.
func verifySigner(of new: URL, replacing current: URL) throws {
    if let team = try teamID(current), try teamID(new) != team { throw Failure("Update signature does not match") }
    try run("/usr/bin/codesign", ["--verify", "--deep", "--strict", new.path])
}

/// Shell commands that put the new app in place, or restore the current one.
func swapScript(current: String, new: String) -> String {
    "rm -rf \"\(current).old\"; if mv \"\(current)\" \"\(current).old\"; then " +
        "if mv \"\(new)\" \"\(current)\"; then rm -rf \"\(current).old\"; else mv \"\(current).old\" \"\(current)\"; fi; fi"
}
