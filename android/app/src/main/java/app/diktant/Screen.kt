package app.diktant

import android.app.Activity
import android.content.Context
import android.content.res.ColorStateList
import android.graphics.*
import android.graphics.drawable.*
import android.text.InputType
import android.view.*
import android.view.ViewGroup.LayoutParams.*
import android.view.inputmethod.EditorInfo
import android.widget.*
import kotlin.math.*

private val ink = Color.rgb(22, 46, 42)
private val muted = Color.rgb(89, 107, 101)
private val green = Color.rgb(8, 94, 76)
private val mint = Color.rgb(222, 241, 231)
private val paper = Color.rgb(245, 247, 241)
private val line = Color.rgb(220, 228, 219)
private val red = Color.rgb(179, 52, 43)
private val white = Color.WHITE

internal fun Context.dp(n: Int) = (n * resources.displayMetrics.density).roundToInt()
private fun TextView.icon(res: Int, tint: Int, size: Int) {
    val drawable = if (res == 0) null else context.getDrawable(res)?.mutate()?.apply {
        setBounds(0, 0, context.dp(size), context.dp(size))
        setTint(tint)
    }
    setCompoundDrawables(drawable, null, null, null)
    compoundDrawablePadding = context.dp(if (size > 18) 8 else 5)
}

private class Wave(ctx: Context, val live: Boolean) : View(ctx) {
    private val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply { strokeCap = Paint.Cap.ROUND }
    private val samples = FloatArray(43)
    fun push(rms: Double) {
        samples.copyInto(samples, 0, 1)
        samples[samples.lastIndex] = (ln(1 + rms / 40) / 4.2).toFloat().coerceIn(0f,1f)
        invalidate()
    }
    fun reset() { samples.fill(0f); invalidate() }
    override fun onDraw(canvas: Canvas) {
        val x = width / 2f
        val y = height / 2f
        if (live) {
            val pitch = width.toFloat() / samples.size
            paint.strokeWidth = pitch * .48f
            for ((i, sample) in samples.withIndex()) {
                val h = max(1f, sample * y * .86f)
                paint.color = if (sample < .035f) 0xffc7dad1.toInt() else green
                canvas.drawLine((i+.5f)*pitch,y-h,(i+.5f)*pitch,y+h,paint)
            }
        } else {
            val d = min(width/230f, height/136f)
            canvas.translate(x,y)
            canvas.scale(d,d)
            paint.color = 0xfff1f8ed.toInt()
            canvas.drawCircle(0f,0f,67f,paint)
            paint.color = mint
            canvas.drawCircle(0f,0f,51f,paint)
            paint.color = green
            canvas.drawRoundRect(-34f,-32f,34f,29f,20f,20f,paint)
            canvas.drawPath(Path().apply {
                moveTo(-4f,25f); lineTo(-20f,38f); lineTo(-20f,22f); close()
            },paint)
            paint.strokeWidth = 4.5f
            paint.color = 0xffddff9f.toInt()
            for ((i, h) in listOf(3f,9f,16f,8f,4f).withIndex()) {
                canvas.drawLine(9f*(i-2),-h-1,9f*(i-2),h-1,paint)
            }
            paint.strokeWidth = 3.5f
            paint.color = 0xff90bcaa.toInt()
            for ((i,h) in listOf(2f,8f,12f,4f,2f).withIndex()) {
                for (side in listOf(-1,1)) canvas.drawLine((61f+i*9)*side,-h,(61f+i*9)*side,h,paint)
            }
        }
    }
}

