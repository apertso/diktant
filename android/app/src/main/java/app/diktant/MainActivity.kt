package app.diktant

import android.Manifest
import android.app.Activity
import android.content.*
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Bundle
import android.os.PersistableBundle
import android.provider.Settings
import android.view.View
import android.view.WindowManager
import android.widget.PopupMenu
import java.util.concurrent.Executors

class MainActivity : Activity() {
    internal lateinit var ui: Screen
    internal var ready = false
    internal var current: Capture? = null
    internal var polishing: Entry? = null
    private var retrying = false
    private var failure = false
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
        ui.primary.setOnClickListener {
            when {
                downloading -> Downloads.active?.cancel()
                current != null -> stop()
                else -> recordOrRetry()
            }
        }
        ui.secondary.setOnClickListener { if (current != null) cancel() }
        ui.copy = { copy(it.text) }
        ui.more = ::menu
        ui.clear.setOnClickListener {
            android.app.AlertDialog.Builder(this).setTitle("Clear recent dictations?")
                .setMessage("This deletes every dictation in this list.")
                .setPositiveButton("Clear all") { _, _ -> cancelEdit(); History.clear() }
                .setNegativeButton("Cancel", null).show()
        }
        ui.dictionary.changed = { Sync.run(this) }
        ui.settings.changed = { Sync.run(this) }
        ui.settings.floating = {
            if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED)
                requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 72)
            else floatingSetup()
        }
        ui.settings.updates = {
            updateStatus("Checking for updates…")
            updates.check(manual = true)
        }
        if (android.os.Build.VERSION.SDK_INT >= 33) {
            // Back returns to Home first, then leaves the app.
            val back = android.window.OnBackInvokedCallback { ui.open(0) }
            var registered = false
            ui.opened = { tab ->
                if ((tab != 0) != registered) {
                    registered = !registered
                    if (registered) onBackInvokedDispatcher.registerOnBackInvokedCallback(0, back)
                    else onBackInvokedDispatcher.unregisterOnBackInvokedCallback(back)
                }
            }
        }
        updates = Updates(this, ::updateStatus, { current != null || polishing != null || retrying || downloading })
        load()
        if (Recognition(this).checkUpdates) updates.check()
    }

    @Deprecated("Used before Android 13")
    override fun onBackPressed() {
        if (ui.tab != 0) ui.open(0) else @Suppress("DEPRECATION") super.onBackPressed()
    }

    private fun updateStatus(message: String) {
        ui.status.text = message
        ui.settings.updateStatus = message
        if (ui.tab == 2) ui.settings.refresh()
    }

    private fun floatingEnabled(): Boolean {
        val service = ComponentName(this, DictationService::class.java)
        val enabled = Settings.Secure.getString(contentResolver,
            Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES).orEmpty()
        return enabled.split(':').any { ComponentName.unflattenFromString(it) == service }
    }

    private fun refreshFloating() {
        ui.settings.floatingStatus = when {
            DictationService.live != null -> "On"
            floatingEnabled() -> "Disconnected. Tap to reconnect."
            else -> "Off"
        }
        if (ui.tab == 2) ui.settings.refresh()
    }

    override fun onActivityResult(code: Int, result: Int, data: Intent?) {
        super.onActivityResult(code, result, data)
        if (code == Sync.SIGN_IN) Sync.signedIn(this, data)
    }

    override fun onResume() {
        super.onResume()
        Sync.applied = {
            if (free()) idle(if (Recognition(this).cleanup) "Settings synced · Groq cleanup is on" else "Settings synced")
            else ui.refresh()
        }
        Sync.changed = { if (ui.tab == 2) ui.settings.refresh() }
        History.changed = ui::refresh
        ui.refresh()
        Sync.run(this)
        if (android.os.Build.VERSION.SDK_INT >= 33) {
            DictationService.onConnectionChanged = ::refreshFloating
            DictationService.live?.keepAvailable()
            refreshFloating()
        }
    }

    override fun onPause() {
        Sync.applied = null
        Sync.changed = null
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
            on -> "Tap a text field in another app to see the green Diktant button. Tap it to record and tap Stop to insert at the cursor. Drag it to move it. The text also appears in Recent dictations."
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
                    ui.idle(false, "Download GigaAM once (${mb(missing)}) for offline recognition and fallback.", download = true)
                    return@runOnUiThread
                }
                idle(when {
                    !ready -> "Speech model unavailable. Tap Retry to verify the files again."
                    else -> "Up to 5 minutes per recording"
                })
                if (ready) reportFullyDrawn()
            }
        }
    }

    private fun idle(message: String) {
        window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        ui.idle(ready, message, retry = failure && missing == 0L, download = missing > 0L)
    }

    private fun free() = current == null && polishing == null && !retrying && !downloading

    private fun menu(entry: Entry, anchor: View) {
        val menu = PopupMenu(this, anchor)
        fun item(title: String, action: () -> Unit) = menu.menu.add(title).setOnMenuItemClickListener { action(); true }
        if (entry.raw != entry.text) item("Show original") {
            android.app.AlertDialog.Builder(this).setTitle("Original transcript").setMessage(entry.raw)
                .setPositiveButton("Copy") { _, _ -> copy(entry.raw) }
                .setNegativeButton("Close", null).show()
        }
        if (entry.audio != null) item("Retry with Azure") { retry(entry) }
        if (polishing === entry) item("Cancel Polish") {
            cancelEdit()
            idle("Polish cancelled")
        } else item("Polish on this phone") { polish(entry) }
        if (entry.before != null) item("Undo Polish") {
            if (polishing === entry) cancelEdit()
            History.update(entry) { text = before ?: text; before = null }
        }
        item("Delete") {
            if (polishing === entry) cancelEdit()
            History.remove(entry)
        }
        menu.show()
    }

    /** Sends the latest recording that Azure missed once more. */
    private fun retry(entry: Entry) {
        val audio = entry.audio ?: return
        if (!free()) return
        if (!Recognition(this).configured) { ui.status.text = "Set up Azure in Settings to retry."; return }
        retrying = true
        ui.status.text = "Retrying with Azure…"
        recorder.execute {
            val result = runCatching { Take(Recognition(this)).use { take -> audio.forEach(take::add); take.finish() } }
            runOnUiThread {
                retrying = false
                if (isDestroyed) return@runOnUiThread
                val draft = result.getOrNull()
                val done = draft != null && draft.audio == null && draft.text.isNotEmpty()
                if (done) History.update(entry) {
                    raw = draft.raw
                    text = draft.text
                    issue = draft.issue
                    this.audio = null
                    before = null
                }
                if (current == null) idle(if (done) "Transcribed with Azure" else "Azure is still unavailable. Text kept.")
                updates.installWhenIdle()
            }
        }
    }

    private fun download(polish: Entry? = null) {
        val murmur = polish != null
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
                        if (e == null) polish(polish)
                    } else if (e == null) load()
                    else ui.idle(false, "Download stopped · ${e.reason}. Tap Download to resume.", download = true)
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
        if (!ready || retrying) return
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
                Take(Recognition(this)) { text -> active { ui.partial(text) } }.use { take ->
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
                            History.add(result)
                            ui.top()
                            idle(result.issue.ifEmpty {
                                if (capture.count >= LIMIT) "5-minute limit reached · Text ready" else "Ready to copy"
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

    private fun copy(text: String) {
        if (text.isBlank()) return
        val clip = ClipData.newPlainText("Diktant",text)
        clip.description.extras = PersistableBundle().apply {
            putBoolean("android.content.extra.IS_SENSITIVE",true)
        }
        getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
        ui.status.text = "Copied to clipboard"
    }

    private fun cancelEdit() {
        if (polishing == null) return
        editId = Native.nextEdit()
        polishing = null
    }

    internal fun polish(entry: Entry) {
        if (!free() || entry.text.isBlank()) return
        if (!java.io.File(filesDir, Engine.MURMUR).isFile) return download(entry)
        if (entry.text.length > 5000) {
            ui.status.text = "Too long to polish in one pass. Text kept."
            return
        }
        val source = entry.text
        val id = Native.nextEdit()
        editId = id
        polishing = entry
        ui.status.text = "Polishing on this phone…"
        Engine.editor.execute {
            val response = runCatching { Editing.checked(source, Engine.polish(filesDir, source, id)) }
            runOnUiThread {
                if (isDestroyed || editId != id || polishing !== entry) return@runOnUiThread
                polishing = null
                val clean = response.getOrNull()
                if (clean != null && clean != source) History.update(entry) {
                    before = before ?: source
                    text = clean
                }
                idle(when {
                    response.exceptionOrNull()?.message == "Too long for Polish" -> "Too long to polish in one pass. Text kept."
                    response.isFailure -> "Editor unavailable. Text kept."
                    clean == null -> "Rewrite failed a check. Text kept."
                    clean == source -> "No changes needed"
                    else -> "Polished · Review before copying"
                })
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
        if (History.changed == ui::refresh) History.changed = null
        current?.cancelled = true
        cancelEdit()
        recorder.shutdown()
        super.onDestroy()
    }
}
