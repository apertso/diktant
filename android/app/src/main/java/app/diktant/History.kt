package app.diktant

import android.os.Handler
import android.os.Looper

/** One dictation. The raw transcript stays available next to any edited text. */
internal class Entry(var raw: String, var text: String, var issue: String, var audio: List<ShortArray>? = null) {
    val time = System.currentTimeMillis()
    /** Text before Polish. */
    var before: String? = null
    /** An edit that arrived after the text was inserted. */
    var suggestion: String? = null
    val failed get() = text.isEmpty()
}

/** Recent dictations from the recorder and the floating mic. Main thread only, never written to disk. */
internal object History {
    val items = ArrayList<Entry>()
    var changed: (() -> Unit)? = null

    fun add(draft: Draft): Entry {
        // Keep audio only for the latest recording that Azure could not transcribe.
        if (draft.audio != null) {
            items.forEach { it.audio = null }
            items.removeAll { it.failed }
        }
        val entry = Entry(draft.raw, draft.text, draft.issue, draft.audio)
        items.add(0, entry)
        while (items.size > 40) items.removeAt(items.lastIndex)
        changed?.invoke()
        await(entry, draft)
        return entry
    }

    /** Shows a late edit next to the text it belongs to. It never replaces that text. */
    fun await(entry: Entry, draft: Draft) {
        val late = draft.late ?: return
        Engine.cloud.execute {
            val edit = runCatching { late.get() }.getOrNull() ?: return@execute
            if (edit.issue.isNotEmpty() || edit.text == draft.text) return@execute
            Handler(Looper.getMainLooper()).post {
                if (entry in items && entry.raw == draft.raw) update(entry) { suggestion = edit.text }
            }
        }
    }

    fun update(entry: Entry, block: Entry.() -> Unit) {
        entry.block()
        changed?.invoke()
    }

    fun remove(entry: Entry) {
        items.remove(entry)
        changed?.invoke()
    }

    fun clear() {
        items.clear()
        changed?.invoke()
    }
}