internal class Screen(private val a: Activity) {
    private fun dp(n: Int) = a.dp(n)
    private fun surface(color: Int, radius: Int, border: Boolean = false) = GradientDrawable().apply {
        setColor(color)
        cornerRadius = dp(radius).toFloat()
        if (border) setStroke(dp(1), line)
    }
    private fun col() = LinearLayout(a).apply { orientation = LinearLayout.VERTICAL }
    private fun row() = LinearLayout(a).apply { gravity = Gravity.CENTER_VERTICAL }
    private fun label(value: String, size: Int, color: Int = ink, bold: Boolean = false) = TextView(a).apply {
        text = value
        textSize = size.toFloat()
        setTextColor(color)
        gravity = Gravity.CENTER
        typeface = Typeface.create(if (bold) "sans-serif-medium" else "sans-serif", Typeface.NORMAL)
    }
    private fun View.show(value: Boolean) { visibility = if (value) View.VISIBLE else View.GONE }
    private fun LinearLayout.fill(view: View, weight: Float = 1f) {
        addView(view, if (orientation == LinearLayout.VERTICAL)
            LinearLayout.LayoutParams(MATCH_PARENT,0,weight) else LinearLayout.LayoutParams(0,MATCH_PARENT,weight))
    }
    private fun button(name: String, size: Int = 17) = Button(a).apply {
        isAllCaps = false
        minimumWidth = 0
        minWidth = 0
        minimumHeight = 0
        setPadding(0,0,0,0)
        letterSpacing = 0f
        textSize = size.toFloat()
        stateListAnimator = null
        gravity = Gravity.CENTER
        typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
        text = name
    }
    private fun Button.style(name: String, id: Int, fill: Int, color: Int = white, small: Boolean = false) {
        text = name
        setTextColor(color)
        background = RippleDrawable(ColorStateList.valueOf(0x25000000),surface(fill, if (small) 13 else 22),null)
        // Put both icon and label in the center of the button.
        val w = if (small) 16 else 21
        icon(id, color, w)
        val pad = if (id == 0) 0 else max(0, ((width - paint.measureText(name) - dp(w+8))/2).toInt())
        setPadding(pad,0,pad,0)
        setOnLayoutChangeListenerForIcon(id, name, w)
    }
    private var iconListeners = mutableMapOf<Button,View.OnLayoutChangeListener>()
    private fun Button.setOnLayoutChangeListenerForIcon(id: Int, name: String, w: Int) {
        iconListeners.remove(this)?.let { removeOnLayoutChangeListener(it) }
        if (id == 0) return
        val listener = View.OnLayoutChangeListener { _, left, _, right, _, _, _, _, _ ->
            val pad = max(0, ((right-left - paint.measureText(name) - dp(w+10))/2).toInt())
            if (paddingLeft != pad) setPadding(pad,0,pad,0)
        }
        iconListeners[this] = listener
        addOnLayoutChangeListener(listener)
    }
    private val root = col()
    private val header = row()
    private val heading = label("Transcript",15,ink,true)
    private val count = label("",13,muted)
    private val idle = col()
    private val idleTitle = label("Loading speech model…",23,ink,true)
    private val speechHelp = label("",15,muted)
    val recognition = button("Speech settings",14)
    private val recognizer get() = if (Recognition(a).configured) "Azure MAI 2.5" else "GigaAM · Offline"
    private val meter = Wave(a,true)
    private val timer = label("00:00",32,green,true)
    private val live = col()
    private val tools = row()
    private val floatingTools = row()
    val floating = button("Set up floating mic",15)
    val recover = button("Last dictation",14)
    private val buttons = row()
    private val gap = Space(a)
    val status = label("",14,muted)
    val original = button("Original",14)
    val undo = button("Undo",14)
    val polish = button("Polish",14)
    val primary = button("Record")
    val secondary = button("Cancel",16)
    val editor = EditText(a).apply {
        setBackgroundColor(Color.TRANSPARENT)
        gravity = Gravity.START or Gravity.TOP
        inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or
            InputType.TYPE_TEXT_FLAG_CAP_SENTENCES or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
        imeOptions = EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING or EditorInfo.IME_FLAG_NO_EXTRACT_UI
        importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS
        isSaveEnabled = false
        isVerticalScrollBarEnabled = true
        setTextColor(ink)
        setHintTextColor(muted)
        setPadding(0,dp(8),0,dp(8))
        setLineSpacing(dp(2).toFloat(),1.1f)
        textSize = 19f
        isLongClickable = true
        contentDescription = "Dictated text"
    }
    val preview = label("",18).apply {
        gravity = Gravity.TOP or Gravity.START
        setLineSpacing(dp(2).toFloat(),1.1f)
    }
    private val scroll = ScrollView(a).apply { addView(preview) }

