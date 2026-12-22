package app.diktant

import android.content.Context
import android.media.MediaDataSource
import android.media.MediaPlayer
import uniffi.diktant_core.Cue
import uniffi.diktant_core.Recording
import uniffi.diktant_core.cueWav

/** Main-thread audio shared by Home and the floating mic. No temporary files. */
internal object Sounds {
    private var player: MediaPlayer? = null
    private var playingRecording = false
    private var capture: Capture? = null

    fun begin(context: Context): Capture? {
        if (capture != null) return null
        stop()
        return Capture(Recognition(context).sounds).also { capture = it }
    }

    fun end(current: Capture) {
        if (current === capture) capture = null
    }

    fun problem(context: Context) {
        if (Recognition(context).sounds) cue(Cue.PROBLEM)
    }

    fun cue(cue: Cue) = play(cueWav(cue)) {}

    fun play(recording: Recording, notice: (String) -> Unit) {
        if (capture != null) return notice("Finish dictating first")
        play(recording.wav()) { notice("Couldn’t play recording") }
        playingRecording = player != null
    }

    fun stopPlayback() { if (playingRecording) stop() }

    fun stop() {
        player?.release()
        player = null
        playingRecording = false
    }

    private fun play(bytes: ByteArray, failed: () -> Unit) {
        stop()
        runCatching {
            val sound = MediaPlayer()
            player = sound
            sound.setDataSource(object : MediaDataSource() {
                override fun getSize() = bytes.size.toLong()
                override fun readAt(position: Long, buffer: ByteArray, offset: Int, size: Int): Int {
                    if (position !in 0L until getSize()) return -1
                    val start = position.toInt()
                    val count = minOf(size, bytes.size - start)
                    bytes.copyInto(buffer, offset, start, start + count)
                    return count
                }
                override fun close() {}
            })
            sound.setOnPreparedListener { if (player === it) it.start() }
            sound.setOnCompletionListener { if (player === it) stop() }
            sound.setOnErrorListener { source, _, _ ->
                if (player === source) { stop(); failed() }
                true
            }
            sound.prepareAsync()
        }.onFailure { stop(); failed() }
    }
}
