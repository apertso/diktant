package app.diktant

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.os.Process
import java.io.Closeable
import java.io.File
import java.util.concurrent.Executors
import java.util.concurrent.Future
import kotlin.math.sqrt

internal object Native {
    init { System.loadLibrary("diktant") }
    external fun load(directory: ByteArray, threads: Int)
    external fun recognize(pcm: ShortArray): ByteArray
    external fun newVad(): Long
    external fun voiced(vad: Long, frame: ShortArray): Int
    external fun freeVad(vad: Long)
    external fun polish(path: ByteArray, prompt: ByteArray, request: Int): ByteArray?
    external fun nextEdit(): Int
}

internal object Engine {
    val speech = Executors.newSingleThreadExecutor()
    val editor = Executors.newSingleThreadExecutor()
    private var ready = false
    const val THREADS = 4

    // Called only on speech. A failed initialization can be retried.
    fun prepare(dir: File, threads: Int = THREADS) {
        if (ready) return
        Native.load(dir.path.toByteArray(), threads)
        Native.recognize(ShortArray(16000))
        ready = true
    }

    fun polish(dir: File, text: String, request: Int): String {
        val path = File(dir, "murmur-lfm3-1.7b-lfm3-r16-Q4_0.gguf")
        check(path.isFile)
        val raw = Native.polish(path.path.toByteArray(), Editing.prompt(text).toByteArray(), request)
        return raw?.decodeToString()?.trim().orEmpty()
    }
}

internal const val FRAME = 320
internal const val LIMIT = 300 * 50
internal data class Draft(val raw: String, val text: String, val segments: Int)

internal class Take(private val preview: (String) -> Unit = {}) : Closeable {
    private val vad = Native.newVad().also { check(it != 0L) }
    private val frames = ArrayList<ShortArray>(375)
    private val speech = ArrayList<Boolean>(375)
    private val jobs = mutableListOf<Future<String>>()
    private val partial = StringBuilder() // speech executor only
    private var quiet = 0

    fun add(frame: ShortArray) {
        require(frame.size == FRAME)
        val voiced = Native.voiced(vad, frame).also { check(it >= 0) } == 1
        frames.add(frame)
        speech.add(voiced)
        quiet = if (voiced) 0 else quiet + 1
        val size = frames.size
        when {
            quiet == size && size > 10 -> cut(size - 10)
            quiet >= 12 && size >= 150 -> cut(size - 6)
            size >= 375 -> {
                // Pick the middle of the quietest 120 ms in the last three seconds.
                val start = size - 150
                val energy = DoubleArray(150) { i ->
                    frames[start + i].sumOf { it.toLong() * it }.toDouble() / FRAME
                }
                val valley = (0..144).minBy { i -> (i until i + 6).sumOf { energy[it] } }
                cut(start + valley + 3)
            }
        }
    }

    private fun cut(end: Int) {
        if (speech.subList(0, end).count { it } >= 4) {
            val pcm = ShortArray(end * FRAME)
            for (i in 0 until end) frames[i].copyInto(pcm, i * FRAME)
            jobs += Engine.speech.submit<String> {
                val line = Native.recognize(pcm).decodeToString().trim()
                if (line.isNotEmpty()) {
                    if (partial.isNotEmpty()) partial.append(' ')
                    partial.append(line)
                    preview(partial.toString())
                }
                line
            }
        }
        frames.subList(0, end).clear()
        speech.subList(0, end).clear()
        quiet = minOf(quiet, frames.size)
    }

    fun finish(): Draft {
        cut(frames.size)
        val raw = jobs.map { it.get() }.filter { it.isNotBlank() }.joinToString(" ")
        return Draft(raw, Editing.clean(raw).ifBlank { raw }, jobs.size)
    }

    override fun close() {
        jobs.forEach { it.cancel(false) }
        Native.freeVad(vad)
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
