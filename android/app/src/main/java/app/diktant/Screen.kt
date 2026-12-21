package app.diktant

import android.app.Activity
import android.content.res.Configuration
import android.graphics.Color
import android.text.format.DateFormat
import android.view.*
import android.view.ViewGroup.LayoutParams.*
import android.widget.*
import java.util.Date
import kotlin.math.*

/** Home, Dictionary and Settings, matching the desktop apps. */
internal class Screen(private val a: Activity) {
    private fun dp(n: Int) = a.dp(n)
    val root = a.col()
    private val pages = FrameLayout(a)
    private val nav = a.row()
    private val tabs = ArrayList<TextView>()
    var tab = 0
        private set
    var opened: (Int) -> Unit = {}
    private var recording = false
    private var compact = false

    // Home
    private val home = a.col()
    private val header = a.row()
    private val privacy = a.label("", 13, muted)
    private val heading = a.label("Recent dictations", 16, ink, true)
    val clear = a.button("Clear all", 14)
    private val empty = a.col()
    private val emptyTitle = a.label("Loading speech model…", 23, ink, true)
    private val emptyHelp = a.label("", 15, muted)
    private val meter = Wave(a, true)
    private val timer = a.label("00:00", 32, green, true)
    private val live = a.col()
    private val preview = a.label("", 18).apply { setLineSpacing(dp(2).toFloat(), 1.1f) }
    private val scroll = ScrollView(a).apply { addView(preview) }
    private val list = ListView(a)
    val status = a.label("", 14, muted)
    private val buttons = a.row()
    private val gap = Space(a)
    val primary = a.button("Record")
    val secondary = a.button("Cancel", 16)
    var copy: (String) -> Unit = {}
    var retry: (Entry) -> Unit = {}
    var more: (Entry, View) -> Unit = { _, _ -> }

    // Shown on Home when the floating mic can't work.
    private val notice = a.row()
    private val noticeText = a.label("", 14)
    private val noticeFix = a.button("", 14)
    private val noticeClose = a.button("✕", 15)

    val dictionary = DictionaryPage(a)
    val settings = SettingsPage(a)

    private inner class Row {
        val time = a.label("", 13, muted)
        val text = a.label("", 17).apply { setLineSpacing(dp(2).toFloat(), 1.05f) }
        val issue = a.label("", 13, muted)
        val suggestion = a.label("", 15, ink)
        val copyButton = a.button("Copy", 14)
        val moreButton = ImageButton(a).apply {
            setImageResource(R.drawable.more)
            setColorFilter(green)
            background = a.surface(mint, 13)
            contentDescription = "More actions"
        }
        val view = a.col().apply {
            setPadding(0, dp(12), 0, dp(12))
            val tools = a.row()
            tools.fill(time)
            copyButton.style("Copy", R.drawable.copy, mint, green, true)
            tools.addView(copyButton, dp(92), dp(40))
            tools.addView(Space(a), dp(8), 1)
            tools.addView(moreButton, dp(48), dp(40))
            time.gravity = Gravity.CENTER_VERTICAL
            addView(text, MATCH_PARENT, WRAP_CONTENT)
            addView(issue.apply { setPadding(0, dp(5), 0, 0) }, MATCH_PARENT, WRAP_CONTENT)
            addView(suggestion.apply { setPadding(0, dp(9), 0, 0) }, MATCH_PARENT, WRAP_CONTENT)
            addView(tools, LinearLayout.LayoutParams(MATCH_PARENT, dp(40)).apply { topMargin = dp(8) })
            tag = this@Row
        }
    }

    private val rows = object : BaseAdapter() {
        override fun getCount() = History.items.size
        override fun getItem(position: Int) = History.items[position]
        override fun getItemId(position: Int) = position.toLong()
        override fun getView(position: Int, old: View?, parent: ViewGroup): View {
            val row = old?.tag as? Row ?: Row()
            val entry = getItem(position)
            row.time.text = DateFormat.getTimeFormat(a).format(Date(entry.time))
            row.text.text = if (entry.failed) "Recording not transcribed" else entry.text
            row.issue.text = entry.issue
            row.issue.show(entry.issue.isNotEmpty())
            row.suggestion.show(entry.suggestion != null)
            entry.suggestion?.let { edit ->
                row.suggestion.text = a.titled("Suggested edit · Tap to copy", edit)
                row.suggestion.setOnClickListener { copy(edit) }
            }
            row.copyButton.style(if (entry.failed) "Retry" else "Copy", if (entry.failed) 0 else R.drawable.copy, mint, green, true)
            row.copyButton.setOnClickListener { if (entry.failed) retry(entry) else copy(entry.text) }
            row.moreButton.setOnClickListener { more(entry, it) }
            return row.view
        }
    }

