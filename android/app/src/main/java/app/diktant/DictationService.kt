package app.diktant

import android.Manifest
import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.InputMethod
import android.annotation.TargetApi
import android.app.ForegroundServiceStartNotAllowedException
import android.app.KeyguardManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.os.PowerManager
import android.text.InputType
import android.util.Log
import android.view.accessibility.AccessibilityEvent
import android.view.inputmethod.EditorInfo
import android.widget.Toast
import java.util.concurrent.Executors

internal fun acceptsDictation(info: EditorInfo, ownPackage: String): Boolean {
    if (info.packageName.isNullOrEmpty() || info.packageName == ownPackage) return false
    val kind = info.inputType
    if (kind and InputType.TYPE_MASK_CLASS != InputType.TYPE_CLASS_TEXT) return false
    return when (kind and InputType.TYPE_MASK_VARIATION) {
        InputType.TYPE_TEXT_VARIATION_PASSWORD, InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD,
        InputType.TYPE_TEXT_VARIATION_WEB_PASSWORD -> false
        else -> true
    }
}

@TargetApi(33)
class DictationService : AccessibilityService() {
    // Both the activity and the system-bound service run on the main thread.
    // The Settings switch can remain enabled after HyperOS kills the binding.
    internal companion object {
        var live: DictationService? = null
            private set
        var onConnectionChanged: (() -> Unit)? = null
    }

