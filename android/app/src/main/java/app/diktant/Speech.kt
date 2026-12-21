package app.diktant

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.os.Process
import android.os.SystemClock
import java.io.Closeable
import java.io.File
import java.util.concurrent.Executors
import kotlin.math.sqrt
import uniffi.diktant_core.CancelToken
import uniffi.diktant_core.Dictation
import uniffi.diktant_core.ProgressListener
import uniffi.diktant_core.TextListener
import uniffi.diktant_core.applyDictionary
import uniffi.diktant_core.editText
import uniffi.diktant_core.modelStatus
import uniffi.diktant_core.prepareModels
import uniffi.diktant_core.Engine as CoreEngine

/** Local Polish (llama.cpp). Speech runs in the shared Rust core. */
internal object Native {
    init { System.loadLibrary("diktant") }
    external fun polish(path: ByteArray, prompt: ByteArray, request: Int): ByteArray?
    external fun nextEdit(): Int
}

internal class ModelMissing(val bytes: Long) : Exception("Speech model missing")

internal object Engine {
    val speech = Executors.newSingleThreadExecutor()
    val editor = Executors.newSingleThreadExecutor()
    @Volatile var core: CoreEngine? = null
        private set
    const val THREADS = 4
    const val MURMUR = "murmur-lfm3-1.7b-lfm3-r16-Q4_0.gguf"

    // Called only on speech. A failed initialization can be retried.
    // USB-provisioned files in filesDir are verified and test-run once.
    fun prepare(dir: File, threads: Int = THREADS) {
        if (core != null) return
        android.system.Os.setenv("RTEN_NUM_THREADS", threads.toString(), true)
        val status = modelStatus(dir.path)
        if (!status.ready) {
            if (status.missingBytes > 0UL) throw ModelMissing(status.missingBytes.toLong())
            prepareModels(dir.path, emptyList(), object : ProgressListener {
                override fun onProgress(done: ULong, total: ULong) {}
            }, CancelToken())
        }
        core = CoreEngine(dir.path)
    }

    fun polish(dir: File, text: String, request: Int): String {
        val path = File(dir, MURMUR)
        check(path.isFile)
        val raw = Native.polish(path.path.toByteArray(), Editing.prompt(text).toByteArray(), request)
        return raw?.decodeToString()?.trim().orEmpty()
    }
}

internal const val FRAME = 320
internal const val LIMIT = 300 * 50
/** [audio] is set only when Azure failed and GigaAM transcribed the recording instead. */
internal class Draft(val raw: String, val text: String, val segments: Int, val issue: String, val audio: List<ShortArray>? = null)

// Groq must answer within the one-second target from Stop, recognition included.
private const val GROQ_BUDGET_MS = 940L

/**
 * One take on the shared core segmenter. Capture may start before the model
 * has loaded; frames wait in memory until the engine is ready.
 */
internal class Take(private val recognition: Recognition? = null, private val preview: (String) -> Unit = {}) : Closeable {
    private val configured = recognition?.configured == true
    private val azure = recognition?.credentials()
    private var dictation: Dictation? = null
    private val waiting = ArrayList<ShortArray>()
    private val audio = ArrayList<ShortArray>()
    private val listener = object : TextListener { override fun onText(text: String) = preview(text) }

    private fun open(): Dictation? {
        dictation?.let { return it }
        val engine = Engine.core ?: return null
        return Dictation(engine, listener).also { d ->
            dictation = d
            azure?.let { (name, key) -> d.useAzure(name, key) }
            waiting.forEach { d.add(it.asList()) }
            waiting.clear()
        }
    }

    fun add(frame: ShortArray) {
        require(frame.size == FRAME)
        if (azure != null) audio.add(frame)
        val d = open()
        if (d == null) waiting.add(frame) else d.add(frame.asList())
    }

    fun finish(): Draft {
        val stopped = SystemClock.elapsedRealtime()
        val d = open() ?: error("Speech model unavailable")
        val t = d.finish()
        val raw = t.text.trim()
        val issues = arrayListOf(if (configured && azure == null) "Check Azure key · Used GigaAM" else t.recognitionIssue)
        var text = Editing.clean(raw).ifBlank { raw }
        if (raw.isNotEmpty() && recognition?.cleanup == true) {
            val left = GROQ_BUDGET_MS - (SystemClock.elapsedRealtime() - stopped)
            // Zero means "no deadline" to the core.
            val edited = editText(raw, "groq", recognition.groqKey, maxOf(1L, left).toULong())
            if (edited.issue.isEmpty()) text = edited.text else issues.add("Kept draft · ${edited.issue}")
        }
        return Draft(raw, applyDictionary(text, recognition?.dictionary.orEmpty()), t.segments.toInt(),
            issues.filter { it.isNotEmpty() }.joinToString(" · "),
            audio.toList().takeIf { azure != null && t.recognitionIssue.isNotEmpty() })
    }

    override fun close() {
        dictation?.let { it.cancel(); it.close() }
        dictation = null
        waiting.clear()
        audio.clear()
    }
}

internal class Capture {
    @Volatile var stopped = false
    @Volatile var cancelled = false
    @Volatile var count = 0
    @Volatile var peak = 0.0

    @SuppressLint("MissingPermission")
    fun read(take: Take, started: () -> Unit, level: (Double) -> Unit) {
        val mono = AudioFormat.CHANNEL_IN_MONO
        val format = AudioFormat.ENCODING_PCM_16BIT
        val min = AudioRecord.getMinBufferSize(16000, mono, format)
        check(min > 0)
        val record = AudioRecord(MediaRecorder.AudioSource.VOICE_RECOGNITION,
            16000, mono, format, maxOf(min * 2, 16000))
        try {
            check(record.state == AudioRecord.STATE_INITIALIZED)
            Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO)
            record.startRecording()
            check(record.recordingState == AudioRecord.RECORDSTATE_RECORDING)
            started()
            while (!cancelled && !stopped && count < LIMIT) {
                val frame = ShortArray(FRAME)
                var pos = 0
                while (pos < FRAME) {
                    val n = record.read(frame, pos, FRAME - pos, AudioRecord.READ_BLOCKING)
                    check(n > 0)
                    pos += n
                }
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
