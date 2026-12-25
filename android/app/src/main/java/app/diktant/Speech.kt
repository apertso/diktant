package app.diktant

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.os.Process
import android.os.SystemClock
import java.io.Closeable
import java.io.File
import java.util.concurrent.ExecutionException
import java.util.concurrent.Executors
import java.util.concurrent.Future
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException
import kotlin.math.sqrt
import uniffi.diktant_core.CancelToken
import uniffi.diktant_core.Dictation
import uniffi.diktant_core.ProgressListener
import uniffi.diktant_core.Recording
import uniffi.diktant_core.Cue
import uniffi.diktant_core.groqBudgetMs
import uniffi.diktant_core.TextListener
import uniffi.diktant_core.applyDictionary
import uniffi.diktant_core.editText
import uniffi.diktant_core.modelStatus
import uniffi.diktant_core.prepareModels
import uniffi.diktant_core.warmGroq
import uniffi.diktant_core.Engine as CoreEngine

/** Local Polish (llama.cpp). Speech runs in the shared Rust core. */
internal object Native {
    init { System.loadLibrary("diktant") }
    external fun polish(path: ByteArray, prompt: ByteArray, request: Int): ByteArray?
    external fun supported(): Boolean
    external fun warm(path: ByteArray)
    external fun nextEdit(): Int
}

internal class ModelMissing(val bytes: Long) : Exception("Speech model missing")

internal object Engine {
    val speech = Executors.newSingleThreadExecutor()
    val editor = Executors.newSingleThreadExecutor()
    // Cloud edits may outlive their dictation, so they never hold up the next one.
    val cloud = Executors.newCachedThreadPool()
    @Volatile var core: CoreEngine? = null
        private set
    private var loadedCohere = false
    const val THREADS = 4
    const val MURMUR = "murmur-lfm3-1.7b-lfm3-r16-Q4_0.gguf"

    // Called only on speech. A failed initialization can be retried.
    // USB-provisioned files in filesDir are verified and test-run once.
    fun prepare(dir: File, threads: Int = THREADS, cohere: Boolean = false) {
        if (core != null && loadedCohere == cohere) return
        core?.close()
        core = null
        loadedCohere = cohere
        android.system.Os.setenv("RTEN_NUM_THREADS", threads.toString(), true)
        if (cohere) {
            val state = uniffi.diktant_core.cohereStatus(dir.path)
            if (!state.ready) throw ModelMissing(state.missingBytes.toLong())
            core = uniffi.diktant_core.loadCohere(dir.path)
            return
        }
        val status = modelStatus(dir.path)
        if (!status.ready) {
            if (status.missingBytes > 0UL) throw ModelMissing(status.missingBytes.toLong())
            prepareModels(dir.path, emptyList(), object : ProgressListener {
                override fun onProgress(done: ULong, total: ULong) {}
            }, CancelToken())
        }
        core = CoreEngine(dir.path)
    }

    /** Whether this phone's processor can run the cleanup model. */
    val local by lazy { Native.supported() }

    fun polish(dir: File, text: String, request: Int): String {
        val path = File(dir, MURMUR)
        check(path.isFile)
        val raw = Native.polish(path.path.toByteArray(), Editing.prompt(text).toByteArray(), request)
        return raw?.decodeToString()?.trim().orEmpty()
    }
}

internal const val FRAME = 320
internal const val LIMIT = 300 * 50
/**
 * [retryAzure] is set only when Azure failed. An offline take must never acquire a cloud retry.
 * [late] is an edit that missed its deadline. It can only become a suggestion.
 */
internal class Draft(val raw: String, val text: String, val segments: Int, val issue: String,
                     val audio: Recording? = null, val late: Future<Edit>? = null, val retryAzure: Boolean = false)

/** An edit with the dictionary applied. [issue] says why the draft was kept. */
internal class Edit(val text: String, val issue: String = "", val changed: Boolean = true) {
    val finished = SystemClock.elapsedRealtime()
}

private const val GROQ_REVIEW_MS = 3000L
// The on-phone model needs 1.4 seconds for a short message. Never hold the text much longer.
private const val LOCAL_BUDGET_MS = 4000L

