package app.diktant

import android.app.Activity
import android.app.AlertDialog
import android.content.res.ColorStateList
import android.os.Build
import android.text.InputType
import android.view.Gravity
import android.view.View
import android.view.ViewGroup.LayoutParams.*
import android.widget.*
import uniffi.diktant_core.azureResourceName
import uniffi.diktant_core.coreVersion

/** Preferences, in the same order as the desktop apps. */
internal class SettingsPage(private val a: Activity) {
    private fun dp(n: Int) = a.dp(n)
    private val content = a.col()
    val view = a.col()
    /** The user changed a saved setting. */
    var changed: () -> Unit = {}
    var canSwitchSpeech: () -> Boolean = { true }
    var floating: () -> Unit = {}
    var floatingStatus = ""
    var updates: () -> Unit = {}
    /** Downloads the offline speech model. [missing] is its remaining size. */
    var speech: () -> Unit = {}
    var missing = 0L
    /** Downloads the cleanup model, then turns it on. */
    var local: () -> Unit = {}
    var updateStatus = ""

    init {
        view.addView(a.label("Settings", 25, ink, true).apply { gravity = Gravity.CENTER_VERTICAL }, MATCH_PARENT, dp(62))
        view.fill(ScrollView(a).apply {
            isVerticalScrollBarEnabled = false
            addView(content)
        })
    }

    private fun section(title: String, block: LinearLayout.() -> Unit) {
        content.addView(a.label(title, 14, green, true).apply { setPadding(dp(6), dp(6), 0, dp(7)) })
        content.addView(a.card().apply {
            setPadding(dp(14), dp(6), dp(14), dp(6))
            block()
        }, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { bottomMargin = dp(12) })
    }

