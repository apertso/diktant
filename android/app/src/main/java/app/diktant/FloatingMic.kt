package app.diktant

import android.annotation.SuppressLint
import android.content.Context
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.PixelFormat
import android.graphics.drawable.GradientDrawable
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.WindowManager
import android.widget.ImageButton
import android.widget.FrameLayout
import android.widget.TextView
import kotlin.math.abs
import kotlin.math.roundToInt

private const val SIZE = 48
private const val WIDE = SIZE * 2 + 56

/** A single non-focusable window, only as large as the controls. */
@SuppressLint("ClickableViewAccessibility")
internal class FloatingMic(private val ctx: Context, tap: () -> Unit, discard: () -> Unit) {
    private val wm = ctx.getSystemService(WindowManager::class.java)
    private fun dp(value: Int) = ctx.dp(value)
    private val params = WindowManager.LayoutParams(
        dp(SIZE), dp(SIZE), WindowManager.LayoutParams.TYPE_ACCESSIBILITY_OVERLAY,
        WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL,
        PixelFormat.TRANSLUCENT
    ).apply {
        gravity = Gravity.TOP or Gravity.LEFT
        title = "Diktant microphone"
        softInputMode = WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING
    }
    private val root = FrameLayout(ctx)
    private val surface = GradientDrawable().apply {
        // The app logo's rounded square, also when expanded for recording.
        cornerRadius = dp(15).toFloat()
        setStroke(dp(1),Color.argb(70,255,255,255))
    }
    internal val action = ImageButton(ctx).apply {
        setBackgroundColor(Color.TRANSPARENT)
        setOnClickListener { tap() }
    }
    private val timer = TextView(ctx).apply {
        setTextColor(Color.WHITE)
        gravity = Gravity.CENTER
        textSize = 15f
    }
    internal val cancel = TextView(ctx).apply {
        setTextColor(Color.WHITE)
        text = "×"
        textSize = 28f
        gravity = Gravity.CENTER
        contentDescription = "Cancel dictation"
        setOnClickListener { discard() }
    }
    private val prefs = ctx.getSharedPreferences("floating",Context.MODE_PRIVATE)
    private var right = prefs.getBoolean("right",true)
    private var height = prefs.getFloat("height",.32f)
    private var expanded = false
    private var attached = false
    private val bounds get() = wm.currentWindowMetrics.bounds
    private val slop = ViewConfiguration.get(ctx).scaledTouchSlop

    init {
        root.background = surface
        // Keep the touch target attached throughout ACTION_UP and ACTION_CANCEL.
        // Removing it mid-dispatch sends another cancel into the same handler.
        root.addView(cancel,dp(SIZE),dp(SIZE))
        root.addView(timer,FrameLayout.LayoutParams(dp(56),dp(SIZE),Gravity.CENTER))
        root.addView(action,dp(SIZE),dp(SIZE))
        var sx = 0f
        var sy = 0f
        var x = 0
        var y = 0
        var moved = false
        action.setOnTouchListener { v, e ->
            when (e.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    sx = e.rawX
                    sy = e.rawY
                    x = params.x
                    y = params.y
                    moved = false
                }
                MotionEvent.ACTION_MOVE -> {
                    val dx = (e.rawX - sx).roundToInt()
                    val dy = (e.rawY - sy).roundToInt()
                    if (abs(dx) + abs(dy) > slop) moved = true
                    if (moved) {
                        params.x = (x + dx).coerceIn(0, maxOf(0,bounds.width() - params.width))
                        params.y = (y + dy).coerceIn(0, maxY())
                        update()
                    }
                }
                MotionEvent.ACTION_UP -> if (!moved) v.performClick() else {
                    right = e.rawX > bounds.width()/2
                    height = params.y.toFloat()/maxY()
                    prefs.edit().putBoolean("right",right).putFloat("height",height).apply()
                    arrange()
                }
                MotionEvent.ACTION_CANCEL -> arrange()
            }
            true
        }
        arrange()
    }

    private fun maxY() = maxOf(1,bounds.height() - dp(120))
    private fun update() {
        if (attached) wm.updateViewLayout(root,params)
    }
    fun arrange() {
        // Stop stays at the tap location on both edges, independent of locale.
        action.layoutParams = FrameLayout.LayoutParams(dp(SIZE),dp(SIZE),if (right) Gravity.RIGHT else Gravity.LEFT)
        cancel.layoutParams = FrameLayout.LayoutParams(dp(SIZE),dp(SIZE),if (right) Gravity.LEFT else Gravity.RIGHT)
        cancel.visibility = if (expanded) View.VISIBLE else View.GONE
        timer.visibility = cancel.visibility
        params.width = dp(if (expanded) WIDE else SIZE)
        params.x = if (right) maxOf(0,bounds.width() - params.width - dp(12)) else dp(12)
        params.y = (maxY()*height).roundToInt()
        update()
    }

    fun show() {
        if (attached) return
        idle()
        wm.addView(root,params)
        attached = true
    }

    fun hide() {
        if (attached) wm.removeViewImmediate(root)
        attached = false
    }

    fun idle() {
        expanded = false
        root.keepScreenOn = false
        surface.setColor(0xff085e4c.toInt())
        action.setImageResource(R.drawable.mark)
        action.imageTintList = ColorStateList.valueOf(0xffe0ffab.toInt())
        action.contentDescription = "Start dictation"
        action.alpha = 1f
        action.isEnabled = true
        arrange()
    }

    fun recording() {
        expanded = true
        root.keepScreenOn = true
        surface.setColor(0xffab3229.toInt())
        action.setImageResource(R.drawable.stop)
        action.imageTintList = ColorStateList.valueOf(Color.WHITE)
        action.contentDescription = "Stop and insert dictation"
        timer.text = "00:00"
        arrange()
    }

    fun level(frames: Int, rms: Double) {
        val sec = frames / 50
        timer.text = "%02d:%02d".format(sec / 60,sec % 60)
        action.alpha = (.70 + rms / 1400).coerceAtMost(1.0).toFloat()
    }

    fun finishing() {
        timer.text = "…"
        action.isEnabled = false
        action.alpha = .5f
    }
}