/**
 * One take on the shared core segmenter. Capture may start before the model
 * has loaded; frames wait in memory until the engine is ready.
 */
internal class Take(private val recognition: Recognition? = null, private val preview: (String) -> Unit = {}) : Closeable {
    private val configured = recognition?.configured == true
    private val credentials = if (configured) recognition?.prepareCredentials() else null
    private val azure by lazy(LazyThreadSafetyMode.NONE) { credentials?.get() }
    private var dictation: Dictation? = null
    private val waiting = ArrayList<ShortArray>()
    private val cleanup = recognition?.cleanup.orEmpty()
    private val listener = object : TextListener { override fun onText(text: String) = preview(text) }

    init {
        // Prepare the editor while the user is still speaking.
        if (cleanup == "groq") Engine.cloud.execute { warmGroq() }
        if (cleanup == "ollama") Engine.editor.execute { Native.warm(recognition!!.local.path.toByteArray()) }
    }

    private fun open(): Dictation? {
        dictation?.let { return it }
        return start(Engine.core ?: return null)
    }

    // Azure needs no engine. The offline model then only covers for it when it is available.
    private fun start(engine: CoreEngine?): Dictation {
        return Dictation(engine, listener).also { d ->
            dictation = d
            azure?.let { (name, key) -> d.useAzure(name, key) }
            waiting.forEach { d.add(it.asList()) }
            waiting.clear()
        }
    }

    fun add(frame: ShortArray) {
        require(frame.size == FRAME)
        val d = open()
        if (d == null) waiting.add(frame) else d.add(frame.asList())
    }

    fun finish(stopped: Long = SystemClock.elapsedRealtime(), filterCue: Boolean = false, replay: Recording? = null): Draft {
        var failed = ""
        val d = open() ?: if (azure != null) start(null) else error("Speech model unavailable")
        if (replay != null) {
            check(azure != null)
            d.replay(replay)
        }
        val t = try {
            d.finish(filterCue)
        } catch (e: uniffi.diktant_core.CoreException.Failed) {
            if (azure == null) throw e
            failed = e.reason
            val audio = d.recording() ?: throw e
            val fallback = offline(audio) ?: return Draft("", "", 0, failed, audio, retryAzure = true)
            audio.close()
            fallback
        }
        val raw = t.text.trim()
        val issues = arrayListOf(when {
            configured && azure == null -> "Check Azure key · Used offline model"
            failed.isNotEmpty() -> "$failed · Used offline model"
            else -> t.recognitionIssue
        })
        val missed = azure != null && issues[0].isNotEmpty()
        val words = recognition?.dictionary.orEmpty()
        var text = applyDictionary(if (cleanup == "groq") raw else Editing.clean(raw).ifBlank { raw }, words)
        var late: Future<Edit>? = null
        if (raw.isNotEmpty()) edit(raw, words)?.let { (job, budget) ->
            val left = budget - (SystemClock.elapsedRealtime() - stopped)
            try {
                val edit = job.get(maxOf(0L, left), TimeUnit.MILLISECONDS)
                if (edit.finished > stopped + budget) throw TimeoutException()
                if (edit.issue.isEmpty()) text = edit.text else issues.add("Kept draft · ${edit.issue}")
            } catch (_: TimeoutException) {
                late = job
                issues.add("Kept draft · edit missed deadline")
            } catch (_: ExecutionException) { issues.add("Kept draft · editor unavailable") }
        }
        return Draft(raw, text, t.segments.toInt(), issues.filter { it.isNotEmpty() }.joinToString(" · "),
            if (raw.isNotEmpty() || missed) d.recording() else null, late, missed)
    }

    /** The model may have finished loading while Azure was failing. */
    private fun offline(audio: Recording): uniffi.diktant_core.Transcript? {
        runCatching { Engine.speech.submit {}.get() }
        val engine = Engine.core ?: return null
        return Dictation(engine, listener).use { d ->
            d.replay(audio)
            d.finish(false)
        }
    }

