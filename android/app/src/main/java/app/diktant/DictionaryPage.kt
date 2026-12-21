package app.diktant

import android.app.Activity
import android.graphics.Color
import android.text.Editable
import android.text.InputType
import android.text.TextWatcher
import android.view.Gravity
import android.view.View
import android.view.ViewGroup.LayoutParams.*
import android.view.inputmethod.EditorInfo
import android.widget.*

/** Whole-word replacements, shared with the desktop apps through sync. */
internal class DictionaryPage(private val a: Activity) {
    private fun dp(n: Int) = a.dp(n)
    val view = a.col()
    /** The user saved or removed an entry. */
    var changed: () -> Unit = {}
    private fun field(label: String, action: Int) = EditText(a).apply {
        hint = label
        textSize = 17f
        setTextColor(ink)
        setHintTextColor(muted)
        setSingleLine()
        inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        imeOptions = action or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
        importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO
        background = a.surface(white, 14, true)
        setPadding(dp(14), 0, dp(14), 0)
    }
    val heard = field("What Diktant hears", EditorInfo.IME_ACTION_NEXT)
    val written = field("How to write it", EditorInfo.IME_ACTION_DONE)
    val save = a.button("Add", 16)
    private val list = a.col()
    private val none = a.label("No custom phrases yet.\nTry adding a name you often have to correct.", 15, muted).apply {
        gravity = Gravity.CENTER
        setPadding(0, dp(36), 0, dp(36))
    }

    init {
        view.addView(a.label("Dictionary", 25, ink, true).apply { gravity = Gravity.CENTER_VERTICAL }, MATCH_PARENT, dp(62))
        view.addView(a.label("Set how Diktant writes names, terms and phrases after transcription.", 15, muted))
        view.addView(heard, LinearLayout.LayoutParams(MATCH_PARENT, dp(50)).apply { topMargin = dp(14) })
        view.addView(written, LinearLayout.LayoutParams(MATCH_PARENT, dp(50)).apply { topMargin = dp(8) })
        view.addView(save, LinearLayout.LayoutParams(MATCH_PARENT, dp(50)).apply { topMargin = dp(8); bottomMargin = dp(12) })
        val card = a.card()
        card.fill(ScrollView(a).apply { addView(list) })
        view.fill(card)
        val watch = object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) {}
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) {}
            override fun afterTextChanged(s: Editable) = action()
        }
        heard.addTextChangedListener(watch)
        written.addTextChangedListener(watch)
        written.setOnEditorActionListener { _, _, _ -> if (save.isEnabled) save.performClick(); true }
        save.setOnClickListener { store() }
        action()
    }

    private fun action() {
        val key = heard.text.toString().trim()
        save.isEnabled = key.isNotEmpty() && written.text.isNotBlank()
        save.alpha = if (save.isEnabled) 1f else .5f
        save.style(if (key in Recognition(a).dictionary) "Update" else "Add", 0, green)
    }

    private fun store() {
        val key = heard.text.toString().trim()
        if ('=' in key) { heard.error = "Remove the = sign"; return }
        val settings = Recognition(a)
        settings.dictionary = settings.dictionary + (key to written.text.toString().trim())
        heard.text.clear()
        written.text.clear()
        heard.requestFocus()
        refresh()
        changed()
    }

    fun refresh() {
        val entries = Recognition(a).dictionary.toSortedMap()
        list.removeAllViews()
        if (entries.isEmpty()) list.addView(none, MATCH_PARENT, WRAP_CONTENT)
        for ((key, value) in entries) {
            if (list.childCount > 0) list.addView(a.rule(), MATCH_PARENT, dp(1))
            val row = a.row()
            row.addView(a.label("", 16).apply {
                text = a.titled(value, "Heard as “$key”")
                contentDescription = "$key, written as $value"
                setPadding(0, dp(10), dp(8), dp(10))
                pressable {
                    heard.setText(key)
                    written.setText(value)
                    written.requestFocus()
                    written.setSelection(value.length)
                }
            }, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f))
            row.addView(ImageButton(a).apply {
                setImageResource(R.drawable.trash)
                setColorFilter(muted)
                setBackgroundColor(Color.TRANSPARENT)
                contentDescription = "Remove $key"
                setOnClickListener {
                    val settings = Recognition(a)
                    settings.dictionary = settings.dictionary - key
                    refresh()
                    changed()
                }
            }, dp(48), dp(48))
            list.addView(row, MATCH_PARENT, WRAP_CONTENT)
        }
        action()
    }
}
