import Foundation

/// One recording. The audio is kept until Azure has answered, so a failed request can be sent again.
final class Take: @unchecked Sendable {
    let dictation: Dictation
    let azure: Bool
    private(set) var audio: [Int16] = []

    init(engine: Engine?, azure login: (resource: String, key: String)?) {
        dictation = Dictation(engine: engine, listener: nil)
        azure = login != nil
        if let login { dictation.useAzure(resource: login.resource, key: login.key) }
    }

    /// Returns the meter level.
    func add(_ frame: [Int16]) -> Float {
        if azure { audio.append(contentsOf: frame) }
        return dictation.add(pcm: frame)
    }
}

/// A recording that Azure did not transcribe. Only the latest one is kept, and only in memory.
struct FailedAudio {
    let pcm: [Int16]
    let reason: String
    var length: String { String(format: "%d:%02d", pcm.count / 16000 / 60, pcm.count / 16000 % 60) }
}

/// One dictation. The original transcript stays available next to any edited text.
struct Dictated: Identifiable {
    let id = UUID()
    let time = Date()
    var original: String
    var text: String
    var issue: String
    /// An edit that arrived after the text was inserted.
    var suggestion: String?
    /// Set only when Azure failed and the offline model transcribed the recording instead.
    var audio: [Int16]?
}

/// Editing and dictionary choices at the moment recording stopped.
struct Cleanup {
    let editor: String
    let key: String?
    let dictionary: [String: String]
    let stopped: Date

    struct Result {
        let original: String
        let text: String
        /// Why Azure was not used.
        let recognition: String
        /// Why the text was not edited.
        let issue: String
        let late: LateEdit?
    }

    /// Runs off the main thread. Groq must answer within 940 ms of Stop, recognition included.
    func run(_ transcript: Transcript) -> Result {
        let original = transcript.text
        let draft = applyDictionary(text: original, dictionary: dictionary)
        func result(_ text: String, _ issue: String, _ late: LateEdit? = nil) -> Result {
            Result(original: original, text: text, recognition: transcript.recognitionIssue, issue: issue, late: late)
        }
        guard editor != "raw", !original.isEmpty else { return result(draft, "") }
        let groq = editor == "groq"
        let edit = LateEdit(self, original, limit: groq ? 3000 : 20000)
        guard let reply = edit.wait(until: stopped.addingTimeInterval(groq ? 0.94 : 8)) else {
            return result(draft, "Kept draft · edit missed deadline", edit)
        }
        return reply.issue.isEmpty ? result(reply.text, "") : result(draft, "Kept draft · \(reply.issue)")
    }
}

/// An edit in progress. After its deadline it can only become a suggestion.
final class LateEdit: @unchecked Sendable {
    private let done = DispatchSemaphore(value: 0)
    private var reply = EditResult(text: "", issue: "editor unavailable", changed: false)

    init(_ cleanup: Cleanup, _ text: String, limit: UInt64) {
        DispatchQueue.global(qos: .userInitiated).async {
            var edited = editText(text: text, editor: cleanup.editor, key: cleanup.key, deadlineMs: limit)
            edited.text = applyDictionary(text: edited.text, dictionary: cleanup.dictionary)
            self.reply = edited
            self.done.signal()
        }
    }

    func wait(until deadline: Date) -> EditResult? {
        done.wait(timeout: .now() + max(0, deadline.timeIntervalSinceNow)) == .success ? reply : nil
    }

    /// Runs block with the text once the edit arrives. Rejected and unchanged edits are dropped.
    func suggest(unless current: String, _ block: @escaping (String) -> Void) {
        DispatchQueue.global(qos: .utility).async {
            self.done.wait()
            if self.reply.issue.isEmpty, self.reply.text != current { block(self.reply.text) }
        }
    }
}
