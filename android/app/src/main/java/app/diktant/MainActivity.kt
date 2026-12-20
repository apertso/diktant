package app.diktant

import android.Manifest
import android.app.Activity
import android.content.*
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Bundle
import android.os.PersistableBundle
import android.provider.Settings
import android.text.Editable
import android.text.TextWatcher
import android.view.WindowManager
import java.util.concurrent.Executors

private data class Page(val raw: String, val text: String)

// No disk persistence. Keep only the current page and bounded undo history in process.
private object Notebook {
    var page: Page? = null
    val undo = ArrayDeque<Page>()
    fun save() {
        page?.let {
            if (undo.lastOrNull() != it) undo.addLast(it)
            if (undo.size > 40) undo.removeFirst()
        }
    }
}

class MainActivity : Activity() {
    internal lateinit var ui: Screen
    internal var ready = false
    internal var current: Capture? = null
    internal var polishing = false
    private var failure = false
    private var settingText = false
    private var editId = 0
    private val recorder = Executors.newSingleThreadExecutor()
    private var missing = 0L
    private var downloading = false
    private lateinit var updates: Updates

    // Both the microphone and the debug fixture player feed the same Take.
    internal var source: (Capture, Take, () -> Unit, (Double) -> Unit) -> Unit = Capture::read

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        ui = Screen(this)
        ui.recognition.setOnClickListener {
            Recognition(this).show(this) { idle("Speech settings saved") }
        }
        ui.floating.setOnClickListener {
            if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED)
                requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 72)
            else floatingSetup()
        }
        ui.recover.setOnClickListener {
            val draft = LastDictation.draft ?: return@setOnClickListener
            Notebook.save()
            display(Page(draft.raw, draft.text), "Last floating dictation · Tap to edit")
        }
        ui.primary.setOnClickListener {
            when {
                downloading -> Downloads.active?.cancel()
                current != null -> stop()
                Notebook.page != null -> copy()
                else -> recordOrRetry()
            }
        }
        ui.secondary.setOnClickListener {
            if (current != null) cancel() else recordOrRetry()
        }
        ui.original.setOnClickListener {
            val p = Notebook.page ?: return@setOnClickListener
            Notebook.save()
            display(Page(p.raw,p.raw), "Original transcript · Undo to go back")
        }
        ui.undo.setOnClickListener {
            Notebook.undo.removeLastOrNull()?.let { display(it, "Restored previous text") }
        }
        ui.polish.setOnClickListener {
            if (polishing) {
                cancelEdit()
                ui.status.text = "Polish cancelled"
                actions()
            } else polish()
        }
        ui.editor.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {
                if (!settingText) Notebook.save()
            }
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
            override fun afterTextChanged(s: Editable) {
                if (settingText) return
                val p = Notebook.page ?: return
                cancelEdit()
                Notebook.page = p.copy(text = s.toString())
                ui.status.text = "Edited on this phone"
                actions()
            }
        })
        Notebook.page?.let { replaceText(it.text) }
        updates = Updates(this, { ui.status.text = it }, { current != null || polishing || downloading })
        load()
        updates.check()
    }

    private fun floatingEnabled(): Boolean {
        val service = ComponentName(this, DictationService::class.java)
        val enabled = Settings.Secure.getString(contentResolver,
            Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES).orEmpty()
        return enabled.split(':').any { ComponentName.unflattenFromString(it) == service }
    }

    private fun refreshFloating() {
        ui.floatingStatus(when {
            DictationService.live != null -> "Floating mic · On"
            floatingEnabled() -> "Reconnect mic"
            else -> "Set up floating mic"
        })
    }

    override fun onResume() {
        super.onResume()
        if (android.os.Build.VERSION.SDK_INT >= 33) {
            DictationService.onConnectionChanged = ::refreshFloating
            DictationService.live?.keepAvailable()
            refreshFloating()
        }
    }

    override fun onPause() {
        if (android.os.Build.VERSION.SDK_INT >= 33) DictationService.onConnectionChanged = null
        super.onPause()
    }

    private fun floatingSetup() {
        val on = DictationService.live != null
        val disconnected = !on && floatingEnabled()
        val heading = when {
            on -> "Floating mic is on"
            disconnected -> "Reconnect floating mic"
            else -> "Dictate in other apps"
        }
        val instructions = when {
            on -> "Tap a text field in another app to see the green mic. Tap it to record and tap Stop to insert at the cursor. Drag the mic to move it."
            disconnected -> "Android disconnected the mic. In Accessibility, open Downloaded apps → Diktant · Floating mic. Turn the service off and back on."
            else -> "In Accessibility, open Downloaded apps or Installed services, choose Diktant · Floating mic and turn on Use service. Then tap a text field in another app."
        }
        val tip = if (android.os.Build.MANUFACTURER.equals("Xiaomi", true) && (on || disconnected))
            "\n\nOn HyperOS, leave Diktant in Recents. If the mic disappears, try App info → Power → No restrictions. This can use more battery." else ""
        android.app.AlertDialog.Builder(this)
            .setTitle(heading)
            .setMessage(instructions + tip + "\n\nDiktant skips password fields and never taps Send. The floating mic uses your speech settings. With Azure configured and selected, audio goes to Microsoft after Stop.")
            .setPositiveButton("Accessibility") { _, _ ->
                try { startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)) }
                catch (_: ActivityNotFoundException) { startActivity(Intent(Settings.ACTION_SETTINGS)) }
            }
            .setNeutralButton("App info") { _, _ ->
                startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,Uri.parse("package:$packageName")))
            }
            .setNegativeButton("Close", null).show()
    }

    private fun load() {
        failure = false
        idle("Loading speech model…")
        Engine.speech.execute {
            val loaded = runCatching { Engine.prepare(filesDir); Editing.clean("Hello.") }
            runOnUiThread {
                if (isDestroyed) return@runOnUiThread
                ready = loaded.isSuccess
                failure = !ready
                missing = (loaded.exceptionOrNull() as? ModelMissing)?.bytes ?: 0L
                if (missing > 0) {
                    ui.idle(Notebook.page != null, false, "Download GigaAM once (${mb(missing)}) for offline recognition and fallback.", download = true)
                    return@runOnUiThread
                }
                idle(when {
                    !ready -> "Speech model unavailable. Tap Retry to verify the files again."
                    Notebook.page != null -> "Tap the text to edit"
                    else -> "Up to 5 minutes per recording"
                })
                if (ready) reportFullyDrawn()
            }
        }
    }

    private fun idle(message: String) {
        window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        ui.idle(Notebook.page != null, ready, message, retry = failure && missing == 0L, download = missing > 0L)
        actions()
    }

    private fun actions() {
        val page = Notebook.page ?: return
        ui.actions(Notebook.undo.isNotEmpty(), page.raw != page.text, polishing)
    }

    private fun replaceText(text: String) {
        settingText = true
        ui.editor.setText(text)
        ui.editor.setSelection(0)
        settingText = false
    }

    private fun display(p: Page, message: String) {
        cancelEdit()
        Notebook.page = p
        replaceText(p.text)
        idle(message)
    }

    private fun download(murmur: Boolean = false) {
        val size = if (murmur) Downloads.MURMUR_BYTES else missing
        val what = if (murmur) "Polish model" else "speech model"
        fun go() {
            downloading = true
            ui.downloading(what)
            Thread {
                val r = runCatching {
                    val report = { d: Long, t: Long -> runOnUiThread { ui.status.text = "Downloading $what · ${mb(d)} of ${mb(t)}" } }
                    if (murmur) Downloads.murmur(filesDir, report) else Downloads.speech(filesDir, report)
                }
                runOnUiThread {
                    downloading = false
                    if (isDestroyed) return@runOnUiThread
                    val e = r.exceptionOrNull()
                    if (murmur) {
                        idle(if (e == null) "Polish model ready" else "Polish model not downloaded · ${e.reason}")
                        if (e == null) polish()
                    } else if (e == null) load()
                    else ui.idle(Notebook.page != null, false, "Download stopped · ${e.reason}. Tap Download to resume.", download = true)
                    updates.installWhenIdle()
                }
            }.start()
        }
        // Confirm large transfers on metered networks. Never download silently on mobile data.
        if (metered() || murmur) {
            android.app.AlertDialog.Builder(this)
                .setTitle("Download $what?")
                .setMessage("About ${mb(size)}." + (if (metered()) " You are on a metered connection." else "") +
                    " The file is verified before use and can be resumed.")
                .setPositiveButton("Download") { _, _ -> go() }
                .setNegativeButton("Not now", null).show()
        } else go()
    }

    private fun recordOrRetry() {
        if (missing > 0) return download()
        if (failure) return load()
        if (!ready) return
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 71)
        } else start()
    }

    override fun onRequestPermissionsResult(code: Int, permissions: Array<out String>, results: IntArray) {
        super.onRequestPermissionsResult(code, permissions, results)
        if (code != 71 && code != 72) return
        if (results.firstOrNull() == PackageManager.PERMISSION_GRANTED) {
            if (code == 72) floatingSetup() else start()
        }
        else {
            idle("Allow microphone access to record.")
            if (!shouldShowRequestPermissionRationale(Manifest.permission.RECORD_AUDIO)) {
                android.app.AlertDialog.Builder(this).setTitle("Microphone access is off")
                    .setMessage("Open Permissions → Microphone and choose Allow while using the app.")
                    .setPositiveButton("App settings") { _, _ ->
                        startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,Uri.parse("package:$packageName")))
                    }.setNegativeButton("Cancel",null).show()
            }
        }
    }

    private fun start() {
        if (current != null || isDestroyed) return
        cancelEdit()
        val capture = Capture()
        current = capture
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        ui.record()
        fun active(block: () -> Unit) = runOnUiThread {
            if (!isDestroyed && current === capture) block()
        }
        recorder.execute {
            var reading = true
            try {
                Take(Recognition(this)) { text -> active { ui.showPartial(text) } }.use { take ->
                    source(capture, take, {
                        active { if (!capture.stopped) ui.status.text = "Listening · Tap Stop when finished" }
                    }, { rms ->
                        active {
                            ui.level(capture.count,rms)
                            if (capture.count > 100 && capture.peak == 0.0 && !capture.stopped)
                                ui.status.text = "No microphone signal. Check mic access."
                            if (capture.count >= LIMIT - 500 && !capture.stopped)
                                ui.status.text = "Stopping automatically at 05:00"
                        }
                    })
                    reading = false
                    if (capture.cancelled) return@execute
                    active { ui.finishing() }
                    val result = take.finish()
                    active {
                        current = null
                        if (result.text.isEmpty()) {
                            idle(if (capture.peak == 0.0) "No microphone signal. Check mic access."
                                else "No speech detected. Try again.")
                        } else {
                            Notebook.save()
                            display(Page(result.raw,result.text), result.issue.ifEmpty {
                                if (capture.count >= LIMIT) "5-minute limit reached · Draft ready" else "Tap the text to edit"
                            })
                        }
                        updates.installWhenIdle()
                    }
                }
            } catch (_: Exception) {
                active {
                    current = null
                    idle(if (reading) "Microphone unavailable. Check access or close other recording apps."
                        else "Couldn’t transcribe this take. Try again.")
                }
            }
        }
    }

    private fun stop() {
        current?.stopped = true
        ui.finishing()
    }

    private fun cancel() {
        current?.cancelled = true
        current = null
        idle("Recording cancelled")
    }

    private fun copy() {
        val text = Notebook.page?.text ?: return
        if (text.isBlank()) return
        val clip = ClipData.newPlainText("Diktant",text)
        clip.description.extras = PersistableBundle().apply {
            putBoolean("android.content.extra.IS_SENSITIVE",true)
        }
        getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
        ui.status.text = "Copied to clipboard"
    }

    private fun cancelEdit() {
        if (polishing) {
            editId = Native.nextEdit()
            polishing = false
        }
    }

    private fun polish() {
        val page = Notebook.page ?: return
        if (page.text.isBlank()) return
        if (!java.io.File(filesDir, Engine.MURMUR).isFile) return download(murmur = true)
        if (page.text.length > 5000) {
            ui.status.text = "Too long to polish in one pass. Draft kept."
            return
        }
        val id = Native.nextEdit()
        editId = id
        polishing = true
        actions()
        ui.status.text = "Polishing on this phone…"
        Engine.editor.execute {
            val response = runCatching {
                val candidate = Engine.polish(filesDir,page.text,id)
                Editing.checked(page.text,candidate)
            }
            runOnUiThread {
                if (isDestroyed || editId != id || Notebook.page !== page) return@runOnUiThread
                polishing = false
                val clean = response.getOrNull()
                when {
                    response.isFailure -> ui.status.text =
                        if (response.exceptionOrNull()?.message == "Too long for Polish")
                            "Too long to polish in one pass. Draft kept."
                        else "Editor unavailable. Draft kept."
                    clean == null -> ui.status.text = "Rewrite failed a check. Draft kept."
                    clean == page.text -> ui.status.text = "No changes needed"
                    else -> {
                        Notebook.save()
                        display(page.copy(text = clean), "Polished · Review before copying")
                    }
                }
                actions()
                updates.installWhenIdle()
            }
        }
    }

    override fun onStop() {
        if (current != null && current?.stopped == false) stop()
        super.onStop()
    }

    override fun onDestroy() {
        updates.close()
        current?.cancelled = true
        cancelEdit()
        recorder.shutdown()
        super.onDestroy()
    }
}
