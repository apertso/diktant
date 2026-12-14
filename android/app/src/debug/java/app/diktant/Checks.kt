package app.diktant

import android.app.Activity
import android.app.Instrumentation
import android.content.ClipboardManager
import android.content.Intent
import android.os.Bundle
import android.os.SystemClock
import android.text.InputType
import android.view.MotionEvent
import android.view.View
import android.view.inputmethod.EditorInfo
import android.widget.EditText
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.FutureTask
import java.util.zip.ZipFile
import kotlin.math.min

/** Runs in the debug APK. Inputs are synthetic fixtures only, with no reference answers. */
class Checks : Instrumentation() {
    private lateinit var args: Bundle
    private lateinit var archive: ZipFile
    private lateinit var data: JSONObject
    private val report = JSONObject()
    private fun now() = SystemClock.elapsedRealtimeNanos() / 1_000_000
    private fun status(msg: String) = sendStatus(0, Bundle().apply { putString("stream", "\n$msg") })

    override fun onCreate(arguments: Bundle?) {
        super.onCreate(arguments)
        args = arguments ?: Bundle()
        start()
    }
    override fun onStart() {
        val file = File(targetContext.cacheDir,"checks.json")
        file.delete()
        try {
            ZipFile(File(targetContext.cacheDir,"cases.zip")).use {
                archive = it
                data = JSONObject(read("inputs.json").decodeToString())
                val group = args.getString("suite","batch")
                when (group) {
                    "floating" -> floating()
                    "ui", "mic" -> workflow(group == "mic")
                    "editor" -> editor()
                    "text" -> rules()
                    else -> audio(group)
                }
            }
            file.writeText(report.toString())
            finish(Activity.RESULT_OK,Bundle().apply { putString("stream","\nDiktant checks completed\n") })
        } catch (e: Throwable) {
            finish(Activity.RESULT_CANCELED,Bundle().apply { putString("stream","\n" + e.stackTraceToString()) })
        }
    }

    private fun read(key: String) = archive.getInputStream(archive.getEntry(key)).use { it.readBytes() }
    private fun rules() {
        val cold = now()
        for (name in listOf("text","guards")) {
            val cases = data.getJSONArray(name)
            val out = JSONObject()
            for (i in 0 until cases.length()) {
                val row = cases.getJSONArray(i)
                out.put(row.getString(0), if (name == "text") Editing.clean(row.getString(1))
                    else Editing.safe(row.getString(1), row.getString(2)))
            }
            report.put(name,out)
        }
        report.put("ms",now()-cold)
    }

    private fun frames(id: String): List<ShortArray> {
        val buf = ByteBuffer.wrap(read("$id.pcm")).order(ByteOrder.LITTLE_ENDIAN).asShortBuffer()
        return List((buf.remaining()+FRAME-1)/FRAME) {
            ShortArray(FRAME).also { buf.get(it,0,min(FRAME,buf.remaining())) }
        }
    }

    private fun audio(group: String) {
        val threads = args.getString("threads")?.toInt() ?: Engine.THREADS
        val cold = now()
        Engine.speech.submit { Engine.prepare(targetContext.filesDir,threads); Editing.clean("Warm.") }.get()
        report.put("load",now()-cold)
        val ids = data.getJSONArray("audio")
        val audio = JSONObject()
        val real = group == "realtime" || group == "long"
        val keys = when (group) {
            "smoke" -> listOf("ru-weekday")
            "long" -> listOf("long120")
            "five" -> listOf("long300")
            else -> List(ids.length()) { ids.getString(it) }
        }
        for (id in keys) {
            val pcm = frames(id)
            val start = now()
            Take().use { take ->
                pcm.forEachIndexed { index, frame ->
                    if (real) SystemClock.sleep(maxOf(0L,start+(index+1)*20L-now()))
                    take.add(frame)
                }
                val stopped = now()
                val draft = take.finish()
                val done = now()
                audio.put(id,JSONObject().put("raw",draft.raw).put("text",draft.text)
                    .put("segments",draft.segments).put("ms",done - if (real) stopped else start)
                    .put("duration",pcm.size*20))
                status("$id ${done-stopped} ms after last frame")
            }
        }
        report.put("audio",audio)
    }

