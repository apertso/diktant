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

private const val SAVE_RECORDING = 82

class MainActivity : Activity() {
    internal lateinit var ui: Screen
    internal var ready = false
    internal var current: Capture? = null
        private set(value) {
            field?.let(Sounds::end)
            field = value
        }
    private var saving: Entry? = null
    internal var polishing: Entry? = null
    private var retrying = false
    private var failure = false
    private var editId = 0
    private val recorder = Executors.newSingleThreadExecutor()
    private var selectedCohere = false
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
        ui.copy = ::copy
        ui.more = ::menu
        ui.clear.setOnClickListener {
            android.app.AlertDialog.Builder(this).setTitle("Clear recent dictations?")
                .setMessage("This deletes every dictation in this list.")
                .setPositiveButton("Clear all") { _, _ -> cancelEdit(); History.clear() }
                .setNegativeButton("Cancel", null).show()
        }
        ui.dictionary.changed = { Sync.run(this) }
        ui.settings.canSwitchSpeech = ::free
        ui.settings.changed = {
            if (free() && selectedCohere != Recognition(this).cohere) load()
            else if (free()) idle(prompt())
            Sync.run(this)
        }
        ui.settings.speech = { if (free()) download(false) }
        ui.settings.local = {
            if (free()) download(true) {
                Recognition(this).editor = "ollama"
                Sync.run(this)
            }
        }
        ui.retry = ::retry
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

    private fun floatingListed(setting: String): Boolean {
        val service = ComponentName(this, DictationService::class.java)
        val targets = Settings.Secure.getString(contentResolver, setting).orEmpty()
        return targets.split(':').any { ComponentName.unflattenFromString(it) == service }
    }

    private fun floatingEnabled() = floatingListed(Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES)

    // The volume-key shortcut can survive even when the service is switched off.
    private fun volumeShortcut() = try {
        floatingListed("accessibility_shortcut_target_service")
    } catch (_: SecurityException) {
        false
    }

    private fun refreshFloating() {
        ui.settings.floatingStatus = when {
            DictationService.live != null -> "On"
            floatingEnabled() -> "Disconnected. Tap to reconnect."
            else -> "Off"
        }
        if (ui.tab == 2) ui.settings.refresh()
        floatingNotice()
    }

    private val hints by lazy { getSharedPreferences("floating", MODE_PRIVATE) }
    private val recheck = Runnable { if (!isDestroyed) floatingNotice(true) }

    /**
     * The floating mic lives outside the app, so say on Home when it can't appear.
     * Android can take a moment to bind the service. Report a lost connection only once [settled].
     */
    private fun floatingNotice(settled: Boolean = false) {
        val on = DictationService.live != null
        val mic = checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
        ui.root.removeCallbacks(recheck)
        when {
            on && !mic -> ui.notice(titled("Microphone access is off", "The floating mic can’t record."), "Allow", ui.settings.floating)
            on -> ui.notice("")
            floatingEnabled() -> if (settled) {
                ui.notice(titled("Floating mic stopped", "Android disconnected it. Turn it off and on again."), "Reconnect", ui.settings.floating)
            } else ui.root.postDelayed(recheck, 3000)
            hints.getBoolean("dismissed", false) -> ui.notice("")
            else -> ui.notice(
                when {
                    volumeShortcut() -> titled("Floating mic is off", "Use Accessibility or hold both volume buttons.")
                    hints.getBoolean("used", false) -> titled("Floating mic is off", "Turn Diktant back on in Accessibility.")
                    else -> titled("Dictate in other apps", "The floating mic needs Accessibility access.")
                },
                "Turn on", ui.settings.floating) {
                hints.edit().putBoolean("dismissed", true).apply()
                ui.notice("")
            }
        }
    }

    override fun onActivityResult(code: Int, result: Int, data: Intent?) {
        super.onActivityResult(code, result, data)
        if (code == Sync.SIGN_IN) Sync.signedIn(this, data)
        if (code == SAVE_RECORDING) {
            val entry = saving
            saving = null
            if (result != RESULT_OK) return
            val uri = data?.data ?: return
            val audio = entry?.audio
            if (audio == null) { ui.status.text = "Recording no longer available"; return }
            val bytes = audio.wav()
            Engine.cloud.execute {
                val saved = runCatching { checkNotNull(contentResolver.openOutputStream(uri)).use { it.write(bytes) } }
                runOnUiThread {
                    if (!isDestroyed && current == null)
                        ui.status.text = if (saved.isSuccess) "Recording saved" else "Couldn’t save recording"
                }
            }
        }
    }

