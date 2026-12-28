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
import uniffi.diktant_core.Cue
import uniffi.diktant_core.Dictation
import uniffi.diktant_core.cueWav
import uniffi.diktant_core.groqBudgetMs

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
            val group = args.getString("suite","batch")
            if (group == "parity") parity() else ZipFile(File(targetContext.cacheDir,"cases.zip")).use {
                archive = it
                data = JSONObject(read("inputs.json").decodeToString())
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

    /** Exercises the generated bindings and host without a model, account or microphone. */
    private fun parity() {
        check(groqBudgetMs("я".repeat(40)) == 940UL)
        check(groqBudgetMs("🌿".repeat(41)) == 947UL)
        check(groqBudgetMs("word ".repeat(100)) == 2500UL)
        val cue = cueWav(Cue.START)
        val pcm = ByteBuffer.wrap(cue, 44, cue.size - 44).order(ByteOrder.LITTLE_ENDIAN).asShortBuffer()
        val samples = ShortArray(16000)
        pcm.get(samples, FRAME * 4, pcm.remaining())
        fun recording() = Dictation(null, null).use {
            it.add(samples.asList())
            check(it.finish(true).text.isEmpty())
            checkNotNull(it.recording())
        }
        val audio = recording()
        val bytes = audio.wav()
        check(bytes.size == 32044 && String(bytes, 0, 4) == "RIFF")
        check(bytes.copyOfRange(44 + FRAME * 8, cue.size + FRAME * 8).contentEquals(cue.copyOfRange(44, cue.size)))
        main {
            History.clear()
            val first = History.add(Draft("Snow.", "Snow.", 1, "", audio))
            check(first.audio != null && !first.retryAzure)
            val failed = History.add(Draft("", "", 0, "offline", recording(), retryAzure = true))
            val next = History.add(Draft("Ветер.", "Ветер.", 1, "", recording()))
            check(first.audio == null && next.audio != null && !next.retryAzure && failed.retryAzure)
            History.retried(failed, Draft("Rain.", "Rain.", 1, "", recording()))
            check(next.audio == null && failed.audio == null && History.items.first().audio != null)
            check(History.items.count { it.audio != null } == 1)
            History.clear()
            check(History.items.isEmpty())
            checkDelivery()
            checkPunctuation()
            val missed = History.add(Draft("Text.", "Text.", 1, "Kept draft"), "No writable text field in focus")
            check(missed.issue == "Not inserted · No writable text field in focus · Kept draft")
            check(missed.text == "Text.")
            History.clear()
        }
        report.put("parity", "passed")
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
        Engine.speech.submit { Engine.prepare(targetContext.filesDir, threads, cohere = args.getString("model") == "cohere"); Editing.clean("Warm.") }.get()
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

    // Test cursor moves and field changes with local Android editors. No accessibility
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
                val h = a.dp(48)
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
            tapMic(48)
            check(mic.cancel.visibility == View.VISIBLE && taps == 1)
            tapMic(152)
            check(!mic.action.isEnabled && taps == 2)
            mic.cancel.performClick()
            check(mic.cancel.visibility == View.GONE && mic.action.isEnabled)
            val field = EditText(a)
            a.setContentView(field)
            field.requestFocus()
            field.setText("Before  after")
            field.setSelection(7)
            var connection = checkNotNull(field.onCreateInputConnection(EditorInfo()))
            val target = DictationTarget()
            fun insert(value: String) = target.finish(value, true) { check(connection.commitText(it,1)) } == null
            check(!target.begin(false))
            check(target.begin(true) && insert(speech.text))
            check(field.text.toString() == "Before " + speech.text + " after")
            check(field.selectionStart == 7 + speech.text.length)
            check(!insert("Duplicate"))
            check(target.begin(true))
            field.setSelection(7,field.selectionStart)
            check(insert("замена"))
            check(field.text.toString() == "Before замена after")
            check(target.begin(true))
            target.cancel()
            check(!insert("Cancelled"))
            check(target.begin(true) && !insert("  "))
            check(target.begin(true))
            val next = EditText(a)
            a.setContentView(next)
            next.requestFocus()
            next.setText("Here: !")
            next.setSelection(6)
            connection = checkNotNull(next.onCreateInputConnection(EditorInfo()))
            check(insert("hello"))
            check(next.text.toString() == "Here: hello!")
            check(target.begin(true))
            check(target.finish("Lost focus", false) { error("No editor") } == "No writable text field in focus")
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
        fun tapRecord() = main { ui.primary.performClick() }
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
            return main { History.items.first().text.also { check(it.isNotBlank()) } }
        }
        main { History.clear() }
        feed("en-recipient")
        val first = stop()
        report.put("first",first)
        main {
            ui.copy(History.items.first().text)
            val clip = a.getSystemService(ClipboardManager::class.java).primaryClip
            check(clip?.getItemAt(0)?.text?.toString() == first) { "Copy failed" }
        }
        feed("ru-list")
        main {
            ui.secondary.performClick()
            check(a.current == null && History.items.single().text == first)
        }
        feed("ru-amount")
        val second = stop()
        check(second != first)
        report.put("second",second)
        val input = data.getJSONArray("editor").getJSONObject(0).getString("input")
        val entry = main {
            check(History.items.size == 2)
            History.add(Draft(input,input,1,"")).also(a::polish)
        }
        main { check(a.polishing === entry) }
        await("polish") { a.polishing == null }
        main {
            report.put("polished",entry.text)
            check(entry.raw == input && (entry.before == null || entry.before == input))
            History.clear()
            check(History.items.isEmpty())
            a.finish()
        }
        report.put("workflow","passed")
    }
}