    private fun editor() {
        Engine.editor.submit {
            val cold = now()
            fun run(text: String) = Engine.polish(targetContext.filesDir,text,Native.nextEdit())
            check(run("Привет, как дела?").isNotBlank())
            report.put("warmup",now()-cold)
            val cases = data.getJSONArray("editor")
            val out = JSONObject()
            for (i in 0 until cases.length()) {
                val row = cases.getJSONObject(i)
                val draft = Editing.clean(row.getString("input"))
                val start = now()
                val candidate = run(draft)
                val result = Editing.checked(draft,candidate)
                val ms = now()-start
                check(candidate.isNotBlank())
                out.put(row.getString("id"),JSONObject().put("text",result ?: draft)
                    .put("candidate",candidate).put("blocked",result == null).put("ms",ms)
                    .put("prompt",Editing.prompt(draft)))
                status(row.getString("id") + " $ms ms")
            }
            report.put("editor",out)
        }.get()
    }

    private fun <T> main(block: () -> T): T {
        val job = FutureTask(block)
        runOnMainSync(job)
        return job.get()
    }

    private fun await(note: String, test: () -> Boolean) {
        val limit = now() + 30000
        while (!main(test)) {
            check(now() < limit) { "Timed out waiting for $note" }
            SystemClock.sleep(20)
        }
    }

