package app.diktant

/** Snapshot only the editor metadata needed to recognise a restarted input session. */
internal data class InputField(val app: String, val id: Int, val name: String?, val type: Int,
                               val start: Int, val end: Int) {
    fun issue(current: InputField?): String? = when {
        current == null -> "No writable text field in focus"
        app != current.app -> "App changed"
        id != current.id || name != current.name || type != current.type -> "Text field changed"
        start != current.start || end != current.end -> "Cursor moved"
        else -> null
    }
}

/** Only an explicit restart can keep the same session. Different fields may share every ID. */
internal class DictationTarget {
    private var field: InputField? = null
    private var blocked: String? = "No active dictation"

    fun focus(next: InputField?, restarting: Boolean = false): Boolean {
        val same = restarting && next != null && field == next
        if (!same && blocked == null) blocked = field?.issue(next) ?: "Text field changed"
        field = next
        return same
    }

    fun begin(current: InputField?): Boolean {
        if (current == null || current != field || blocked == null) return false
        blocked = null
        return true
    }

    fun cancel(reason: String = "Dictation cancelled") {
        if (blocked == null) blocked = reason
    }

    /** Consume the take before calling the live connection, even if the app throws. */
    fun finish(text: String, current: InputField?, insert: ((String) -> Unit)?): String? {
        blocked?.let { return it }
        blocked = "No active dictation"
        val original = field ?: return "No text field at start"
        original.issue(current)?.let { return it }
        if (text.isBlank()) return "No text to insert"
        if (insert == null) return "Input connection unavailable"
        return runCatching { insert(text) }.exceptionOrNull()?.let { "Could not send text" }
    }
}