    private val worker = Executors.newSingleThreadExecutor()
    private val target = DictationTarget()
    private var capture: Capture? = null
        set(value) {
            field?.let(Sounds::end)
            field = value
        }
    private val bubble by lazy { FloatingMic(this, ::tap, ::cancel) }
    private val connected get() = live === this
    private var foreground = false
    private val lockReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) {
            if (intent.action == Intent.ACTION_SCREEN_OFF) leaveField()
            else if (intent.action == Intent.ACTION_USER_PRESENT) enterField()
        }
    }

    override fun onServiceConnected() {
        if (!connected) {
            registerReceiver(lockReceiver,IntentFilter(Intent.ACTION_SCREEN_OFF).apply {
                addAction(Intent.ACTION_USER_PRESENT)
            }, RECEIVER_NOT_EXPORTED)
            live = this
            // The user can enable the service in Settings without opening Diktant.
            getSharedPreferences("floating", MODE_PRIVATE).edit()
                .putBoolean("used", true).remove("dismissed").apply()
            keepAvailable()
            onConnectionChanged?.invoke()
        }
        enterField()
    }

    // Promote only the existing Accessibility binding. Disabling it also removes
    // the notification. Preparing the control never opens the audio device.
    internal fun keepAvailable() {
        if (!connected || foreground) return
        val channel = "floating_mic"
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(channel, "Floating mic", NotificationManager.IMPORTANCE_LOW)
        )
        val open = PendingIntent.getActivity(this, 0,
            Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE)
        val notification = Notification.Builder(this, channel)
            .setSmallIcon(R.drawable.mark)
            .setContentTitle("Diktant · Floating mic")
            .setContentText("Tap a text field in another app to show the mic.")
            .setContentIntent(open)
            .setOngoing(true)
            .build()
        try {
            startForeground(1, notification)
            foreground = true
        } catch (_: ForegroundServiceStartNotAllowedException) {
            Log.i("Diktant", "Foreground start deferred until Diktant opens")
        } catch (_: SecurityException) {
            Log.w("Diktant", "System denied foreground status for the floating mic")
        }
    }

    private fun unlocked() = getSystemService(PowerManager::class.java).isInteractive &&
        !getSystemService(KeyguardManager::class.java).isKeyguardLocked

    override fun onCreateInputMethod(): InputMethod = object : InputMethod(this) {
        override fun onStartInput(attribute: EditorInfo, restarting: Boolean) {
            enterField(restarting)
        }
        override fun onFinishInput() { leaveField() }
        override fun onUpdateSelection(oldSelStart: Int, oldSelEnd: Int, newSelStart: Int,
                                       newSelEnd: Int, candidatesStart: Int, candidatesEnd: Int) {
            if (capture != null && (oldSelStart != newSelStart || oldSelEnd != newSelEnd)) {
                target.cancel("Cursor moved")
                if (capture?.stopped == false) {
                    cancel()
                    notice("Cursor moved. Dictation cancelled.")
                }
            }
        }
    }

    private fun currentField(): InputField? {
        val info = inputMethod?.currentInputEditorInfo ?: return null
        if (!unlocked() || !acceptsDictation(info, packageName)) return null
        return InputField(info.packageName, info.fieldId, info.fieldName, info.inputType,
            info.initialSelStart, info.initialSelEnd)
    }

    private fun enterField(restarting: Boolean = false) {
        if (!connected) return
        val field = currentField() ?: return leaveField()
        if (target.focus(field, restarting)) return
        if (capture?.stopped == false) cancel()
        bubble.show()
        if (capture != null) {
            bubble.recording()
            bubble.finishing()
        }
    }

    private fun leaveField() {
        target.focus(null)
        if (!connected) return
        if (capture?.stopped == false) cancel()
        bubble.hide()
    }

    private fun notice(text: String) = Toast.makeText(this,text,Toast.LENGTH_SHORT).show()
    private fun problem(text: String) {
        Sounds.problem(this)
        notice(text)
    }

    private fun tap() {
        if (!unlocked()) return leaveField()
        capture?.let {
            it.stop()
            bubble.finishing()
            return
        }
        if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            return problem("Open Diktant and allow microphone access.")
        }
        if (!target.begin(currentField())) return leaveField()
        val current = Sounds.begin(this) ?: return target.cancel()
        capture = current
        bubble.recording()
        // Queue warm-up before the first phrase. Capture starts immediately, even cold.
        val recognition = Recognition(this)
        val cohere = recognition.cohere
        val loaded = Engine.speech.submit { Engine.prepare(filesDir, cohere = cohere) }
        fun active(block: () -> Unit) = mainExecutor.execute {
            if (connected && capture === current) block()
        }
        worker.execute {
            var error = "Microphone unavailable. Check microphone access."
            try {
                Take(recognition).use { take ->
                    current.read(take, { active { current.opened() } }, { rms ->
                        val frames = current.count
                        active {
                            if (!current.stopped) {
                                bubble.level(frames,rms)
                                if (frames == 102 && current.peak == 0.0)
                                    notice("No microphone signal. Check mic access.")
                            }
                        }
                    })
                    if (current.cancelled) return@execute
                    active { current.stop(); bubble.finishing() }
                    error = "Speech model unavailable. Open Diktant to retry."
                    if (!recognition.configured) loaded.get()
                    error = "Couldn’t transcribe. Please try again."
                    val draft = current.finish(take)
                    active {
                        capture = null
                        bubble.idle()
                        if (draft.retryAzure && draft.text.isBlank()) {
                            target.cancel()
                            History.add(draft)
                            problem("${draft.issue}. Open Diktant to retry.")
                        } else if (draft.text.isBlank()) {
                            target.cancel()
                            problem(if (current.peak == 0.0) "No microphone signal. Check mic access."
                                else "No speech detected.")
                        } else {
                            // Also recovers text when an editor silently ignores commitText.
                            val connection = inputMethod?.currentInputConnection
                            val issue = target.finish(draft.text, currentField(), connection?.let { live ->
                                { text -> live.commitText(text, 1, null) }
                            })
                            History.add(draft, issue)
                            if (issue != null) problem("$issue. Copy the text from Diktant.")
                            else if (draft.issue.isNotEmpty()) notice(draft.issue)
                        }
                        Sync.run(this, stale = true)
                    }
                }
            } catch (_: Exception) {
                active { cancel(); problem(error) }
            }
        }
    }

    private fun cancel() {
        capture?.cancelled = true
        capture = null
        target.cancel()
        bubble.idle()
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        if (connected) bubble.arrange()
    }

    override fun onInterrupt() {
        if (capture != null) cancel()
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) = Unit

    private fun disconnect() {
        if (!connected) return
        cancel()
        leaveField()
        unregisterReceiver(lockReceiver)
        if (foreground) stopForeground(STOP_FOREGROUND_REMOVE)
        foreground = false
        live = null
        onConnectionChanged?.invoke()
    }

    override fun onUnbind(intent: Intent?): Boolean {
        disconnect()
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        disconnect()
        worker.shutdown()
        super.onDestroy()
    }
}
