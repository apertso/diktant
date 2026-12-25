package app.diktant

import android.os.Handler
import android.os.Looper
import uniffi.diktant_core.Recording

/** One dictation. The raw transcript stays available next to any edited text. */
internal class Entry(var raw: String, var text: String, var issue: String, var audio: Recording?, var retryAzure: Boolean) {
    val time = System.currentTimeMillis()
    /** Text before Polish. */
    var before: String? = null
    /** An edit that arrived after the text was inserted. */
    var suggestion: String? = null
    val failed get() = text.isEmpty()

    fun forgetAudio() {
        audio?.close()
        audio = null
        retryAzure = false
    }
}

/** Recent dictations from the recorder and the floating mic. Main thread only, never written to disk. */
internal object History {
    val items = ArrayList<Entry>()
    var changed: (() -> Unit)? = null

    fun add(draft: Draft, deliveryIssue: String? = null): Entry {
        // The last failed request can still be retried after a successful dictation.
        if (draft.retryAzure) {
            items.filter { it.failed }.forEach { it.forgetAudio() }
            items.removeAll { it.failed }
        }
        if (draft.text.isNotEmpty()) items.filterNot { it.failed }.forEach { it.forgetAudio() }
        val issue = listOfNotNull(deliveryIssue?.let { "Not inserted · $it" }, draft.issue.takeIf { it.isNotEmpty() })
            .joinToString(" · ")
        val entry = Entry(draft.raw, draft.text, issue, draft.audio, draft.retryAzure)
        items.add(0, entry)
        while (items.size > 40) items.removeAt(items.lastIndex).forgetAudio()
        changed?.invoke()
        await(entry, draft)
        return entry
    }

    fun retried(entry: Entry, draft: Draft) {
        if (entry !in items) { draft.audio?.close(); return }
        if (entry.failed) {
            items.remove(entry)
            entry.forgetAudio()
            add(draft)
            return
        }
        draft.audio?.close() // The original recording is already attached to this row.
        update(entry) {
            raw = draft.raw
            text = draft.text
            issue = draft.issue
            retryAzure = false
            before = null
            suggestion = null
        }
        await(entry, draft)
    }

    /** Shows a late edit next to the text it belongs to. It never replaces that text. */
    fun await(entry: Entry, draft: Draft) {
        val late = draft.late ?: return
        val original = draft.raw
        val inserted = draft.text
        Engine.cloud.execute {
            val edit = runCatching { late.get() }.getOrNull() ?: return@execute
            if (!edit.changed || edit.issue.isNotEmpty() || edit.text == inserted) return@execute
            Handler(Looper.getMainLooper()).post {
                if (entry in items && entry.raw == original && entry.text == inserted) update(entry) { suggestion = edit.text }
            }
        }
    }

    fun update(entry: Entry, block: Entry.() -> Unit) {
        entry.block()
        changed?.invoke()
    }

    fun remove(entry: Entry) {
        if (entry.audio != null) Sounds.stopPlayback()
        entry.forgetAudio()
        items.remove(entry)
        changed?.invoke()
    }

    fun clear() {
        Sounds.stopPlayback()
        items.forEach { it.forgetAudio() }
        items.clear()
        changed?.invoke()
    }
}
