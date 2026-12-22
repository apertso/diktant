import Foundation

/// The core keeps a single copy of each recording for playback, export and Azure retry.
final class Take: @unchecked Sendable {
    let dictation: Dictation
    let azure: Bool
    let sounds: Bool

    init(engine: Engine?, azure login: (resource: String, key: String)?, sounds: Bool = false) {
        self.sounds = sounds
        dictation = Dictation(engine: engine, listener: nil)
        azure = login != nil
        if let login { dictation.useAzure(resource: login.resource, key: login.key) }
    }

    /// Returns the meter level.
    func add(_ frame: [Int16]) -> Float {
        return dictation.add(pcm: frame)
    }
}

/// A recording that Azure did not transcribe. Only the latest one is kept, and only in memory.
struct FailedAudio {
    let audio: Recording
    let reason: String
    var length: String {
        let seconds = audio.seconds()
        return String(format: "%d:%02d", seconds / 60, seconds % 60)
    }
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
    var audio: Recording?
    var retryAzure = false
}

/// Editing and dictionary choices at the moment recording stopped.
struct Cleanup {
    let editor: String
    let dictionary: [String: String]
    let stopped: DispatchTime

    struct Result {
        let original: String
        let text: String
        /// Why Azure was not used.
        let recognition: String
        /// Why the text was not edited.
        let issue: String
        let late: LateEdit?
    }

    /// Runs off the main thread. Recognition counts towards the deadline.
    func run(_ transcript: Transcript) -> Result {
        let original = transcript.text
        let draft = applyDictionary(text: original, dictionary: dictionary)
        func result(_ text: String, _ issue: String, _ late: LateEdit? = nil) -> Result {
            Result(original: original, text: text, recognition: transcript.recognitionIssue, issue: issue, late: late)
        }
        guard editor != "raw", !original.isEmpty else { return result(draft, "") }
        let groq = editor == "groq"
        let edit = LateEdit(self, original, limit: groq ? 3000 : 20000)
        let budget = groq ? Int(groqBudgetMs(text: original)) : 8000
        guard let reply = edit.wait(until: stopped + .milliseconds(budget)) else {
            return result(draft, "Kept draft · edit missed deadline", edit)
        }
        return reply.issue.isEmpty ? result(reply.text, "") : result(draft, "Kept draft · \(reply.issue)")
    }
}

/// An edit in progress. After its deadline it can only become a suggestion.
final class LateEdit: @unchecked Sendable {
    private let done = DispatchGroup()
    private var finished = DispatchTime.distantFuture
    private var reply = EditResult(text: "", issue: "editor unavailable", changed: false)

    init(_ cleanup: Cleanup, _ text: String, limit: UInt64) {
        done.enter()
        DispatchQueue.global(qos: .userInitiated).async {
            let key = cleanup.editor == "groq" ? Keychain.groq()?.key : nil
            var edited = editText(text: text, editor: cleanup.editor, key: key, deadlineMs: limit)
            edited.text = applyDictionary(text: edited.text, dictionary: cleanup.dictionary)
            self.reply = edited
            self.finished = .now()
            self.done.leave()
        }
    }

    func wait(until deadline: DispatchTime) -> EditResult? {
        done.wait(timeout: deadline) == .success && finished <= deadline ? reply : nil
    }

    /// Runs block with the text once the edit arrives. Rejected and unchanged edits are dropped.
    func suggest(unless current: String, _ block: @escaping (String) -> Void) {
        DispatchQueue.global(qos: .utility).async {
            self.done.wait()
            if self.reply.issue.isEmpty, self.reply.changed, self.reply.text != current { block(self.reply.text) }
        }
    }
}