    private fun saveRecording(entry: Entry) {
        if (entry.audio == null) return
        val stamp = android.text.format.DateFormat.format("yyyy-MM-dd-HH-mm-ss", entry.time)
        val picker = Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
            .setType("audio/wav").putExtra(Intent.EXTRA_TITLE, "Diktant-${stamp}.wav")
        saving = entry
        try { startActivityForResult(picker, SAVE_RECORDING) }
        catch (_: ActivityNotFoundException) {
            saving = null
            ui.status.text = "Couldn’t open the file picker"
        }
    }

    override fun onResume() {
        super.onResume()
        Sync.applied = {
            if (free()) idle(if (Recognition(this).cleanup == "groq") "Settings synced · Groq cleanup is on" else "Settings synced")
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
        ui.root.removeCallbacks(recheck)
        super.onPause()
    }

    private fun floatingSetup() {
        val on = DictationService.live != null
        val disconnected = !on && floatingEnabled()
        val shortcut = !on && !disconnected && volumeShortcut()
        val returning = on || disconnected || shortcut || hints.getBoolean("used", false)
        val heading = when {
            on -> "Floating mic is on"
            disconnected -> "Reconnect floating mic"
            returning -> "Turn the floating mic back on"
            else -> "Dictate in other apps"
        }
        val instructions = buildString {
            if (on) {
                append("In another app, tap a text field, then the green mic. Tap Stop to insert text at the cursor. Drag the mic to move it. Find a copy in Recent dictations.")
            } else {
                append("In Accessibility, open Downloaded apps or Installed services and choose Diktant · Floating mic. ")
                if (disconnected) append("Turn the service off and back on.")
                else append("Turn on Use service.")
            }
            if (!returning) {
                append(" Then tap a text field in another app.\n\nIf Android says the setting is restricted, open App info → ⋮ → Allow restricted settings, then try again.")
                return@buildString
            }
            if (shortcut) {
                append("\n\nYou can also hold both volume buttons. If asked to enable the shortcut, confirm and hold again. If a menu opens, choose Diktant.")
            }
            if (android.os.Build.MANUFACTURER.equals("Xiaomi", true)) {
                append("\n\nIf the mic disappears after a restart, check Settings → Apps → Permissions → Background autostart → Diktant.")
                if (on || disconnected) append(" If it stops in the background, try App info → Power → No restrictions. This can use more battery.")
            }
        }
        android.app.AlertDialog.Builder(this)
            .setTitle(heading)
            .setMessage(instructions + "\n\nDiktant skips password fields and never taps Send. The floating mic uses your speech settings. With Azure configured and selected, audio goes to Microsoft after Stop.")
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
        val cohere = Recognition(this).cohere
        selectedCohere = cohere
        ready = false
        missing = 0L
        failure = false
        idle("Loading speech model…")
        if (cloud()) idle(prompt())
        Engine.speech.execute {
            val loaded = runCatching { Engine.prepare(filesDir, cohere = cohere); Editing.clean("Hello.") }
            runOnUiThread {
                if (isDestroyed || selectedCohere != cohere) return@runOnUiThread
                ready = loaded.isSuccess
                failure = !ready
                missing = (loaded.exceptionOrNull() as? ModelMissing)?.bytes ?: 0L
                if (current == null) idle(prompt())
                if (ready || cloud()) reportFullyDrawn()
            }
        }
    }

    /** Azure needs no model on the phone. */
    private fun cloud() = Recognition(this).configured

    private fun prompt() = when {
        ready || cloud() -> "Up to 5 minutes per recording"
        missing > 0 -> "Download ${Recognition(this).offlineName} once (${mb(missing)}) to dictate offline, or set up Azure in Settings."
        failure -> "Speech model unavailable. Tap Retry to verify the files again."
        else -> "Loading speech model…"
    }

    private fun idle(message: String) {
        window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        val usable = ready || cloud()
        ui.settings.missing = missing
        ui.idle(usable, message, retry = !usable && failure && missing == 0L, download = !usable && missing > 0L)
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
        if (!entry.failed) item("Copy original") { copy(entry.raw) }
        if (entry.audio != null) {
            item("Play recording") {
                if (retrying) ui.status.text = "Finish dictating first"
                else entry.audio?.let { audio -> Sounds.play(audio) { ui.status.text = it } }
            }
            item("Save recording…") { saveRecording(entry) }
            if (entry.retryAzure) item("Retry with Azure") { retry(entry) }
        }
        if (polishing === entry) item("Cancel Polish") {
            cancelEdit()
            idle("Polish cancelled")
        } else if (!entry.failed && Engine.local) item("Polish on this phone") { polish(entry) }
        entry.suggestion?.let { item("Copy suggested edit") { copy(it) } }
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
        if (!free() || !entry.retryAzure) return
        if (!Recognition(this).configured) { ui.status.text = "Set up Azure in Settings to retry."; return }
        retrying = true
        Sounds.stop()
        ui.status.text = "Retrying with Azure…"
        recorder.execute {
            val result = runCatching { Take(Recognition(this)).use { it.finish(replay = audio) } }
            runOnUiThread {
                retrying = false
                if (isDestroyed) return@runOnUiThread
                val draft = result.getOrNull()
                val done = draft != null && !draft.retryAzure && draft.text.isNotEmpty()
                if (done) History.retried(entry, draft) else {
                    draft?.audio?.close()
                    Sounds.problem(this)
                }
                if (current == null) idle(if (done) "Transcribed with Azure" else if (entry.failed) "Azure is still unavailable. Recording kept." else "Azure is still unavailable. Text kept.")
                updates.installWhenIdle()
            }
        }
    }

    private fun download(murmur: Boolean = false, done: () -> Unit = {}) {
        val size = if (murmur) Downloads.MURMUR_BYTES else missing
        val what = if (murmur) "cleanup model" else "speech model"
        fun go() {
            downloading = true
            ui.open(0)
            ui.downloading(what)
            Thread {
                val r = runCatching {
                    val report = { d: Long, t: Long -> runOnUiThread { ui.status.text = "Downloading $what · ${mb(d)} of ${mb(t)}" } }
                    if (murmur) Downloads.murmur(filesDir, report) else Downloads.speech(filesDir, selectedCohere, report)
                }
                runOnUiThread {
                    downloading = false
                    if (isDestroyed) return@runOnUiThread
                    val e = r.exceptionOrNull()
                    if (murmur) {
                        if (e == null) done()
                        if (free()) idle(if (e == null) "Cleanup model ready" else "Cleanup model not downloaded · ${e.reason}")
                    } else if (e == null) load()
                    else idle("Download stopped · ${e.reason}. Your progress is saved.")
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
        if (!cloud()) {
            if (missing > 0) return download()
            if (failure) return load()
            if (!ready) return
        }
        if (retrying) return
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(arrayOf(Manifest.permission.RECORD_AUDIO), 71)
        } else start()
    }

    override fun onRequestPermissionsResult(code: Int, permissions: Array<out String>, results: IntArray) {
        super.onRequestPermissionsResult(code, permissions, results)
        if (code != 71 && code != 72) return
        if (results.firstOrNull() == PackageManager.PERMISSION_GRANTED) {
            if (code == 72) { floatingNotice(); if (DictationService.live == null) floatingSetup() } else start()
        }
        else {
            Sounds.problem(this)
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
        val capture = Sounds.begin(this) ?: return idle("Finish dictating first")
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
                        active {
                            capture.opened()
                            if (!capture.stopped) ui.status.text = "Listening · Tap Stop when finished"
                        }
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
                    active { capture.stop(); ui.finishing() }
                    val result = capture.finish(take)
                    active {
                        current = null
                        if (result.text.isEmpty()) Sounds.problem(this)
                        if (result.retryAzure && result.text.isEmpty()) {
                            History.add(result)
                            ui.top()
                            idle("${result.issue} · Recording kept")
                        } else if (result.text.isEmpty()) {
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
                    Sounds.problem(this)
                    idle(if (reading) "Microphone unavailable. Check access or close other recording apps."
                        else "Couldn’t transcribe this take. Try again.")
                }
            }
        }
    }

    private fun stop() {
        current?.stop()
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
        if (!java.io.File(filesDir, Engine.MURMUR).isFile) return download(true) { polish(entry) }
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
        if (current == null) Sounds.stopPlayback()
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
