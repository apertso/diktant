package app.diktant

/** A take can outlive an input session. Only the live editor receives the result. */
internal class DictationTarget {
    private var active = false

    fun begin(writable: Boolean): Boolean {
        if (!writable || active) return false
        active = true
        return true
    }

    fun cancel() {
        active = false
    }

    /** Consume the take before calling the live connection, even if the app throws. */
    fun finish(text: String, writable: Boolean, insert: ((String) -> Unit)?): String? {
        if (!active) return "No active dictation"
        active = false
        if (!writable) return "No writable text field in focus"
        if (text.isBlank()) return "No text to insert"
        if (insert == null) return "Input connection unavailable"
        return runCatching { insert(text) }.exceptionOrNull()?.let { "Could not send text" }
    }
}