    /** Starts the chosen editor and says how long the text may wait for it. */
    private fun edit(raw: String, words: Map<String, String>): Pair<Future<Edit>, Long>? = when (cleanup) {
        "groq" -> {
            val key = recognition?.groqKey
            Engine.cloud.submit<Edit> {
                val edited = editText(raw, "groq", key, GROQ_REVIEW_MS.toULong())
                Edit(applyDictionary(edited.text, words), edited.issue, edited.changed)
            } to groqBudgetMs(raw).toLong()
        }
        "ollama" -> {
            val source = Editing.clean(raw).ifBlank { raw }
            val dir = recognition!!.local.parentFile!!
            // A newer edit cancels this one.
            val request = Native.nextEdit()
            Engine.editor.submit<Edit> {
                if (source.length > 5000) return@submit Edit("", "long message")
                val reply = Engine.polish(dir, source, request)
                val edited = if (reply.isEmpty()) null else Editing.checked(source, reply)
                if (edited == null) Edit("", if (reply.isEmpty()) "cleanup cancelled" else "rewrite rejected")
                else Edit(applyDictionary(edited, words))
            } to LOCAL_BUDGET_MS
        }
        else -> null
    }

    override fun close() {
        dictation?.let { it.cancel(); it.close() }
        dictation = null
        waiting.clear()
    }
}

internal class Capture(private val sounds: Boolean) {
    @Volatile private var stopTime: Long? = null
    val stopped get() = stopTime != null
    @Volatile var cancelled = false
    @Volatile var count = 0
    @Volatile var peak = 0.0
    private var listening = false

    fun opened() {
        if (stopped || cancelled) return
        listening = true
        if (sounds) Sounds.cue(Cue.START)
    }

    fun stop() {
        if (stopped || cancelled) return
        stopTime = SystemClock.elapsedRealtime()
        if (listening && sounds) Sounds.cue(Cue.STOP)
    }

    fun finish(take: Take) = take.finish(stopTime ?: SystemClock.elapsedRealtime(), sounds)

    @SuppressLint("MissingPermission")
    fun read(take: Take, started: () -> Unit, level: (Double) -> Unit) {
        val mono = AudioFormat.CHANNEL_IN_MONO
        val format = AudioFormat.ENCODING_PCM_16BIT
        val min = AudioRecord.getMinBufferSize(16000, mono, format)
        check(min > 0)
        fun open(): AudioRecord {
            val record = AudioRecord(MediaRecorder.AudioSource.VOICE_RECOGNITION,
                16000, mono, format, maxOf(min * 2, 16000))
            try {
                check(record.state == AudioRecord.STATE_INITIALIZED)
                record.startRecording()
                check(record.recordingState == AudioRecord.RECORDSTATE_RECORDING)
                return record
            } catch (e: Exception) {
                record.release()
                throw e
            }
        }
        var record = open()
        try {
            Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO)
            var deadline = SystemClock.elapsedRealtime() + 300
            var reopened = false
            while (!cancelled && !stopped && count < LIMIT) {
                val frame = ShortArray(FRAME)
                var pos = 0
                while (pos < FRAME && !cancelled && !stopped) {
                    // A blocking first read can hang forever on a stale audio route.
                    val mode = if (count == 0) AudioRecord.READ_NON_BLOCKING else AudioRecord.READ_BLOCKING
                    val n = record.read(frame, pos, FRAME - pos, mode)
                    if (n <= 0 && count == 0) {
                        if (n < 0 || SystemClock.elapsedRealtime() >= deadline) {
                            check(!reopened)
                            record.release()
                            record = open()
                            pos = 0
                            reopened = true
                            deadline = SystemClock.elapsedRealtime() + 300
                        } else SystemClock.sleep(4)
                        continue
                    }
                    check(n > 0)
                    pos += n
                }
                if (pos == 0 || cancelled) break
                if (count == 0) started()
                val rms = sqrt(frame.sumOf { it.toDouble() * it } / FRAME)
                peak = maxOf(peak, rms)
                if (++count % 3 == 0) level(rms)
                take.add(frame)
            }
        } finally {
            if (record.recordingState == AudioRecord.RECORDSTATE_RECORDING) runCatching { record.stop() }
            record.release()
            Process.setThreadPriority(Process.THREAD_PRIORITY_DEFAULT)
        }
    }
}