    private fun LinearLayout.choice(title: String, note: String, on: Boolean, action: () -> Unit) {
        addView(RadioButton(a).apply {
            text = a.titled(title, note)
            textSize = 16f
            setTextColor(ink)
            buttonTintList = ColorStateList.valueOf(green)
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(8), dp(8), 0, dp(8))
            isChecked = on
            setOnClickListener { if (on) isChecked = true else action() }
        }, MATCH_PARENT, WRAP_CONTENT)
    }

    private fun LinearLayout.item(title: String, value: String, action: () -> Unit) {
        val row = a.row().apply { pressable(action) }
        row.addView(a.label("", 16).apply {
            text = a.titled(title, value)
            setPadding(dp(6), dp(10), dp(6), dp(10))
        }, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f))
        row.addView(a.label("›", 22, muted).apply {
            setPadding(0, 0, dp(6), 0)
            importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
        })
        addView(row, MATCH_PARENT, WRAP_CONTENT)
    }

    private fun LinearLayout.note(text: String) = addView(a.label(text, 14, muted).apply { setPadding(dp(6), dp(6), dp(6), dp(8)) })

    private fun LinearLayout.toggle(title: String, on: Boolean, change: (Boolean) -> Unit) {
        addView(Switch(a).apply {
            text = title
            textSize = 16f
            setTextColor(ink)
            thumbTintList = ColorStateList(arrayOf(intArrayOf(android.R.attr.state_checked), intArrayOf()), intArrayOf(green, white))
            setPadding(dp(6), 0, dp(6), 0)
            isChecked = on
            setOnCheckedChangeListener { _, enabled -> change(enabled) }
        }, MATCH_PARENT, dp(52))
    }

    private fun save(block: Recognition.() -> Unit) {
        Recognition(a).block()
        refresh()
        changed()
    }

    fun refresh() {
        val settings = Recognition(a)
        val syncing = settings.session != null
        content.removeAllViews()
        fun select(block: Recognition.() -> Unit) {
            if (canSwitchSpeech()) save(block) else refresh()
        }
        section("Speech recognition") {
            choice("Azure MAI 2.5 Clean", "Microsoft receives audio. Fees may apply.", settings.azure) { select { azure = true } }
            choice("GigaAM v4", "Runs on this phone, in Russian and English.", !settings.azure && !settings.cohere) { select { cohere = false; azure = false } }
            choice("Cohere Nano", "14 languages with automatic detection. Runs on this phone.", !settings.azure && settings.cohere) { select { cohere = true; azure = false } }
            if (settings.azure) {
                item("Azure resource and key", settings.azureResource.ifEmpty { "Not set up. Diktant uses ${settings.offlineName}." }, ::azure)
            }
            if (missing > 0) item("Offline model", if (settings.configured) "Optional. Download ${mb(missing)} to dictate when Azure is unavailable."
                else "Download ${mb(missing)} to use ${settings.offlineName}.", speech)
        }
        section("Text cleanup") {
            choice("Off", "Insert the transcript without AI editing.", settings.editor !in listOf("groq", "ollama")) { save { editor = "raw" } }
            if (Engine.local) choice("On this phone", "Private and free. Takes a second or two longer.", settings.editor == "ollama") {
                if (settings.local.isFile) save { editor = "ollama" } else { refresh(); local() }
            }
            if (Engine.local && settings.editor == "ollama" && !settings.local.isFile)
                item("Cleanup model", "Not downloaded, so text isn’t edited. Tap to download ${mb(Downloads.MURMUR_BYTES)}.", local)
            choice("Groq", "Groq receives the transcript text. Fees may apply.", settings.editor == "groq") {
                if (settings.groqKey == null) groq(true) else save { editor = "groq" }
            }
            if (settings.editor == "groq") item("Groq API key", if (settings.groqKey == null) "Needed to edit text" else "Saved on this phone") { groq(false) }
            if (settings.editor == "ollama") {
                if (!Engine.local) note("Your computers use Ollama. This phone can’t run a cleanup model, so text isn’t edited.")
                else if (syncing) note("This choice is synced. Your computers use Ollama.")
            }
        }
        section("Dictation") {
            if (Build.VERSION.SDK_INT >= 33) item("Floating mic", floatingStatus, floating)
            toggle("Dictation sounds", settings.sounds) {
                settings.sounds = it
                if (it) Sounds.cue(uniffi.diktant_core.Cue.START)
            }
        }
        section("Sync") {
            item("Google Drive sync", when {
                Sync.reviewing -> "New device. Tap to review."
                Sync.waiting -> "Conflicting changes. Tap to review."
                syncing -> "On. Keys, dictionary and these choices are shared."
                else -> "Off"
            }) { Sync.show(a) }
        }
        section("Updates") {
            toggle("Automatic update checks", settings.checkUpdates) { settings.checkUpdates = it; changed() }
            val version = coreVersion()
            item("Check for updates", updateStatus.ifEmpty { "Diktant ${version.version} · Build ${version.build}" }, updates)
        }
    }

    private fun field(label: String, secret: Boolean) = EditText(a).apply {
        hint = label
        inputType = InputType.TYPE_CLASS_TEXT or
            if (secret) InputType.TYPE_TEXT_VARIATION_PASSWORD else InputType.TYPE_TEXT_VARIATION_URI
        setSingleLine()
        isSaveEnabled = false
        importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO
    }

    /** [store] returns true once the values are saved. */
    private fun keyDialog(title: String, note: String, fields: List<EditText>, remove: (() -> Unit)?, store: () -> Boolean) {
        val form = a.col().apply {
            setPadding(dp(20), dp(8), dp(20), 0)
            for (field in fields) addView(field)
        }
        val dialog = AlertDialog.Builder(a).setTitle(title).setMessage(note).setView(form)
            .setPositiveButton("Save", null).setNegativeButton("Cancel", null)
            .apply { if (remove != null) setNeutralButton("Remove key") { _, _ -> confirmRemoval(remove) } }.show()
        dialog.setOnDismissListener { fields.last().text.clear() }
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener { if (store()) dialog.dismiss() }
    }

    private fun confirmRemoval(remove: () -> Unit) {
        if (Recognition(a).session == null) return remove()
        AlertDialog.Builder(a).setTitle("Remove key from all devices?")
            .setMessage("Sync also removes it from your other devices. To remove it only here, sign out of sync first.")
            .setPositiveButton("Remove everywhere") { _, _ -> remove() }
            .setNegativeButton("Cancel", null).show()
    }

    private fun invalid(key: String) = key.isEmpty() || key.length > 1024 || key.any { it.code !in 33..126 }

    private fun azure() {
        val saved = Recognition(a).azureResource
        val name = field("Azure resource or project URL", false).apply { setText(saved) }
        val secret = field(if (saved.isEmpty()) "Azure API key" else "Replace saved Azure key", true)
        keyDialog("Azure", "Azure receives audio after Stop, including from the floating mic. Without a key or connection, Diktant uses your offline model if you have downloaded it.",
            listOf(name, secret), if (saved.isEmpty()) null else ({ save { removeAzure() } })) {
            val key = secret.text.toString().trim()
            val input = name.text.toString().trim()
            if (key.isEmpty() && input == saved && saved.isNotEmpty()) return@keyDialog true
            val label = azureResourceName(input)
            when {
                label.isBlank() -> name.error = "Enter an Azure resource name or Foundry project URL"
                invalid(key) -> secret.error = "Enter the API key for this resource"
                !Recognition(a).saveAzure(label, key) -> secret.error = "Couldn’t save the key on this phone"
                else -> { save {}; return@keyDialog true }
            }
            false
        }
    }

    private fun groq(enable: Boolean) {
        val saved = Recognition(a).groqKey != null
        val secret = field(if (saved) "Replace saved Groq key" else "Groq API key", true)
        keyDialog("Groq", "Groq receives the transcript text and must answer within a second. Otherwise Diktant keeps the original.",
            listOf(secret), if (saved) ({ save { removeGroq() } }) else null) {
            val key = secret.text.toString().trim()
            when {
                invalid(key) -> secret.error = "Enter your Groq API key"
                !Recognition(a).saveGroq(key) -> secret.error = "Couldn’t save the key on this phone"
                else -> { save { if (enable) editor = "groq" }; return@keyDialog true }
            }
            false
        }
    }
}