    // Test the same target binding with a real, local Android editor. No accessibility
    // permission or changes to the user's clipboard or third-party apps are needed.
    private fun floating() {
        val a = startActivitySync(Intent(targetContext,MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) as MainActivity
        await("speech model") { a.ready }
        val pcm = frames("en-recipient")
        val speech = Take().use { take -> pcm.forEach(take::add); take.finish() }
        main {
            fun allowed(type: Int, pkg: String = "test.editor") = acceptsDictation(
                EditorInfo().apply { inputType = type; packageName = pkg }, targetContext.packageName)
            val text = InputType.TYPE_CLASS_TEXT
            check(allowed(text or InputType.TYPE_TEXT_FLAG_MULTI_LINE))
            check(!allowed(text, targetContext.packageName))
            check(!allowed(InputType.TYPE_NULL))
            check(!allowed(InputType.TYPE_CLASS_NUMBER or InputType.TYPE_NUMBER_VARIATION_PASSWORD))
            check(!allowed(text or InputType.TYPE_TEXT_VARIATION_PASSWORD))
            check(!allowed(text or InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD))
            check(!allowed(text or InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD))
            // Dispatch through the parent. Calling performClick directly misses
            // re-entrant ACTION_CANCEL when changing the overlay during a tap.
            lateinit var mic: FloatingMic
            var taps = 0
            mic = FloatingMic(a, {
                if (++taps == 1) mic.recording() else mic.finishing()
            }, { mic.idle() })
            val panel = mic.action.parent as View
            mic.idle()
            fun tapMic(width: Int) {
                val w = a.dp(width)
                val h = a.dp(54)
                panel.measure(View.MeasureSpec.makeMeasureSpec(w, View.MeasureSpec.EXACTLY),
                    View.MeasureSpec.makeMeasureSpec(h, View.MeasureSpec.EXACTLY))
                panel.layout(0,0,w,h)
                val x = mic.action.left + mic.action.width / 2f
                val time = now()
                for (action in listOf(MotionEvent.ACTION_DOWN, MotionEvent.ACTION_UP)) {
                    val event = MotionEvent.obtain(time,now(),action,x,h/2f,0)
                    try { check(panel.dispatchTouchEvent(event)) } finally { event.recycle() }
                }
            }
            tapMic(54)
            check(mic.cancel.visibility == View.VISIBLE && taps == 1)
            tapMic(164)
            check(!mic.action.isEnabled && taps == 2)
            mic.cancel.performClick()
            check(mic.cancel.visibility == View.GONE && mic.action.isEnabled)
            val field = EditText(a)
            a.setContentView(field)
            field.requestFocus()
            field.setText("Before  after")
            field.setSelection(7)
            val connection = checkNotNull(field.onCreateInputConnection(EditorInfo()))
            val target = DictationTarget()
            check(!target.begin())
            target.focus { check(connection.commitText(it,1)) }
            check(target.begin() && target.finish(speech.text))
            check(field.text.toString() == "Before " + speech.text + " after")
            check(field.selectionStart == 7 + speech.text.length)
            check(!target.finish("Duplicate"))
            field.setSelection(7,field.selectionStart)
            check(target.begin() && target.finish("замена"))
            check(field.text.toString() == "Before замена after")
            check(target.begin())
            target.cancel()
            check(!target.finish("Cancelled"))
            check(target.begin() && !target.finish("  "))
            check(target.begin())
            target.focus { error("Inserted into the wrong field") }
            check(!target.finish("Late result"))
            check(target.begin())
            target.focus(null)
            check(!target.finish("Lost focus"))
            check(field.text.toString() == "Before замена after")
            report.put("inserted",speech.text).put("checks","passed")
            a.finish()
        }
    }

    private fun workflow(mic: Boolean) {
        val start = now()
        val a = startActivitySync(Intent(targetContext,MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) as MainActivity
        val ui = a.ui
        await("speech model") { a.ready }
        report.put("ready",now()-start)
        await("unlocked Diktant window") { a.hasWindowFocus() }
        fun tapRecord() = main {
            (if (ui.secondary.isShown) ui.secondary else ui.primary).performClick()
        }
        if (mic) {
            tapRecord()
            await("live microphone") { (a.current?.count ?: 0) >= 55 || a.current == null }
            main {
                val c = checkNotNull(a.current) { "No microphone frames" }
                report.put("frames",c.count).put("signal",c.peak > 0)
                ui.secondary.performClick()
                check(a.current == null)
            }
            // Let the recorder close the device. Discard these frames without transcription.
            SystemClock.sleep(150)
            a.finish()
            return
        }
        fun feed(id: String) {
            val frames = frames(id)
            main {
                a.source = { c,take,started,level ->
                    started()
                    for (frame in frames) {
                        if (c.cancelled) break
                        take.add(frame)
                        c.count++
                    }
                    level(500.0)
                    while (!c.stopped && !c.cancelled) SystemClock.sleep(1)
                }
            }
            tapRecord()
            await("fixture") { a.current?.count == frames.size }
        }
        fun stop(): String {
            val before = now()
            main { ui.primary.performClick() }
            await("draft") { a.current == null }
            report.put("stop",now()-before)
            return main { ui.editor.text.toString().also { check(it.isNotBlank()) } }
        }
        feed("en-recipient")
        val first = stop()
        report.put("first",first)
        main {
            ui.primary.performClick()
            val clip = a.getSystemService(ClipboardManager::class.java).primaryClip
            check(clip?.getItemAt(0)?.text?.toString() == first) { "Copy failed" }
            ui.original.performClick()
            check(ui.editor.text.toString() != first)
            ui.undo.performClick()
            check(ui.editor.text.toString() == first)
        }
        feed("ru-list")
        main {
            ui.secondary.performClick()
            check(a.current == null && ui.editor.text.toString() == first)
        }
        feed("ru-amount")
        val second = stop()
        check(second != first)
        report.put("second",second)
        main {
            ui.undo.performClick()
            check(ui.editor.text.toString() == first)
            ui.editor.setText(data.getJSONArray("editor").getJSONObject(0).getString("input"))
            ui.polish.performClick()
            check(a.polishing)
        }
        await("polish") { !a.polishing }
        main {
            report.put("polished",ui.editor.text.toString())
            ui.polish.performClick()
            check(a.polishing)
        }
        SystemClock.sleep(150)
        main {
            ui.editor.setText("Keep this manual edit.")
            check(!a.polishing)
        }
        Engine.editor.submit {}.get()
        waitForIdleSync()
        main {
            check(ui.editor.text.toString() == "Keep this manual edit.")
            a.finish()
        }
        report.put("workflow","passed")
    }
}