    init {
        root.setBackgroundColor(paper)
        root.isFocusableInTouchMode = true
        root.setOnApplyWindowInsetsListener { _, insets ->
            val b = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout() or WindowInsets.Type.ime())
            compact = insets.isVisible(WindowInsets.Type.ime())
            val h = max(dp(18), (a.resources.displayMetrics.widthPixels - dp(620)) / 2)
            root.setPadding(b.left + h, b.top + dp(6), b.right + h, b.bottom + dp(4))
            layout()
            insets
        }
        buildHome()
        for (page in listOf(home, dictionary.view, settings.view)) pages.addView(page, MATCH_PARENT, MATCH_PARENT)
        root.fill(pages)
        for ((i, item) in listOf("Home" to R.drawable.home, "Dictionary" to R.drawable.book, "Settings" to R.drawable.settings).withIndex()) {
            val tab = a.label(item.first, 12, muted, true).apply {
                gravity = Gravity.CENTER
                setPadding(0, dp(9), 0, 0)
                setOnClickListener { open(i) }
                accessibilityDelegate = object : View.AccessibilityDelegate() {
                    override fun onInitializeAccessibilityNodeInfo(host: View, info: android.view.accessibility.AccessibilityNodeInfo) {
                        super.onInitializeAccessibilityNodeInfo(host, info)
                        info.className = Button::class.java.name
                    }
                }
            }
            tabs.add(tab)
            nav.fill(tab)
        }
        root.addView(nav, MATCH_PARENT, dp(58))
        a.setContentView(root)
        // PhoneWindow needs its decor view before it can return a controller.
        val bars = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or
            WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
        a.window.insetsController?.setSystemBarsAppearance(bars, bars)
        open(0)
        root.requestFocus()
    }

    private fun buildHome() {
        header.addView(ImageView(a).apply {
            setImageResource(R.drawable.logo)
            background = a.surface(green, 12)
            clipToOutline = true
        }, dp(38), dp(38))
        header.fill(a.label("Diktant", 25, ink, true).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(11), 0, 0, 0)
            letterSpacing = -.025f
        })
        header.addView(privacy)
        home.addView(header, MATCH_PARENT, dp(62))

        notice.background = a.surface(mint, 16)
        notice.gravity = Gravity.CENTER_VERTICAL
        notice.setPadding(dp(14), dp(8), dp(8), dp(8))
        notice.addView(noticeText, LinearLayout.LayoutParams(0, WRAP_CONTENT, 1f).apply { marginEnd = dp(10) })
        notice.addView(noticeFix, dp(92), dp(44))
        noticeClose.setTextColor(muted)
        noticeClose.background = null
        noticeClose.contentDescription = "Dismiss"
        notice.addView(noticeClose, dp(44), dp(44))
        notice.show(false)
        home.addView(notice, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT).apply { bottomMargin = dp(10) })

        val card = a.card()
        val top = a.row()
        top.fill(heading.apply { gravity = Gravity.CENTER_VERTICAL })
        clear.style("Clear all", 0, white, muted, true)
        top.addView(clear, dp(76), dp(46))
        card.addView(top, MATCH_PARENT, dp(46))
        card.addView(a.rule(), MATCH_PARENT, dp(1))
        empty.gravity = Gravity.CENTER
        empty.addView(Wave(a, false), MATCH_PARENT, dp(134))
        for (text in listOf(emptyTitle, emptyHelp, timer)) text.gravity = Gravity.CENTER
        empty.addView(emptyTitle.apply { setPadding(0, dp(22), 0, dp(9)); letterSpacing = -.02f }, MATCH_PARENT, WRAP_CONTENT)
        empty.addView(emptyHelp.apply { setLineSpacing(dp(3).toFloat(), 1f) }, MATCH_PARENT, WRAP_CONTENT)
        card.fill(empty)
        list.adapter = rows
        list.divider = android.graphics.drawable.ColorDrawable(line)
        list.dividerHeight = dp(1)
        list.selector = android.graphics.drawable.ColorDrawable(Color.TRANSPARENT)
        list.isVerticalScrollBarEnabled = false
        card.fill(list)
        live.gravity = Gravity.CENTER
        live.addView(timer, MATCH_PARENT, dp(55))
        live.addView(meter, MATCH_PARENT, dp(66))
        card.fill(live)
        card.fill(scroll, 1.4f)
        home.fill(card)

        status.gravity = Gravity.CENTER
        status.setPadding(0, dp(7), 0, dp(7))
        status.minHeight = dp(48)
        status.accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
        home.addView(status, MATCH_PARENT, WRAP_CONTENT)
        buttons.fill(secondary)
        buttons.addView(gap, dp(12), MATCH_PARENT)
        buttons.fill(primary, 1.3f)
        home.addView(buttons, MATCH_PARENT, dp(60))
    }

    /** An empty [text] hides the card. Without [dismiss] it stays until the problem is fixed. */
    fun notice(text: CharSequence, action: String = "", fix: () -> Unit = {}, dismiss: (() -> Unit)? = null) {
        noticeText.text = text
        noticeFix.style(action, 0, green, white, true)
        noticeFix.setOnClickListener { fix() }
        noticeClose.setOnClickListener { dismiss?.invoke() }
        noticeClose.show(dismiss != null)
        layout()
    }

    private fun layout() {
        notice.show(noticeText.text.isNotEmpty() && !recording)
        // Stop stays reachable: no other page opens during a recording.
        nav.show(!compact && !recording)
        header.show(a.resources.configuration.let { it.orientation != Configuration.ORIENTATION_LANDSCAPE || it.screenHeightDp >= 510 })
        val some = History.items.isNotEmpty()
        live.show(recording)
        scroll.show(recording && preview.text.isNotEmpty())
        list.show(!recording && some)
        empty.show(!recording && !some)
        clear.show(!recording && some)
    }

    fun open(index: Int) {
        if (recording && index != 0) return
        tab = index
        for ((i, page) in listOf(home, dictionary.view, settings.view).withIndex()) page.show(i == index)
        for ((i, item) in tabs.withIndex()) {
            val color = if (i == index) green else muted
            item.setTextColor(color)
            item.icon(listOf(R.drawable.home, R.drawable.book, R.drawable.settings)[i], color, 22, true)
            item.isSelected = i == index
        }
        a.window.insetsController?.hide(WindowInsets.Type.ime())
        refresh()
        opened(index)
    }

    /** Shows current settings and history without moving the user. */
    fun refresh() {
        val settings = Recognition(a)
        val azure = settings.configured
        val groq = settings.cleanup == "groq" && settings.groqKey != null
        privacy.text = (if (azure) "Azure" else settings.offlineName) + if (groq) " + Groq" else if (azure) " · Cloud" else " · Offline"
        emptyHelp.text = if (azure) "Speak in any supported language.\nAzure receives audio after Stop."
            else "${settings.offlineName} runs on this phone.\nSet up Azure in Settings for more languages."
        rows.notifyDataSetChanged()
        if (tab == 1) dictionary.refresh()
        if (tab == 2) this.settings.refresh()
        layout()
    }

    fun top() = list.setSelection(0)

    fun downloading(what: String) {
        primary.style("Cancel", 0, Color.rgb(227, 232, 224), ink)
        primary.isEnabled = true
        primary.alpha = 1f
        secondary.show(false)
        gap.show(false)
        status.text = "Preparing $what…"
    }

    fun idle(ready: Boolean, message: String, retry: Boolean = false, download: Boolean = false) {
        recording = false
        emptyTitle.text = when {
            download -> "Speech model needed"
            retry -> "Speech model unavailable"
            ready -> "Ready to dictate"
            else -> "Loading speech model…"
        }
        heading.text = "Recent dictations"
        secondary.show(false)
        gap.show(false)
        status.text = message
        primary.isEnabled = ready || retry || download
        primary.alpha = if (primary.isEnabled) 1f else .5f
        primary.style(if (download) "Download" else if (retry) "Retry" else "Record", R.drawable.mark, green)
        refresh()
    }

    fun record() {
        open(0)
        recording = true
        preview.text = ""
        heading.text = "Recording"
        timer.text = "00:00"
        meter.reset()
        secondary.show(true)
        secondary.isEnabled = true
        gap.show(true)
        secondary.style("Cancel", 0, Color.rgb(227, 232, 224), ink)
        primary.style("Stop", R.drawable.stop, red)
        primary.isEnabled = true
        primary.alpha = 1f
        status.text = "Starting microphone…"
        layout()
    }

    fun level(frames: Int, rms: Double) {
        val sec = frames / 50
        timer.text = "%02d:%02d".format(sec / 60, sec % 60)
        meter.push(rms)
    }

    fun partial(text: String) {
        if (Recognition(a).configured) heading.text = "Local preview"
        preview.text = text
        scroll.show(recording && text.isNotEmpty())
        scroll.post { scroll.fullScroll(View.FOCUS_DOWN) }
    }

    fun finishing() {
        heading.text = "Transcribing"
        primary.isEnabled = false
        primary.alpha = .5f
        status.text = "Finishing the last phrase…"
    }
}