    init {
        root.setBackgroundColor(paper)
        root.isFocusableInTouchMode = true
        root.setOnApplyWindowInsetsListener { _, insets ->
            val b = insets.getInsets(WindowInsets.Type.systemBars() or WindowInsets.Type.displayCutout() or WindowInsets.Type.ime())
            val compact = insets.isVisible(WindowInsets.Type.ime()) || a.resources.configuration.screenHeightDp < 510
            val h = max(dp(18), (a.resources.displayMetrics.widthPixels - dp(620))/2)
            root.setPadding(b.left+h,b.top+dp(if(compact) 4 else 8),b.right+h,b.bottom+dp(if(compact) 6 else 18))
            header.show(!compact)
            floatingTools.show(!compact)
            insets
        }
        header.addView(ImageView(a).apply {
            setImageResource(R.drawable.logo)
            background = surface(green,12)
            clipToOutline = true
        },dp(38),dp(38))
        header.fill(label("Diktant",25,ink,true).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(11),0,0,0)
            letterSpacing = -.025f
        })
        header.addView(recognition.apply {
            style("Speech settings",0,mint,green,true)
            setPadding(dp(12),0,dp(12),0)
        },WRAP_CONTENT,dp(46))
        root.addView(header,MATCH_PARENT,dp(71))
        if (android.os.Build.VERSION.SDK_INT >= 33) {
            floatingTools.fill(floating,1.35f)
            floatingTools.fill(recover)
            recover.style("Last dictation",0,white,green,true)
            root.addView(floatingTools,MATCH_PARENT,dp(46))
        }
        val card = col().apply {
            background = surface(white,26,true)
            setPadding(dp(19),dp(8),dp(19),dp(12))
        }
        root.fill(card)
        (card.layoutParams as LinearLayout.LayoutParams).topMargin = dp(10)
        val top = row()
        top.addView(heading)
        top.fill(Space(a))
        top.addView(count)
        card.addView(top,MATCH_PARENT,dp(46))
        card.addView(View(a).apply { setBackgroundColor(line) },MATCH_PARENT,dp(1))
        idle.gravity = Gravity.CENTER
        idle.addView(Wave(a,false),MATCH_PARENT,dp(134))
        idle.addView(idleTitle.apply {
            setPadding(0,dp(22),0,dp(9))
            letterSpacing = -.02f
        })
        idle.addView(speechHelp.apply {
            setLineSpacing(dp(3).toFloat(),1f)
            setPadding(0,0,0,dp(36))
        })
        card.fill(idle)
        card.fill(editor)
        live.gravity = Gravity.CENTER
        live.addView(timer,MATCH_PARENT,dp(55))
        live.addView(meter,MATCH_PARENT,dp(66))
        card.fill(live)
        card.fill(scroll,1.4f)
        tools.fill(undo)
        tools.fill(original)
        tools.fill(polish,1.15f)
        card.addView(tools,MATCH_PARENT,dp(48))
        undo.style("Undo",R.drawable.undo,white,green,true)
        original.style("Original",0,white,green,true)
        polish.style("Polish",R.drawable.spark,mint,green,true)
        status.setPadding(0,dp(7),0,dp(7))
        status.minHeight = dp(52)
        status.accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
        root.addView(status,MATCH_PARENT,WRAP_CONTENT)
        buttons.fill(secondary)
        buttons.addView(gap,dp(12),MATCH_PARENT)
        buttons.fill(primary,1.3f)
        root.addView(buttons,MATCH_PARENT,dp(64))
        a.setContentView(root)
        // PhoneWindow needs its decor view before it can return a controller.
        val bars = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or
            WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
        a.window.insetsController?.setSystemBarsAppearance(bars, bars)
        root.requestFocus()
    }

    fun floatingStatus(label: String) {
        floating.style(label,R.drawable.mic,mint,green,true)
        recover.show(LastDictation.draft != null)
    }

    fun downloading(what: String) {
        recognition.isEnabled = false
        primary.style("Cancel",0,Color.rgb(227,232,224),ink)
        primary.isEnabled = true
        primary.alpha = 1f
        secondary.show(false)
        gap.show(false)
        status.text = "Preparing $what…"
    }

    fun idle(hasDraft: Boolean, ready: Boolean, message: String, retry: Boolean = false, download: Boolean = false) {
        recognition.isEnabled = ready || retry || download
        speechHelp.text = if (Recognition(a).configured)
            "Speak in any supported language.\nAzure receives audio after Stop."
        else "GigaAM runs on this phone.\nChoose Azure for multilingual dictation."
        floating.isEnabled = true
        recover.isEnabled = true
        idle.show(!hasDraft)
        idleTitle.text = when {
            download -> "Speech model needed"
            retry -> "Speech model unavailable"
            ready -> "Ready to dictate"
            else -> "Loading speech model…"
        }
        live.show(false)
        scroll.show(false)
        editor.show(hasDraft)
        tools.show(hasDraft)
        heading.text = "Transcript"
        count.text = if (hasDraft) "" else recognizer
        secondary.show(hasDraft)
        gap.show(hasDraft)
        status.text = message
        primary.isEnabled = ready || retry || hasDraft || download
        primary.alpha = if (primary.isEnabled) 1f else .5f
        if (hasDraft) {
            secondary.style(if (download) "Download" else if (retry) "Retry" else "Record",R.drawable.mic,mint,green)
            secondary.isEnabled = ready || retry || download
            primary.style("Copy",R.drawable.copy,green)
        } else {
            primary.style(if (download) "Download" else if (retry) "Retry" else "Record",R.drawable.mic,green)
        }
    }

    fun record() {
        recognition.isEnabled = false
        floating.isEnabled = false
        recover.isEnabled = false
        editor.clearFocus()
        a.window.insetsController?.hide(WindowInsets.Type.ime())
        idle.show(false)
        editor.show(false)
        tools.show(false)
        live.show(true)
        scroll.show(false)
        preview.text = ""
        heading.text = "Recording"
        count.text = recognizer
        timer.text = "00:00"
        meter.reset()
        secondary.show(true)
        secondary.isEnabled = true
        gap.show(true)
        secondary.style("Cancel",0,Color.rgb(227,232,224),ink)
        primary.style("Stop",R.drawable.stop,red)
        primary.isEnabled = true
        primary.alpha = 1f
        status.text = "Starting microphone…"
    }

    fun level(frames: Int, rms: Double) {
        val sec = frames / 50
        timer.text = "%02d:%02d".format(sec / 60, sec % 60)
        meter.push(rms)
    }

    fun showPartial(text: String) {
        if (Recognition(a).configured) heading.text = "Local preview"
        scroll.show(true)
        preview.text = text
        scroll.post { scroll.fullScroll(View.FOCUS_DOWN) }
    }

    fun finishing() {
        heading.text = "Transcribing"
        status.text = "Finishing the last phrase…"
        primary.isEnabled = false
        primary.alpha = .5f
    }

    fun actions(canUndo: Boolean, canRestore: Boolean, polishing: Boolean) {
        undo.isEnabled = canUndo
        undo.alpha = if (canUndo) 1f else .38f
        original.isEnabled = canRestore
        original.alpha = if (canRestore) 1f else .38f
        val label = if (polishing) "Cancel" else "Polish"
        if (polish.text != label) polish.style(label,if(polishing) 0 else R.drawable.spark,mint,green,true)
        val n = editor.text.toString().trim().let { if (it.isEmpty()) 0 else it.split(Regex("""\s+""")).size }
        count.text = if (n == 1) "1 word" else "$n words"
        primary.isEnabled = n > 0
        primary.alpha = if (n > 0) 1f else .45f
    }
}

