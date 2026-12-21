package app.diktant

import android.content.Context
import android.content.res.ColorStateList
import android.graphics.*
import android.graphics.drawable.*
import android.text.*
import android.text.style.*
import android.view.*
import android.view.ViewGroup.LayoutParams.*
import android.widget.*
import kotlin.math.*

internal val ink = Color.rgb(22, 46, 42)
internal val muted = Color.rgb(89, 107, 101)
internal val green = Color.rgb(8, 94, 76)
internal val mint = Color.rgb(222, 241, 231)
internal val paper = Color.rgb(245, 247, 241)
internal val line = Color.rgb(220, 228, 219)
internal val red = Color.rgb(179, 52, 43)
internal val white = Color.WHITE

internal fun Context.dp(n: Int) = (n * resources.displayMetrics.density).roundToInt()

internal fun Context.surface(color: Int, radius: Int, border: Boolean = false) = GradientDrawable().apply {
    setColor(color)
    cornerRadius = dp(radius).toFloat()
    if (border) setStroke(dp(1), line)
}
internal fun Context.col() = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
internal fun Context.row() = LinearLayout(this).apply { gravity = Gravity.CENTER_VERTICAL }
internal fun Context.label(value: String, size: Int, color: Int = ink, bold: Boolean = false) = TextView(this).apply {
    text = value
    textSize = size.toFloat()
    setTextColor(color)
    typeface = Typeface.create(if (bold) "sans-serif-medium" else "sans-serif", Typeface.NORMAL)
}
internal fun Context.card() = col().apply {
    background = surface(white, 26, true)
    setPadding(dp(19), dp(8), dp(19), dp(12))
}
internal fun Context.rule() = View(this).apply { setBackgroundColor(line) }

internal fun View.show(value: Boolean) { visibility = if (value) View.VISIBLE else View.GONE }
internal fun LinearLayout.fill(view: View, weight: Float = 1f) {
    addView(view, if (orientation == LinearLayout.VERTICAL)
        LinearLayout.LayoutParams(MATCH_PARENT, 0, weight) else LinearLayout.LayoutParams(0, MATCH_PARENT, weight))
}

internal fun TextView.icon(res: Int, tint: Int, size: Int, top: Boolean = false) {
    val drawable = if (res == 0) null else context.getDrawable(res)?.mutate()?.apply {
        setBounds(0, 0, context.dp(size), context.dp(size))
        setTint(tint)
    }
    if (top) setCompoundDrawables(null, drawable, null, null) else setCompoundDrawables(drawable, null, null, null)
    compoundDrawablePadding = context.dp(if (top) 3 else if (size > 18) 8 else 5)
}

internal fun Context.button(name: String, size: Int = 17) = Button(this).apply {
    isAllCaps = false
    minimumWidth = 0
    minWidth = 0
    minimumHeight = 0
    setPadding(0, 0, 0, 0)
    letterSpacing = 0f
    textSize = size.toFloat()
    stateListAnimator = null
    gravity = Gravity.CENTER
    typeface = Typeface.create("sans-serif-medium", Typeface.NORMAL)
    text = name
}

internal fun Button.style(name: String, id: Int, fill: Int, color: Int = white, small: Boolean = false) {
    text = name
    setTextColor(color)
    background = RippleDrawable(ColorStateList.valueOf(0x25000000), context.surface(fill, if (small) 13 else 22), null)
    // Put both icon and label in the center of the button.
    val size = if (small) 16 else 21
    icon(id, color, size)
    fun center(width: Int) {
        val pad = if (id == 0) 0 else max(0, ((width - paint.measureText(name) - context.dp(size + 8)) / 2).toInt())
        if (paddingLeft != pad) setPadding(pad, 0, pad, 0)
    }
    (tag as? View.OnLayoutChangeListener)?.let(::removeOnLayoutChangeListener)
    val listener = View.OnLayoutChangeListener { _, left, _, right, _, _, _, _, _ -> center(right - left) }
    tag = listener
    addOnLayoutChangeListener(listener)
    center(width)
}

/** A title with a smaller explanation below it, read as one item by TalkBack. */
internal fun Context.titled(title: String, note: String): CharSequence = SpannableStringBuilder(title).apply {
    if (note.isEmpty()) return@apply
    val start = length
    append("\n").append(note)
    setSpan(AbsoluteSizeSpan(14, true), start, length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
    setSpan(ForegroundColorSpan(muted), start, length, Spanned.SPAN_EXCLUSIVE_EXCLUSIVE)
}

internal fun View.pressable(action: () -> Unit) {
    background = RippleDrawable(ColorStateList.valueOf(0x18000000), null, context.surface(white, 12))
    setOnClickListener { action() }
}

internal class Wave(ctx: Context, val live: Boolean) : View(ctx) {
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
