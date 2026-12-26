package app.airhand.android.ui.session

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Rect
import android.graphics.RectF
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.Choreographer
import android.view.DisplayCutout
import android.view.HapticFeedbackConstants
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.PointerIcon
import android.view.RoundedCorner
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.ViewConfiguration
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import android.widget.FrameLayout
import androidx.annotation.RequiresApi
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import app.airhand.android.controller.CursorState
import app.airhand.android.controller.Input
import app.airhand.android.data.GameLayout
import app.airhand.android.data.GameStick
import app.airhand.android.data.ScaleMode
import app.airhand.android.data.WheelMode
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sign

/**
 * 远程画面：SurfaceView 走硬件合成器（HWC）零拷贝直出解码画面，跳过 HWUI GPU 离屏合成与三缓冲，
 * 显著降低高刷平板（120/144Hz）显示延迟；上面叠一层画指针、点按反馈和游戏按键。
 *
 * * 画面按比例缩放到视图里（[content] 是画面在视图里的位置），可以双指放大 / 移动；
 * * 触摸交给 [Gestures]（消费全量 `MotionEvent.historySize` 采样 + Choreographer 120Hz 惯性驱动）；
 * * 外接鼠标、键盘走零 JSON 原生快路径直接对应远端的鼠标、键盘；
 * * 被控端的光标隐藏了（游戏里转视角等）或者打开了锁定鼠标：发相对移动（[relative]）。
 *   外接鼠标这时被抓住（Android 8+ 的 pointer capture：系统指针隐藏、不会碰到屏幕边停下），
 *   发鼠标的原始移动量；触摸按画面大小换算成被控端的像素；
 * * 软键盘的输入经 [RemoteInputConnection] 交给 [KeyboardController]；
 * * 开着游戏按键（[setGame]）时，落在按钮上的手指归 [GameControls]，其余的手指照常交给 [Gestures]；
 *   编辑方案时（[editor]）触摸都交给 [LayoutEditor]，不发给对方。
 */
@SuppressLint("ViewConstructor")
class RemoteView(context: Context, private val host: Host) : FrameLayout(context), SurfaceHolder.Callback {

    interface Host {
        fun onSurface(surface: Surface?)
        fun onViewportChanged()

        /** 画面放大了 / 缩回去了：整个画面现在显示多大（本机像素），用来向对方要更清楚的画面 */
        fun onZoom(zoomed: Boolean, shownW: Float, shownH: Float)
        fun onInput(events: List<Any>, now: Boolean)
        fun onKey(code: String, down: Boolean) = onInput(listOf(Input.key(code, down)), true)
        fun onMouseMove(nx: Float, ny: Float) = onInput(listOf(Input.move(nx, ny)), false)
        fun onMouseDelta(dx: Int, dy: Int) = onInput(listOf(Input.delta(dx, dy)), false)
        fun onMouseButton(button: String, down: Boolean) = onInput(listOf(Input.button(button, down)), true)
        fun onWheel(dx: Int, dy: Int) = onInput(listOf(Input.wheel(dx, dy)), false)
        fun onToggleScreenPin() {}
        val isLive: Boolean
        val keyboard: KeyboardController
    }

    private val surfaceView = SurfaceView(context)
    private val overlay = Overlay(context)
    private val gameLayer = GameLayer(context, this)

    private var videoW = 0
    private var videoH = 0
    private val content = RectF()
    private var margins = ScreenMargins()
    private val windowLocation = IntArray(2)
    internal val viewportWidth get() = width - margins.left - margins.right
    internal val viewportHeight get() = height - margins.top - margins.bottom
    internal var extraMarginPercent = 0
        set(value) {
            if (field == value) return
            field = value
            updateViewport(resetZoom = true)
        }
    private val metrics = resources.displayMetrics
    private val density = metrics.density
    private val viewConfig = ViewConfiguration.get(context)
    private val touchSlop = viewConfig.scaledTouchSlop.toFloat()

    /** 只看画面（电视）：不处理触摸、不发送输入 */
    var interactive = true

    /** 外接鼠标与 POGO/蓝牙触控板是否发给远端（false 时完全留给平板本机） */
    var externalPointerToRemote = true
        set(v) {
            if (field == v) return
            field = v
            if (!v) {
                smooth.cancel()
                releaseMouseButtons()
                resetCapturedTouchpad()
                updateCapture()
            } else {
                updateCapture()
            }
        }

    /** 外接物理键盘是否发给远端（false 时完全留给平板本机） */
    var externalKeyboardToRemote = true
        set(v) {
            if (field == v) return
            field = v
            if (!v) {
                host.keyboard.releaseKeys()
                imeBypass.clear()
            }
        }

    /** 弹出软键盘时为 true（这时视图才是一个"编辑框"） */
    var keyboardWanted = false

    private val main = Handler(Looper.getMainLooper())
    private val timers = object : Gestures.Timers {
        override fun after(ms: Long, r: () -> Unit): Any {
            val runnable = Runnable { r() }
            main.postDelayed(runnable, ms)
            return runnable
        }

        override fun cancel(token: Any?) {
            (token as? Runnable)?.let { main.removeCallbacks(it) }
        }
    }

    /** Choreographer VSync 驱动器：让触控板 120Hz/144Hz 惯性滚动严丝合缝贴合屏幕刷新节拍 */
    private val frameDriver = object : Gestures.FrameDriver {
        override fun postFrame(r: (frameTimeMs: Long) -> Unit): Any {
            val cb = Choreographer.FrameCallback { frameTimeNanos -> r(frameTimeNanos / 1_000_000L) }
            Choreographer.getInstance().postFrameCallback(cb)
            return cb
        }

        override fun cancel(token: Any?) {
            (token as? Choreographer.FrameCallback)?.let { Choreographer.getInstance().removeFrameCallback(it) }
        }
    }

    val gestures = Gestures(
        out = object : Gestures.Out {
            override fun toRemote(x: Float, y: Float): Pair<Float, Float>? {
                if (content.width() <= 0f || content.height() <= 0f) return null
                return ((x - content.left) / content.width()).coerceIn(0f, 1f) to ((y - content.top) / content.height()).coerceIn(0f, 1f)
            }

            override fun contentSize() = content.width() to content.height()
            override fun move(nx: Float, ny: Float) {
                followVirtualMouse()
                overlay.invalidate()
                host.onMouseMove(nx, ny)
            }

            override fun delta(nx: Float, ny: Float) {
                // 画面宽 / 高的几分之几 → 被控端的像素（不知道对方屏幕多大时按画面的大小）
                val (w, h) = remoteSize ?: (videoW to videoH)
                sendDelta(nx * w, ny * h)
            }

            override fun button(button: String, down: Boolean) = host.onMouseButton(button, down)
            override fun wheel(dx: Int, dy: Int) = host.onWheel(dx, dy)
            override fun zoom(factor: Float, fx: Float, fy: Float) = zoomBy(factor, fx, fy)
            override fun pan(dx: Float, dy: Float) = panBy(dx, dy)
            override fun follow() = followCursor()
            override fun haptic() {
                performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
            }

            override fun ripple(x: Float, y: Float) = overlay.ripple(x, y)
            override fun key(code: String, down: Boolean) = host.onKey(code, down)
            override fun chord(codes: List<String>) {
                for (c in codes) host.onKey(c, true)
                for (c in codes.asReversed()) host.onKey(c, false)
            }

            override fun touch(id: Int, phase: String, nx: Float, ny: Float) =
                host.onInput(listOf(Input.touch(id, phase, nx, ny)), phase != Gestures.MOVE)

            override fun toggleScreenPin() = host.onToggleScreenPin()
        },
        timers = timers,
        slop = touchSlop,
        density = density,
        xdpi = metrics.xdpi.takeIf { it > 72f } ?: (density * 160f),
        ydpi = metrics.ydpi.takeIf { it > 72f } ?: (density * 160f),
        frameDriver = frameDriver,
    )

    /** 游戏按钮可以放的地方：视图去掉刘海，留一点边（[updateGameArea]） */
    private val gameGeo = GameGeometry(density)

    /** 游戏按键发出去的输入：按键、鼠标点击、滚轮均直通零 JSON 快路径 */
    val game: GameControls = GameControls(object : GameControls.Out {
        override fun key(code: String, down: Boolean) = host.onKey(code, down)
        override fun button(button: String, down: Boolean) = host.onMouseButton(button, down)
        override fun wheel(dy: Int) = host.onWheel(0, dy)
        override fun look(dx: Float, dy: Float) = lookBy(dx, dy)
        override fun haptic() {
            performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY)
        }

        override fun changed() {
            gameLayer.invalidate()
            // 按着鼠标键的按钮（开火、右键转视角）和按着外接鼠标的键一样算（updateRelative）
            if (gameMouse != game.holdsMouse) {
                gameMouse = game.holdsMouse
                updateRelative()
            }
        }
    }, timers, gameGeo, touchSlop)

    private var gameMouse = false

    /** 转视角的灵敏度（方案里的） */
    private var lookGain = 1f

    /** 正在编辑的方案：触摸都交给它，不发给对方 */
    var editor: LayoutEditor? = null
        set(v) {
            if (field === v) return
            field = v
            if (v != null) {
                game.releaseAll()
                gestures.cancel()
                freeIds.clear()
            }
            updateCapture()
            gameLayer.invalidate()
        }

    init {
        setBackgroundColor(Color.BLACK)
        clipChildren = true
        surfaceView.setZOrderOnTop(false)
        setOnApplyWindowInsetsListener { _, insets ->
            post { if (isAttachedToWindow) updateViewport(resized = true) }
            insets
        }
        surfaceView.holder.addCallback(this)
        addView(surfaceView, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        addView(overlay, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        addView(gameLayer, LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT))
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) defaultFocusHighlightEnabled = false
        isFocusable = true
        isFocusableInTouchMode = true
    }

    // ───────────────────────────── 画面 ─────────────────────────────

    override fun surfaceCreated(holder: SurfaceHolder) {
        host.onSurface(holder.surface)
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
        // 缩放/平移调整 SurfaceView 布局边界时无需重建 MediaCodec
    }

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        // VideoDecoder.setSurface(null) 会同步等待 MediaCodec 释放后再返回，确保绝不向已销毁 Surface 渲染
        host.onSurface(null)
    }

    fun setVideoSize(w: Int, h: Int) {
        if (w == videoW && h == videoH) return
        // 放大着、画面只是换了分辨率（放大之后向对方要了更清楚的画面，宽高比没变）：保持放大倍数和位置
        val keep = zoomed && scaleMode == ScaleMode.FIT && w > 0 && h > 0 && videoW > 0 && videoH > 0 &&
            content.width() > 0f && abs(w.toFloat() / h - videoW.toFloat() / videoH) < 0.02f * videoW / videoH
        val cx = if (keep) (width / 2f - content.left) / content.width() else 0f
        val cy = if (keep) (height / 2f - content.top) / content.height() else 0f
        videoW = w
        videoH = h
        if (keep) zoomAround(cx, cy) else fit()
    }

    /** 仅完整显示避开圆角和挖孔，并支持双指缩放。 */
    var scaleMode = ScaleMode.FIT
        set(v) {
            if (field == v) return
            field = v
            updateViewport(resetZoom = true)
        }

    private fun updateViewport(resetZoom: Boolean = false, resized: Boolean = false) {
        if (width <= 0 || height <= 0) return
        var next = ScreenMargins()
        if (scaleMode == ScaleMode.FIT) {
            val insets = rootWindowInsets
            val cutout = if (Build.VERSION.SDK_INT >= 28) insets?.displayCutout else null
            getLocationInWindow(windowLocation)
            val x = windowLocation[0]
            val y = windowLocation[1]
            val safe = if (Build.VERSION.SDK_INT >= 28) safeInsets(cutout) else ScreenMargins()
            val obstruction = ScreenMargins(
                safe.left - x,
                safe.top - y,
                safe.right - (rootView.width - x - width),
                safe.bottom - (rootView.height - y - height),
            )
            val radius = if (Build.VERSION.SDK_INT >= 31) {
                (RoundedCorner.POSITION_TOP_LEFT..RoundedCorner.POSITION_BOTTOM_LEFT)
                    .maxOf { insets?.getRoundedCorner(it)?.radius ?: 0 }
            } else 0
            // Some OEMs report zero on rounded phones. Keep a small floor on handsets only.
            val floor = if (resources.configuration.smallestScreenWidthDp in 1..599) (32 * density).roundToInt() else 0
            next = ScreenMargins.fit(width, height, obstruction, maxOf(radius, floor), extraMarginPercent)
        }
        val changed = next != margins
        margins = next
        if (changed || resetZoom) fit()
        if (changed || resized) host.onViewportChanged()
    }

    @RequiresApi(28)
    private fun safeInsets(cutout: DisplayCutout?): ScreenMargins {
        if (cutout == null) return ScreenMargins()
        return ScreenMargins(
            left = cutout.safeInsetLeft,
            top = cutout.safeInsetTop,
            right = cutout.safeInsetRight,
            bottom = cutout.safeInsetBottom,
        )
    }

    /** 画面恢复为没有放大时的样子（按 [scaleMode]） */
    fun fit() {
        if (videoW == 0 || videoH == 0 || width == 0 || height == 0) return
        if (scaleMode == ScaleMode.STRETCH) {
            content.set(0f, 0f, width.toFloat(), height.toFloat())
        } else {
            val sx = width.toFloat() / videoW
            val sy = height.toFloat() / videoH
            val s = if (scaleMode == ScaleMode.FILL) max(sx, sy) else fitScale()
            val w = videoW * s
            val h = videoH * s
            content.set((width - w) / 2, (height - h) / 2, (width + w) / 2, (height + h) / 2)
        }
        rel = 1f
        clamp()
        apply()
    }

    /** 底部被软键盘和快捷键栏占用的高度（像素）：不压缩画面，竖屏上移居中、横屏或放大时平移跟随光标 */
    private var keyboardInset = 0f

    private fun visibleHeight(): Float = (height - keyboardInset).coerceAtLeast(1f)

    fun setKeyboardInset(insetPx: Float) {
        val next = insetPx.coerceAtLeast(0f)
        if (abs(next - keyboardInset) < 1f) return
        val grew = next > keyboardInset
        keyboardInset = next
        if (width == 0 || height == 0 || content.width() <= 0f) return
        if (grew && keyboardInset > 0f && content.height() > visibleHeight()) {
            ensureCursorVisibleAboveKeyboard()
        } else {
            clamp()
            apply()
        }
    }

    /** 键盘盖住画面下半部分时，把当前光标位置平移到键盘正上方可视区（不缩小画面） */
    private fun ensureCursorVisibleAboveKeyboard() {
        val vh = visibleHeight()
        if (content.height() <= vh) {
            clamp()
            apply()
            return
        }
        val cy = content.top + gestures.cursorY * content.height()
        val margin = min(24f * density, vh * 0.25f)
        var dy = 0f
        if (cy > vh - margin) dy = (vh - margin) - cy
        else if (cy < margin) dy = margin - cy
        if (dy != 0f) content.offset(0f, dy)
        clamp()
        apply()
    }

    /** 用户放大的倍数（相对于完整显示） */
    private var rel = 1f

    val zoomed: Boolean get() = rel > 1.01f

    private fun fitScale(): Float =
        if (videoW == 0 || videoH == 0 || width == 0) 0f else min(viewportWidth.toFloat() / videoW, viewportHeight.toFloat() / videoH)

    override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
        super.onLayout(changed, left, top, right, bottom)
        if (changed) updateViewport(resized = true)
        positionVideo()
        updateGameArea()
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        gestures.viewWidth = w.toFloat()
        if (!zoomed || scaleMode != ScaleMode.FIT || oldw == 0 || oldh == 0 || content.width() <= 0f) {
            fit()
            return
        }
        // 放大着（例如弹出键盘、旋转）：保持放大倍数，视图中心对着的还是原来那一点
        zoomAround((oldw / 2f - content.left) / content.width(), (oldh / 2f - content.top) / content.height())
    }

    /** 保持放大倍数 [rel]，画面上的 (`cx`, `cy`)（相对位置）对着视图中心 */
    private fun zoomAround(cx: Float, cy: Float) {
        val s = fitScale() * rel
        val cw = videoW * s
        val ch = videoH * s
        content.set(width / 2f - cx * cw, height / 2f - cy * ch, width / 2f - cx * cw + cw, height / 2f - cy * ch + ch)
        clamp()
        apply()
    }

    private fun zoomBy(factor: Float, fx: Float, fy: Float) {
        val base = fitScale()
        if (base <= 0f || scaleMode != ScaleMode.FIT) return
        val cur = content.width() / videoW
        val next = (cur * factor).coerceIn(base, base * MAX_ZOOM)
        if (next <= base * 1.01f) {
            fit()
            return
        }
        rel = next / base
        val f = next / cur
        content.set(
            fx - (fx - content.left) * f,
            fy - (fy - content.top) * f,
            fx - (fx - content.left) * f + content.width() * f,
            fy - (fy - content.top) * f + content.height() * f,
        )
        clamp()
        apply()
    }

    private fun panBy(dx: Float, dy: Float) {
        content.offset(dx, dy)
        clamp()
        apply()
    }

    /** 画面比可视区域小的方向居中，比可视区域大的方向不留黑边（弹键盘时以键盘上方为底边） */
    private fun clamp() {
        if (scaleMode == ScaleMode.FIT && !zoomed && keyboardInset == 0f) {
            content.offsetTo(
                margins.left + (viewportWidth - content.width()) / 2f,
                margins.top + (viewportHeight - content.height()) / 2f,
            )
            return
        }
        val w = width.toFloat()
        val vh = visibleHeight()
        if (content.width() <= w) {
            content.offsetTo((w - content.width()) / 2, content.top)
        } else {
            if (content.left > 0) content.offset(-content.left, 0f)
            if (content.right < w) content.offset(w - content.right, 0f)
        }
        if (content.height() <= vh) {
            content.offsetTo(content.left, (vh - content.height()) / 2)
        } else {
            if (content.top > 0) content.offset(0f, -content.top)
            if (content.bottom < vh) content.offset(0f, vh - content.bottom)
        }
    }

    /** 触控板模式放大时，或弹键盘遮挡画面下半部分时：指针快到可视区边上就挪动画面 */
    private fun followCursor() {
        if (virtualMouse != null) return
        val vh = visibleHeight()
        if (!zoomed && !(keyboardInset > 0f && content.height() > vh)) return
        val cx = content.left + gestures.cursorX * content.width()
        val cy = content.top + gestures.cursorY * content.height()
        val mx = width * 0.15f
        val my = min(vh * 0.2f, 32f * density)
        var dx = 0f
        var dy = 0f
        if (content.width() > width) {
            if (cx < mx) dx = mx - cx else if (cx > width - mx) dx = width - mx - cx
        }
        if (content.height() > vh) {
            if (cy < my) dy = my - cy else if (cy > vh - my) dy = vh - my - cy
        }
        if (dx != 0f || dy != 0f) panBy(dx, dy)
    }

    private fun positionVideo() {
        if (width == 0 || height == 0) return
        if (content.width() > 0f && content.height() > 0f) {
            surfaceView.layout(
                content.left.roundToInt(),
                content.top.roundToInt(),
                content.right.roundToInt(),
                content.bottom.roundToInt(),
            )
        } else {
            surfaceView.layout(0, 0, width, height)
        }
    }

    private var virtualMouse: VirtualMouseLayout? = null

    internal fun setVirtualMouse(layout: VirtualMouseLayout?) {
        gestures.cancel()
        virtualMouse = layout
        updateRelative()
        if (content.isEmpty) return
        clamp()
        apply()
    }

    /** 手指、按键拖动和画面上的指针都使用同一个归一化坐标。 */
    internal fun moveVirtualMouse(dx: Float, dy: Float) {
        if (virtualMouse == null || content.isEmpty || !interactive || !host.isLive || !hasWindowFocus()) return
        gestures.setCursor(gestures.cursorX + dx / content.width(), gestures.cursorY + dy / content.height())
        followVirtualMouse()
        host.onMouseMove(gestures.cursorX, gestures.cursorY)
    }

    private fun followVirtualMouse() {
        if (virtualMouse == null) return
        if (placeVirtualMouse()) positionVideo()
        overlay.invalidate()
    }

    private fun placeVirtualMouse(): Boolean {
        val mouse = virtualMouse ?: return false
        if (content.isEmpty || width == 0 || height == 0) return false
        val x = gestures.cursorX * content.width()
        val y = gestures.cursorY * content.height()
        val left = mouseViewportOrigin(content.left, content.width(), x, width.toFloat(), mouse.margin, mouse.trailingWidth)
        val top = mouseViewportOrigin(content.top, content.height(), y, visibleHeight(), mouse.margin, mouse.trailingHeight)
        mouse.onPosition(left + x + mouse.gap, top + y)
        if (left == content.left && top == content.top) return false
        content.offsetTo(left, top)
        return true
    }

    private fun apply() {
        if (width == 0 || height == 0) return
        placeVirtualMouse()
        positionVideo()
        surfaceView.invalidate()
        overlay.invalidate()
        host.onZoom(zoomed, content.width(), content.height())
    }

    // ───────────────────────────── 指针 ─────────────────────────────

    /** 本机画不画远端指针：触控板 / 触屏模式画，直通（控制手机）和电视不画 */
    var showCursor = true
        set(v) {
            field = v
            overlay.invalidate()
        }

    /** 对方把光标画进了画面里时（[CursorState.inFrame]）也画本机的：跟手，只是有两个（设置里的 localCursor） */
    var localCursor = false
        set(v) {
            field = v
            overlay.invalidate()
        }

    private var cursor = CursorState()

    fun setCursor(c: CursorState) {
        cursor = c
        updateRelative()
        overlay.invalidate()
    }

    // ───────────────────────────── 相对移动 ─────────────────────────────

    /** 锁定鼠标：不管被控端的光标是否隐藏，一直发相对移动 */
    var mouseLock = false
        set(v) {
            field = v
            updateRelative()
        }

    /** 被控端当前显示器的大小（像素），触摸的相对移动按它换算 */
    private var remoteSize: Pair<Int, Int>? = null

    fun setRemoteSize(w: Int, h: Int) {
        remoteSize = if (w > 0 && h > 0) w to h else null
    }

    /** 还不够一个像素的移动量 */
    private var fracX = 0f
    private var fracY = 0f

    /**
     * 按着键（外接鼠标的键、触摸拖动）期间被控端隐藏过光标：松开之前一直当作隐藏。这是防御性的：万一转视角时
     * 光标隐藏 / 出现来回跳（被控端的检测抖动、个别游戏自己在闪），跟着它改回发位置，视角会乱跳，外接鼠标也来回
     * 抓住、放开。实际游戏里还没见过这样跳（以前魔兽世界里的反复锁定是控制台把按着的键当成了松开，见
     * client/src/lib/input.ts 的 buttonsAfter）。代价：游戏在按着键时真的把光标显示出来，要等松开才改回发位置
     */
    private var hiddenWhilePressed = false

    /** 发相对移动：被控端的光标隐藏了（按着键时见 [hiddenWhilePressed]），或者打开了锁定鼠标。按键变了也要调用 */
    private fun updateRelative() {
        val pressed = mouseButtons != 0 || gestures.pressing || game.holdsMouse
        val held = pressed && (hiddenWhilePressed || !cursor.visible)
        if (held != hiddenWhilePressed) {
            hiddenWhilePressed = held
            overlay.invalidate()
        }
        val r = interactive && virtualMouse == null && (mouseLock || !cursor.visible || hiddenWhilePressed)
        if (gestures.relative != r) {
            gestures.relative = r
            fracX = 0f
            fracY = 0f
        }
        updateCapture()
    }

    private fun sendDelta(dx: Float, dy: Float) {
        fracX += dx
        fracY += dy
        val ix = fracX.toInt()
        val iy = fracY.toInt()
        if (ix == 0 && iy == 0) return
        fracX -= ix
        fracY -= iy
        host.onMouseDelta(ix, iy)
    }

    /** 游戏按键转视角：手指移动了多少像素，和触屏拖动一样按画面大小换算，再乘上灵敏度 */
    private fun lookBy(dx: Float, dy: Float) {
        if (content.width() <= 0f || content.height() <= 0f) return
        val (w, h) = remoteSize ?: (videoW to videoH)
        sendDelta(dx / content.width() * w * lookGain, dy / content.height() * h * lookGain)
    }

    /** 用过外接鼠标（才去抓鼠标：只用触摸屏时没必要） */
    private var mouseSeen = false

    /** 相对移动时抓住外接鼠标：系统指针隐藏，鼠标事件都交给 [onCapturedPointerEvent]（原始移动量） */
    private fun updateCapture() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val want = gestures.relative && externalPointerToRemote && mouseSeen && hasWindowFocus() && editor == null
        if (want && !hasPointerCapture()) {
            requestPointerCapture()
        } else if (!want && hasPointerCapture()) {
            releasePointerCapture()
            resetCapturedTouchpad()
        }
    }

    /**
     * 外接鼠标在画面上时不显示系统指针：对方的光标本机已经画了（[Overlay]，或者画在画面里），再叠一个系统的就有两个。
     * 直通（控制手机）或外接指针设为“留给平板本机”时不隐藏系统指针
     */
    override fun onResolvePointerIcon(event: MotionEvent, pointerIndex: Int): PointerIcon? {
        if (interactive && externalPointerToRemote && showCursor && editor == null &&
            content.contains(event.getX(pointerIndex), event.getY(pointerIndex))
        ) {
            return PointerIcon.getSystemIcon(context, PointerIcon.TYPE_NULL)
        }
        return super.onResolvePointerIcon(event, pointerIndex)
    }

    private var capPadTracking = false
    private var capPadLastX = 0f
    private var capPadLastY = 0f

    private fun resetCapturedTouchpad() {
        capPadTracking = false
    }

    override fun onCapturedPointerEvent(e: MotionEvent): Boolean {
        if (!interactive || !externalPointerToRemote) return false
        if (touchpadScroll(e)) return true
        if (e.actionMasked == MotionEvent.ACTION_SCROLL) {
            scroll(e)
            return true
        }
        // Android Pointer Capture 下触控板（SOURCE_TOUCHPAD）上报的是原始绝对坐标而非相对增量，需自行差分并按灵敏度缩放
        val rawTouchpad = e.isFromSource(InputDevice.SOURCE_TOUCHPAD) &&
            !(Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && e.isFromSource(InputDevice.SOURCE_MOUSE_RELATIVE))
        if (rawTouchpad) {
            when (e.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    capPadTracking = true
                    capPadLastX = e.x
                    capPadLastY = e.y
                }
                MotionEvent.ACTION_MOVE -> {
                    if (capPadTracking) {
                        val sens = gestures.trackpadSensitivityPercent / 100f
                        val dx = (e.x - capPadLastX) * sens
                        val dy = (e.y - capPadLastY) * sens
                        capPadLastX = e.x
                        capPadLastY = e.y
                        if (dx != 0f || dy != 0f) sendDelta(dx, dy)
                    } else {
                        capPadTracking = true
                        capPadLastX = e.x
                        capPadLastY = e.y
                    }
                }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> resetCapturedTouchpad()
            }
            mouseButtons(e)
            return true
        }
        // 抓住时的坐标就是移动量（一个事件里可能带着几次采样）
        var dx = e.x
        var dy = e.y
        for (i in 0 until e.historySize) {
            dx += e.getHistoricalX(i)
            dy += e.getHistoricalY(i)
        }
        if (dx != 0f || dy != 0f) sendDelta(dx, dy)
        mouseButtons(e)
        return true
    }

    private inner class Overlay(context: Context) : View(context) {
        private val paint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
        private val arrow = Path().apply {
            // 默认箭头（对方还没发光标形状时）
            moveTo(0f, 0f); lineTo(0f, 17f); lineTo(4.2f, 13f); lineTo(7f, 19.5f); lineTo(9.6f, 18.4f)
            lineTo(6.9f, 12.2f); lineTo(12.4f, 12.2f); close()
        }
        private val ripples = ArrayList<Triple<Float, Float, Long>>()

        fun ripple(x: Float, y: Float) {
            ripples += Triple(x, y, SystemClock.uptimeMillis())
            invalidate()
        }

        override fun onDraw(canvas: Canvas) {
            val now = SystemClock.uptimeMillis()
            // 点按反馈：一个淡出的圆
            val it = ripples.iterator()
            while (it.hasNext()) {
                val (x, y, t) = it.next()
                val k = (now - t) / 350f
                if (k >= 1f) {
                    it.remove()
                    continue
                }
                paint.style = Paint.Style.FILL
                paint.color = Color.WHITE
                paint.alpha = ((1f - k) * 90).toInt()
                canvas.drawCircle(x, y, (18 + 22 * k) * density, paint)
            }
            if (ripples.isNotEmpty()) postInvalidateOnAnimation()

            // 光标已经画在画面里了（对方拖动、缩放窗口等）：默认照样画（跟手），设置里关掉了就只看画面里的
            if (!showCursor || content.isEmpty || (cursor.inFrame && !localCursor)) return
            if (virtualMouse == null && (!cursor.visible || hiddenWhilePressed)) return
            val x = content.left + gestures.cursorX * content.width()
            val y = content.top + gestures.cursorY * content.height()
            val bmp: Bitmap? = cursor.bitmap
            if (bmp != null) {
                // 按画面的缩放比例画，但不小于 22dp、不大于 44dp
                val s = (content.width() / max(1, videoW)).coerceIn(22 * density / bmp.height, 44 * density / bmp.height)
                canvas.save()
                canvas.translate(x - cursor.hotX * s, y - cursor.hotY * s)
                canvas.scale(s, s)
                paint.alpha = 255
                canvas.drawBitmap(bmp, 0f, 0f, paint)
                canvas.restore()
            } else {
                canvas.save()
                canvas.translate(x, y)
                canvas.scale(density * 1.15f, density * 1.15f)
                paint.alpha = 255
                paint.style = Paint.Style.FILL
                paint.color = Color.WHITE
                canvas.drawPath(arrow, paint)
                paint.style = Paint.Style.STROKE
                paint.strokeWidth = 1.2f
                paint.color = Color.BLACK
                canvas.drawPath(arrow, paint)
                canvas.restore()
            }
        }
    }

    // ───────────────────────────── 触摸 / 鼠标 ─────────────────────────────

    private val pointerButtons = PointerButtonTracker()
    private val pointerTouchpad = PointerTouchpadTracker(
        slop = touchSlop,
        density = density,
    )
    private val mouseButtons: Int get() = pointerButtons.pressedMask
    private val swipeWheel = SwipeWheel(SwipeWheel.NOTCH_DP * density) { h, v, time ->
        if (editor == null && externalPointerToRemote) wheelBy(h.toFloat(), v.toFloat(), time)
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(e: MotionEvent): Boolean {
        if (!interactive) return false
        if (!host.isLive) {
            gestures.cancel()
            pointerTouchpad.cancel()
            return false
        }
        if (externalPointerToRemote && touchpadScroll(e)) return true
        val fromMouse = isPointerMouse(e)
        if (fromMouse) swipeWheel.pointerAt(e.x, e.y)
        if (!fromMouse && swipeWheel.touch(e.actionMasked, e.x, e.y, e.eventTime, swipeLike(e))) return true
        if (e.actionMasked == MotionEvent.ACTION_DOWN && !hasFocus()) requestFocus()
        editor?.let {
            edit(it, e)
            return true
        }
        if (fromMouse) {
            if (!externalPointerToRemote) return false
            return mouse(e)
        }
        if (e.actionMasked == MotionEvent.ACTION_DOWN && gestures.mode == Gestures.Mode.TRACKPAD) {
            requestUnbufferedDispatch(e)
        }
        val wasPressing = gestures.pressing
        if (game.layout != null) split(e) else touch(e)
        if (gestures.pressing != wasPressing) updateRelative()
        return true
    }

    private fun swipeLike(e: MotionEvent) = e.pointerCount == 1 && e.buttonState == 0 &&
        e.getToolType(0) == MotionEvent.TOOL_TYPE_UNKNOWN && e.isFromSource(InputDevice.SOURCE_TOUCHSCREEN)

    /** 外接鼠标 / POGO 键盘触控板 / 蓝牙触控板（与本机手指触屏区分，避免误伤 `vivo_ts` 触屏手势） */
    private fun isPointerMouse(e: MotionEvent): Boolean =
        e.isFromSource(InputDevice.SOURCE_MOUSE) ||
            (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && e.isFromSource(InputDevice.SOURCE_MOUSE_RELATIVE)) ||
            (e.isFromSource(InputDevice.SOURCE_TOUCHPAD) && (
                !e.isFromSource(InputDevice.SOURCE_TOUCHSCREEN) ||
                    e.buttonState != 0 ||
                    (e.pointerCount > 0 && e.getToolType(0) == MotionEvent.TOOL_TYPE_MOUSE)
                )) ||
            (e.buttonState != 0 && e.isFromSource(InputDevice.SOURCE_CLASS_POINTER))

    /** 该指针事件是否来自外接触控板（用于把 OEM 映射到 BUTTON_BACK 的触控板右键归一为右键，不影响多键鼠标侧键） */
    private fun isTouchpadDevice(device: InputDevice?): Boolean {
        if (device == null) return false
        if (device.supportsSource(InputDevice.SOURCE_TOUCHPAD)) return true
        val name = device.name.lowercase()
        return "touchpad" in name || "trackpad" in name
    }

    private fun touch(e: MotionEvent) {
        val t = e.eventTime
        fun pt(i: Int) = Gestures.P(e.getPointerId(i), e.getX(i), e.getY(i))
        fun pts() = (0 until e.pointerCount).map { pt(it) }
        when (e.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                gestures.down(pt(0), t)
                overlay.invalidate()
            }
            MotionEvent.ACTION_POINTER_DOWN -> gestures.pointerDown(pt(e.actionIndex), pts(), t)
            MotionEvent.ACTION_MOVE -> {
                // 消费全部历史触摸采样（120Hz/240Hz 高频采样板），显著提升慢速微操和物理速度估算精度
                for (h in 0 until e.historySize) {
                    val ht = e.getHistoricalEventTime(h)
                    val hpts = (0 until e.pointerCount).map { i ->
                        Gestures.P(e.getPointerId(i), e.getHistoricalX(i, h), e.getHistoricalY(i, h))
                    }
                    gestures.move(hpts, ht)
                }
                gestures.move(pts(), t)
            }
            MotionEvent.ACTION_POINTER_UP -> {
                if (touchCanceled(e)) gestures.cancel()
                else {
                    if (gestures.mode == Gestures.Mode.TRACKPAD && e.pointerCount in 3..4) gestures.move(pts(), t)
                    gestures.pointerUp(pt(e.actionIndex), e.pointerCount - 1, t)
                }
            }
            MotionEvent.ACTION_UP -> {
                if (touchCanceled(e)) gestures.cancel() else gestures.up(pt(e.actionIndex), t)
            }
            MotionEvent.ACTION_CANCEL -> gestures.cancel()
        }
    }

    /** 交给 [gestures] 的手指（没有落在游戏按钮上的），按落下的先后 */
    private val freeIds = ArrayList<Int>()

    private fun touchCanceled(e: MotionEvent): Boolean =
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && e.flags and MotionEvent.FLAG_CANCELED != 0

    /**
     * 开着游戏按键时分手指：落在按钮上的从按下到抬起都归 [game]，其余的交给 [gestures]。
     * Gestures 只看得到它自己的手指：第一个是 `down`，之后的是 `pointerDown`，最后一个抬起是 `up`
     */
    private fun split(e: MotionEvent) {
        val t = e.eventTime
        fun pt(i: Int) = Gestures.P(e.getPointerId(i), e.getX(i), e.getY(i))
        fun free() = (0 until e.pointerCount).map(::pt).filter { it.id in freeIds }
        when (e.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
                if (e.actionMasked == MotionEvent.ACTION_DOWN) {
                    // 新的一次触摸：上一次漏掉的抬起（不应该发生）不再算
                    game.lift()
                    freeIds.clear()
                }
                val p = pt(e.actionIndex)
                if (game.down(p.id, p.x, p.y)) return
                freeIds += p.id
                val ps = free()
                if (ps.size == 1) {
                    gestures.down(p, t)
                    overlay.invalidate()
                } else {
                    gestures.pointerDown(p, ps, t)
                }
            }
            MotionEvent.ACTION_MOVE -> {
                for (h in 0 until e.historySize) {
                    val ht = e.getHistoricalEventTime(h)
                    val hfree = ArrayList<Gestures.P>()
                    for (i in 0 until e.pointerCount) {
                        val id = e.getPointerId(i)
                        if (id in freeIds) {
                            hfree += Gestures.P(id, e.getHistoricalX(i, h), e.getHistoricalY(i, h))
                        }
                    }
                    if (hfree.isNotEmpty()) gestures.move(hfree, ht)
                }
                for (i in 0 until e.pointerCount) {
                    val id = e.getPointerId(i)
                    if (game.owns(id)) game.move(id, e.getX(i), e.getY(i))
                }
                val ps = free()
                if (ps.isNotEmpty()) gestures.move(ps, t)
            }
            MotionEvent.ACTION_POINTER_UP, MotionEvent.ACTION_UP -> {
                val p = pt(e.actionIndex)
                if (game.up(p.id)) return
                if (!touchCanceled(e) && p.id in freeIds && freeIds.size in 3..4 &&
                    gestures.mode == Gestures.Mode.TRACKPAD
                ) {
                    gestures.move(free(), t)
                }
                if (freeIds.remove(p.id)) {
                    if (touchCanceled(e)) {
                        gestures.cancel()
                    } else if (freeIds.isEmpty()) {
                        gestures.up(p, t)
                    } else {
                        gestures.pointerUp(p, freeIds.size, t)
                    }
                }
            }
            MotionEvent.ACTION_CANCEL -> {
                game.lift()
                if (freeIds.isNotEmpty()) gestures.cancel()
                freeIds.clear()
            }
        }
    }

    /** 编辑方案：手指（和外接鼠标）都用来摆放按钮 */
    private fun edit(ed: LayoutEditor, e: MotionEvent) {
        when (e.actionMasked) {
            MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN ->
                ed.down(e.getPointerId(e.actionIndex), e.getX(e.actionIndex), e.getY(e.actionIndex))
            MotionEvent.ACTION_MOVE -> for (i in 0 until e.pointerCount) ed.move(e.getPointerId(i), e.getX(i), e.getY(i))
            MotionEvent.ACTION_POINTER_UP, MotionEvent.ACTION_UP -> ed.up(e.getPointerId(e.actionIndex))
            MotionEvent.ACTION_CANCEL -> ed.cancel()
        }
    }

    // ───────────────────────────── 游戏按键 ─────────────────────────────

    /**
     * 显示游戏按键用的方案；null 收起。换了、收起都先把按着的松开；开 / 关之间正在进行的手势作废
     * （手指不会一半算按钮、一半算手势）
     */
    fun setGame(layout: GameLayout?) {
        if ((layout == null) != (game.layout == null)) {
            gestures.cancel()
            freeIds.clear()
        }
        game.layout = layout
        lookGain = layout?.look ?: 1f
        gestures.lookGain = layout?.look
        updateGestureExclusion()
    }

    /**
     * 摇杆、贴着屏幕边的按钮不让系统的返回手势抢走（Android 10+ 的手势导航：从左右边缘滑入是返回，
     * 拇指推摇杆时很容易碰到）。系统每条边最多让出 200dp，从下往上算，摇杆一般在下面
     */
    private fun updateGestureExclusion() {
        val l = game.layout
        val rects = if (l == null || !gameGeo.ready) emptyList() else l.controls.map { c ->
            val r = gameGeo.radius(c) * (if (c is GameStick) 1.3f else 1.15f)
            val x = gameGeo.cx(c)
            val y = gameGeo.cy(c)
            Rect((x - r).toInt(), (y - r).toInt(), (x + r).toInt(), (y + r).toInt())
        }
        ViewCompat.setSystemGestureExclusionRects(this, rects)
    }

    /** 开始编辑一个方案（设到 [editor] 才生效） */
    fun newEditor(layout: GameLayout): LayoutEditor =
        LayoutEditor(layout, gameGeo, touchSlop, redraw = { gameLayer.invalidate() }, tick = {
            performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
        })

    /** 按钮可以放的地方：去掉刘海（画面铺到了刘海里），再留 6dp 的边 */
    private fun updateGameArea() {
        val cut = ViewCompat.getRootWindowInsets(this)?.getInsets(WindowInsetsCompat.Type.displayCutout())
        val m = 6 * density
        gameGeo.set(
            (cut?.left ?: 0) + m,
            (cut?.top ?: 0) + m,
            width - (cut?.right ?: 0) - m,
            height - (cut?.bottom ?: 0) - m,
        )
        updateGestureExclusion()
        gameLayer.invalidate()
    }

    override fun onGenericMotionEvent(e: MotionEvent): Boolean {
        if (!interactive || !externalPointerToRemote) {
            return super.onGenericMotionEvent(e)
        }
        if (touchpadScroll(e)) return true
        if (!e.isFromSource(InputDevice.SOURCE_CLASS_POINTER)) {
            return super.onGenericMotionEvent(e)
        }
        if (e.isFromSource(InputDevice.SOURCE_MOUSE)) swipeWheel.pointerAt(e.x, e.y)
        // 编辑方案时不操作对方
        if (editor != null) return true
        if (!host.isLive) return super.onGenericMotionEvent(e)
        when (e.actionMasked) {
            MotionEvent.ACTION_HOVER_ENTER,
            MotionEvent.ACTION_HOVER_MOVE,
            MotionEvent.ACTION_HOVER_EXIT,
            -> {
                moveMouse(e)
                return true
            }
            MotionEvent.ACTION_BUTTON_PRESS,
            MotionEvent.ACTION_BUTTON_RELEASE,
            -> {
                // 兼容外接鼠标及平板 POGO 触控板（如 BTN_MOUSE/BTN_LEFT + BTN_RIGHT）：
                // 显式消费 BUTTON_SECONDARY 防止系统回退合成为 KEYCODE_BACK 误弹断开确认框
                if (e.actionMasked == MotionEvent.ACTION_BUTTON_PRESS && !hasFocus()) requestFocus()
                pointerTouchpad.cancel()
                moveMouse(e)
                mouseButtons(e)
                return true
            }
            MotionEvent.ACTION_SCROLL -> {
                pointerTouchpad.cancel()
                scroll(e)
                return true
            }
        }
        return super.onGenericMotionEvent(e)
    }

    /**
     * Activity 级兜底转发（见 [SessionActivity.dispatchGenericMotionEvent]）：
     * AOSP `View.dispatchGenericMotionEvent` 把 `ACTION_BUTTON_PRESS`/`RELEASE` 走 `dispatchGenericFocusedEvent`，
     * 在 Compose `AndroidView` 失焦时可能无法送达 `RemoteView.onGenericMotionEvent`，导致右键无响应或回退为 `KEYCODE_BACK`。
     */
    fun handleWindowGenericMotionEvent(windowEvent: MotionEvent): Boolean {
        if (!interactive || !externalPointerToRemote || editor != null || !host.isLive || !hasWindowFocus()) return false
        if (!windowEvent.isFromSource(InputDevice.SOURCE_CLASS_POINTER)) return false
        val action = windowEvent.actionMasked
        if (action != MotionEvent.ACTION_BUTTON_PRESS && action != MotionEvent.ACTION_BUTTON_RELEASE) return false
        val loc = IntArray(2)
        getLocationInWindow(loc)
        val localX = windowEvent.x - loc[0]
        val localY = windowEvent.y - loc[1]
        // 释放事件无条件处理（防止按住键滑出后卡键）；按下仅在画面区域内接管
        if (action == MotionEvent.ACTION_BUTTON_PRESS && (localX < 0f || localX > width || localY < 0f || localY > height)) {
            return false
        }
        val copy = MotionEvent.obtain(windowEvent)
        return try {
            copy.offsetLocation(-loc[0].toFloat(), -loc[1].toFloat())
            onGenericMotionEvent(copy)
        } finally {
            copy.recycle()
        }
    }

    /** 外接鼠标的滚轮（方向、速度、滚动模式和平滑滚动看设置，[setWheel]） */
    private val wheel = MouseWheel()
    private var smoothWheel = false
    private val smooth = SmoothWheel(timers) { dx, dy ->
        host.onWheel(dx, dy)
    }

    fun setWheel(reverse: Boolean, percent: Int, mode: WheelMode, smoothEnabled: Boolean) {
        wheel.reverse = reverse
        wheel.percent = percent
        wheel.mode = mode
        smoothWheel = smoothEnabled
        if (!smoothEnabled) smooth.cancel()
    }

    fun setTouchScroll(percent: Int, fling: Boolean) {
        gestures.touchScrollPercent = percent
        gestures.touchScrollFling = fling
    }

    fun setTrackpad(
        threeFingerDrag: Boolean,
        pinchRemoteZoom: Boolean,
        sensitivityPercent: Int,
        hostIsMac: Boolean,
        twoFingerSwipeNav: Boolean = true,
        dualEdgePin: Boolean = false,
    ) {
        gestures.threeFingerDrag = threeFingerDrag
        gestures.pinchRemoteZoom = pinchRemoteZoom
        gestures.trackpadSensitivityPercent = sensitivityPercent
        gestures.hostIsMac = hostIsMac
        gestures.twoFingerSwipeNav = twoFingerSwipeNav
        gestures.dualEdgePinEnabled = dualEdgePin
    }

    private fun scroll(e: MotionEvent) =
        wheelBy(e.getAxisValue(MotionEvent.AXIS_HSCROLL), e.getAxisValue(MotionEvent.AXIS_VSCROLL), e.eventTime)

    private fun touchpadScroll(e: MotionEvent): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.UPSIDE_DOWN_CAKE) return false
        return handleTouchpadScroll(e.actionMasked, e.classification) {
            if (editor == null) scrollDistances(e)
        }
    }

    /** 每次采样的滚动距离是像素增量（向右 / 向下为正）。按系统滚轮每格的像素数换算，保留小数。 */
    @RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
    private fun scrollDistances(e: MotionEvent) {
        val h = viewConfig.scaledHorizontalScrollFactor
        val v = viewConfig.scaledVerticalScrollFactor
        fun sample(x: Float, y: Float, t: Long) {
            if (x != 0f || y != 0f) wheelBy(x / h, -y / v, t)
        }
        val xAxis = MotionEvent.AXIS_GESTURE_SCROLL_X_DISTANCE
        val yAxis = MotionEvent.AXIS_GESTURE_SCROLL_Y_DISTANCE
        for (i in 0 until e.historySize) {
            sample(e.getHistoricalAxisValue(xAxis, i), e.getHistoricalAxisValue(yAxis, i), e.getHistoricalEventTime(i))
        }
        sample(e.getAxisValue(xAxis), e.getAxisValue(yAxis), e.eventTime)
    }

    private fun wheelBy(h: Float, v: Float, time: Long) {
        val (dx, dy) = wheel.steps(h, v, time) ?: return
        if (smoothWheel) smooth.add(dx, dy) else host.onWheel(dx, dy)
    }

    private fun moveMouse(e: MotionEvent) {
        if (!mouseSeen && e.isFromSource(InputDevice.SOURCE_MOUSE)) {
            mouseSeen = true
            updateCapture()
        }
        if (gestures.relative) {
            // 还没抓住鼠标（Android 7、窗口刚拿到焦点）：用鼠标的原始移动量
            val dx = e.getAxisValue(MotionEvent.AXIS_RELATIVE_X)
            val dy = e.getAxisValue(MotionEvent.AXIS_RELATIVE_Y)
            if (dx != 0f || dy != 0f) sendDelta(dx, dy)
            return
        }
        if (content.width() <= 0f || content.height() <= 0f) return
        val nx = ((e.x - content.left) / content.width()).coerceIn(0f, 1f)
        val ny = ((e.y - content.top) / content.height()).coerceIn(0f, 1f)
        gestures.setCursor(nx, ny)
        followVirtualMouse()
        overlay.invalidate()
        host.onMouseMove(nx, ny)
    }

    /**
     * 外接鼠标 / POGO 触控板：
     * * 实体按键按下/拖动（`buttonState != 0` 或已有按下键）：位置一一对应 + 按键原样发过去；
     * * Android `TouchInputMapper (mode = POINTER)` 触控板无实体键触摸（`buttonState == 0` 且 `TOOL_TYPE_FINGER`）：
     *   - 单指轻触 → 左键点击；
     *   - 双指轻触（多指上报时）→ 右键点击；
     *   - 超过 `touchSlop` 的无键拖动（Android POINTER 模式下双指滚动的合成序列）→ 远端滚轮（绝不乱移光标）。
     */
    private fun mouse(e: MotionEvent): Boolean {
        val isFingerTouchpad = e.pointerCount > 0 && e.getToolType(0) == MotionEvent.TOOL_TYPE_FINGER
        val hasHardwareButtons = e.buttonState != 0 || pointerButtons.pressedMask != 0
        if (isFingerTouchpad && !hasHardwareButtons) {
            var cx = 0f
            var cy = 0f
            for (i in 0 until e.pointerCount) {
                cx += e.getX(i)
                cy += e.getY(i)
            }
            cx /= e.pointerCount
            cy /= e.pointerCount
            val actions = pointerTouchpad.onEvent(
                actionMasked = e.actionMasked,
                pointerCount = e.pointerCount,
                x = cx,
                y = cy,
                eventTimeMs = e.eventTime,
                scrollPercent = gestures.touchScrollPercent,
                reverse = wheel.reverse,
            )
            for (act in actions) {
                when (act) {
                    is PointerTouchpadAction.Click -> {
                        moveMouse(e)
                        host.onMouseButton(act.button, true)
                        host.onMouseButton(act.button, false)
                    }
                    is PointerTouchpadAction.Scroll -> {
                        if (smoothWheel) smooth.add(act.dx, act.dy) else host.onWheel(act.dx, act.dy)
                    }
                }
            }
            return true
        }
        pointerTouchpad.cancel()
        moveMouse(e)
        mouseButtons(e)
        return true
    }

    /** 鼠标/触控板按键变了：直接走零 JSON 原生快路径发按下 / 松开（去重 DOWN+BUTTON_PRESS，兼容右键独立下发） */
    private fun mouseButtons(e: MotionEvent) {
        val actionButton = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) e.actionButton else 0
        val mapBackToRight = isTouchpadDevice(e.device)
        val events = pointerButtons.onEvent(e.actionMasked, e.buttonState, actionButton, mapBackToRight)
        if (events.isNotEmpty()) {
            for ((name, down) in events) host.onMouseButton(name, down)
            // 松开最后一个键（照上面的方式发出去之后）：按着键期间光标出现了的，现在改回发位置
            updateRelative()
        }
    }

    private fun releaseMouseButtons() {
        pointerTouchpad.cancel()
        val events = pointerButtons.reset()
        if (events.isNotEmpty()) {
            for ((name, down) in events) host.onMouseButton(name, down)
            updateRelative()
        }
    }

    // ───────────────────────────── 键盘 ─────────────────────────────

    override fun onCheckIsTextEditor(): Boolean = keyboardWanted

    override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection? {
        if (!keyboardWanted) return null
        RemoteInputConnection.configure(outAttrs)
        return RemoteInputConnection(this, host.keyboard)
    }

    private var showPending = false

    /** 弹出软键盘。菜单（另一个窗口）刚关上时窗口还没拿回焦点，等拿到焦点再弹 */
    fun showKeyboard() {
        keyboardWanted = true
        requestFocus()
        if (hasWindowFocus()) doShowKeyboard() else showPending = true
    }

    private fun doShowKeyboard() {
        val imm = context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager
        imm.restartInput(this)
        imm.showSoftInput(this, 0)
        (context as? android.app.Activity)?.window?.let {
            WindowCompat.getInsetsController(it, this).show(WindowInsetsCompat.Type.ime())
        }
    }

    override fun onAttachedToWindow() {
        super.onAttachedToWindow()
        if (interactive) requestFocus()
    }

    override fun onWindowFocusChanged(hasWindowFocus: Boolean) {
        super.onWindowFocusChanged(hasWindowFocus)
        if (hasWindowFocus && interactive && !hasFocus()) {
            requestFocus()
        }
        if (hasWindowFocus && showPending && keyboardWanted) {
            showPending = false
            post { if (keyboardWanted && hasWindowFocus()) doShowKeyboard() }
        }
        // 拿到焦点才能抓住鼠标（失去焦点时系统自己会放开）
        updateCapture()
        // 菜单、通知栏、切到后台：游戏按键按着的都松开（手指的抬起不一定会送到这里），切换着的也松开，
        // 不然角色会一直走下去；外接键盘按着的键也一样
        if (!hasWindowFocus) {
            smooth.cancel()
            gestures.cancel()
            freeIds.clear()
            game.releaseAll()
            releaseMouseButtons()
            resetCapturedTouchpad()
            host.keyboard.releaseKeys()
            imeBypass.clear()
            updateRelative()
        }
    }

    override fun onDetachedFromWindow() {
        smooth.cancel()
        gestures.cancel()
        super.onDetachedFromWindow()
    }

    fun hideKeyboard() {
        showPending = false
        val imm = context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager
        imm.hideSoftInputFromWindow(windowToken, 0)
        keyboardWanted = false
    }

    private fun isPhysicalKey(e: KeyEvent): Boolean = e.deviceId > 0 && e.device?.isVirtual != true

    /**
     * 部分平板 ROM（如 vivo `VivoTouchPad` / OriginOS）会把触控板实体右键 `BTN_RIGHT`（scanCode 273）
     * 直接合成为来自 `pogo_touchpad`（非键盘设备）的 `KEYCODE_BACK`。必须优先识别为远端鼠标右键，
     * 防止被 [KeyboardController] 当作物理键盘 `Escape` 吃掉或误弹断开确认框。
     */
    private fun isPointerRightBackKey(e: KeyEvent): Boolean {
        if (e.keyCode != KeyEvent.KEYCODE_BACK) return false
        if (e.scanCode == LINUX_BTN_RIGHT) return true
        if (e.isFromSource(InputDevice.SOURCE_MOUSE) || e.isFromSource(InputDevice.SOURCE_TOUCHPAD)) return true
        val dev = e.device ?: return false
        val isPointerDev = dev.supportsSource(InputDevice.SOURCE_MOUSE) ||
            dev.supportsSource(InputDevice.SOURCE_TOUCHPAD) ||
            isTouchpadDevice(dev)
        val isKeyboard = dev.supportsSource(InputDevice.SOURCE_KEYBOARD) && dev.keyboardType != InputDevice.KEYBOARD_TYPE_NONE
        return isPointerDev && !isKeyboard
    }

    /**
     * 外接键盘的按键（[SessionActivity.dispatchKeyEvent] 把窗口收到的都先交给这里）：焦点不在画面上也发给对方。
     * 音量/电源/系统键永远留给本机；来自鼠标/触控板的 `KEYCODE_BACK`（实体右键映射）直发远端右键；
     * 键盘返回键仅当命中物理 Esc 拦截或用户自定义映射时截获发给远端（触屏手势与虚拟返回键不受影响）；
     * 电视上、编辑游戏按键时不发。返回是否发了
     */
    fun hardwareKey(e: KeyEvent): Boolean {
        if (!interactive || editor != null || !hasWindowFocus()) return false
        if (!isPhysicalKey(e)) return false
        if (e.keyCode in ALWAYS_LOCAL_KEYS) return false
        if (isPointerRightBackKey(e)) {
            if (!externalPointerToRemote) return false
            pointerTouchpad.cancel()
            when (e.action) {
                KeyEvent.ACTION_DOWN -> if (e.repeatCount == 0) {
                    host.onMouseButton(Input.RIGHT, true)
                }
                KeyEvent.ACTION_UP -> {
                    host.onMouseButton(Input.RIGHT, false)
                }
            }
            return true
        }
        if (!externalKeyboardToRemote) return false
        if (e.keyCode == KeyEvent.KEYCODE_BACK && !host.keyboard.shouldInterceptPhysical(e)) return false
        if (e.action == KeyEvent.ACTION_DOWN) gestures.notifyKeyTyped(e.eventTime)
        return host.keyboard.key(e)
    }

    /** 外接键盘在输入法之前发的按键 */
    private val imeBypass = ImeBypass()

    /**
     * 输入法之前：
     * 1. 未弹出本机软键盘（`!keyboardWanted`）且外接键盘设为发给远端时，外接物理键盘的全部按键直接绕过 Android 输入法 Binder IPC，
     *    以零延迟直通远端系统（彻底避免平板本机输入法拦截 CapsLock / 中英切换 / 组字卡顿）；
     * 2. 弹出本机软键盘时，仍优先拦截 Ctrl / Alt / ⌘ 组合键、物理 Esc / 返回键及自定义底层映射，其余键留给本机输入法；
     * 3. 外接键盘设为“留给平板本机”（`!externalKeyboardToRemote`）时，完全不拦截物理键盘按键。
     */
    override fun onKeyPreIme(keyCode: Int, event: KeyEvent): Boolean {
        val down = event.action == KeyEvent.ACTION_DOWN
        if (!down && event.action != KeyEvent.ACTION_UP) return super.onKeyPreIme(keyCode, event)
        if (isPointerRightBackKey(event)) {
            return if (externalPointerToRemote && host.isLive) hardwareKey(event) else super.onKeyPreIme(keyCode, event)
        }
        if (!externalKeyboardToRemote && isPhysicalKey(event)) return super.onKeyPreIme(keyCode, event)
        val physicalDirect = host.isLive && !keyboardWanted && externalKeyboardToRemote && isPhysicalKey(event)
        val shortcut = physicalDirect ||
            event.isCtrlPressed || event.isMetaPressed || event.isAltPressed ||
            keyCode in SHORTCUT_MODIFIERS ||
            host.keyboard.shouldInterceptPhysical(event) ||
            host.keyboard.hasHeldShortcutModifier()
        if (imeBypass.early(keyCode, down, shortcut) && hardwareKey(event)) {
            if (down) imeBypass.sent(keyCode, event.repeatCount)
            return true
        }
        return super.onKeyPreIme(keyCode, event)
    }

    /** 外接键盘（连上之前、断线时）和软键盘发来的按键：原样发过去（系统键和未拦截的返回键留给本机） */
    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean =
        if (interactive && passKey(event)) host.keyboard.key(event) else super.onKeyDown(keyCode, event)

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean =
        if (interactive && passKey(event)) host.keyboard.key(event) else super.onKeyUp(keyCode, event)

    private fun passKey(e: KeyEvent): Boolean {
        if (e.keyCode in ALWAYS_LOCAL_KEYS) return false
        if (e.keyCode == KeyEvent.KEYCODE_BACK && !host.keyboard.shouldInterceptPhysical(e)) return false
        val physical = isPhysicalKey(e)
        if (physical) return externalKeyboardToRemote
        return keyboardWanted
    }

    companion object {
        const val MAX_ZOOM = 5f
        /** Linux `input-event-codes.h` 中的 `BTN_RIGHT` (0x111 = 273) */
        private const val LINUX_BTN_RIGHT = 273
        private val ALWAYS_LOCAL_KEYS = setOf(
            KeyEvent.KEYCODE_VOLUME_UP, KeyEvent.KEYCODE_VOLUME_DOWN, KeyEvent.KEYCODE_VOLUME_MUTE,
            KeyEvent.KEYCODE_POWER, KeyEvent.KEYCODE_HOME, KeyEvent.KEYCODE_APP_SWITCH,
        )

        /** 在输入法之前发的修饰键、功能键与容易被平板输入法抢走的切换键（见 [onKeyPreIme]） */
        private val SHORTCUT_MODIFIERS = setOf(
            KeyEvent.KEYCODE_CTRL_LEFT, KeyEvent.KEYCODE_CTRL_RIGHT,
            KeyEvent.KEYCODE_ALT_LEFT, KeyEvent.KEYCODE_ALT_RIGHT,
            KeyEvent.KEYCODE_META_LEFT, KeyEvent.KEYCODE_META_RIGHT,
            KeyEvent.KEYCODE_ESCAPE,
            KeyEvent.KEYCODE_CAPS_LOCK,
            KeyEvent.KEYCODE_LANGUAGE_SWITCH,
        )
    }
}

/**
 * 外接鼠标的滚轮 → 发给对方的滚轮量（120 = 一格，向右 / 向上为正）。高精度滚轮、触控板一次只滚零点几格，
 * 不够 1 的余量留到下一次，换方向时丢掉（和 macOS 被控端一样）。
 *
 * [mode] 为 [WheelMode.ADAPTIVE] 时按拨动速率自动调节增益：慢滚单格 0.5× 精细定位，
 * 连续快速拨动平滑加速至 2.0×，更贴近 macOS 原生鼠标手感；[WheelMode.LINEAR] 保持固定等距步进。
 * 这里默认固定（换算本身）；会话里用的是设置里的（[RemoteView.setWheel]）。
 */
internal class MouseWheel {
    var reverse = false
    var percent = 100
    var mode = WheelMode.LINEAR
    private var restX = 0f
    private var restY = 0f
    private var lastTimeMs = 0L
    private var lastDirX = 0
    private var lastDirY = 0
    private var vel = 0f

    /** `h` / `v`：AXIS_HSCROLL / AXIS_VSCROLL（一格是 1，向右 / 向上为正）。两个方向都不够 1 时是 null */
    fun steps(h: Float, v: Float, nowMs: Long = 0L): Pair<Int, Int>? {
        val gain = adaptiveGain(h, v, nowMs)
        val k = 120f * (percent / 100f) * gain * (if (reverse) -1 else 1)
        restX = add(restX, h * k)
        restY = add(restY, v * k)
        val dx = restX.toInt()
        val dy = restY.toInt()
        if (dx == 0 && dy == 0) return null
        restX -= dx
        restY -= dy
        return dx to dy
    }

    private fun adaptiveGain(h: Float, v: Float, nowMs: Long): Float {
        if (mode != WheelMode.ADAPTIVE) return 1f
        val mag = max(abs(h), abs(v))
        val reversed = (h != 0f && lastDirX != 0 && h * lastDirX < 0f) ||
            (v != 0f && lastDirY != 0 && v * lastDirY < 0f)
        val dtMs = if (lastTimeMs > 0L && nowMs > lastTimeMs) nowMs - lastTimeMs else ADAPTIVE_RESET_MS + 1L
        if (reversed || dtMs > ADAPTIVE_RESET_MS) {
            vel = 0f
        } else if (mag > 0f) {
            val rate = (mag * 1000f / dtMs.coerceAtLeast(8L)).coerceAtMost(25f)
            vel = if (vel == 0f) rate else vel * 0.6f + rate * 0.4f
        }
        if (nowMs > 0L) lastTimeMs = nowMs
        if (h != 0f) lastDirX = if (h > 0f) 1 else -1
        if (v != 0f) lastDirY = if (v > 0f) 1 else -1
        return (0.5f + vel * 0.125f).coerceIn(0.5f, 2.0f)
    }

    private fun add(rest: Float, d: Float) = if (rest * d < 0f) d else rest + d

    companion object {
        /** 两次滚轮超过这个间隔视为重新慢滚，速度归零 */
        private const val ADAPTIVE_RESET_MS = 300L
    }
}

/**
 * 平滑滚轮插值器：把外接鼠标的离散滚轮量拆成 ~60fps 微步平滑发送（总增量严格守恒，首步立即发出零起手延迟）。
 * 仅在滚轮滚动时运行，静止后立刻停止定时器；换方向时丢弃反方向余量，避免回弹。
 */
internal class SmoothWheel(
    private val timers: Gestures.Timers,
    private val emit: (Int, Int) -> Unit,
) {
    private var remX = 0f
    private var remY = 0f
    private var token: Any? = null

    fun add(dx: Int, dy: Int) {
        remX = if (remX * dx < 0f) dx.toFloat() else remX + dx
        remY = if (remY * dy < 0f) dy.toFloat() else remY + dy
        if (token == null && (abs(remX) >= 1f || abs(remY) >= 1f)) {
            step()
        }
    }

    fun cancel() {
        timers.cancel(token)
        token = null
        remX = 0f
        remY = 0f
    }

    private fun step() {
        val sx = take(remX)
        val sy = take(remY)
        remX -= sx
        remY -= sy
        if (sx != 0 || sy != 0) emit(sx, sy)
        if (abs(remX) >= 1f || abs(remY) >= 1f) {
            token = timers.after(FRAME_MS) {
                token = null
                step()
            }
        } else {
            remX = 0f
            remY = 0f
            token = null
        }
    }

    private fun take(rem: Float): Int {
        val a = abs(rem)
        if (a < 1f) return 0
        val mag = if (a <= SNAP) a.toInt() else ceil(a * FACTOR).toInt().coerceAtMost(a.toInt())
        return if (rem > 0f) mag else -mag
    }

    companion object {
        private const val FRAME_MS = 16L
        private const val FACTOR = 0.35f
        private const val SNAP = 4f
    }
}

/**
 * 指针设备（外接鼠标、POGO 硬件触控板、蓝牙触控板）按键状态机。
 *
 * 兼容 Android 上所有常见下发序列：
 * * `ACTION_DOWN(buttonState=PRIMARY)` → `ACTION_BUTTON_PRESS(PRIMARY)` → `ACTION_BUTTON_RELEASE(PRIMARY)` → `ACTION_UP(0)`（去重不连击）；
 * * 平板触控板/鼠标右键仅走 `ACTION_BUTTON_PRESS(SECONDARY)` / `ACTION_BUTTON_RELEASE(SECONDARY)` 而不经 `onTouchEvent`；
 * * 多键组合按住（如同时按住左右键）与失焦/取消时的全部释放。
 */
internal class PointerButtonTracker {
    var pressedMask: Int = 0
        private set

    fun onEvent(
        actionMasked: Int,
        buttonState: Int,
        actionButton: Int,
        mapBackToRight: Boolean = false,
    ): List<Pair<String, Boolean>> {
        val maskedState = normalizeButtons(buttonState, mapBackToRight)
        val maskedAction = normalizeButtons(actionButton, mapBackToRight)
        val next = when (actionMasked) {
            MotionEvent.ACTION_BUTTON_PRESS ->
                (if (maskedState != 0) maskedState else pressedMask) or maskedAction
            MotionEvent.ACTION_BUTTON_RELEASE ->
                if (maskedAction != 0) (pressedMask or maskedState) and maskedAction.inv() else maskedState
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> 0
            else -> maskedState
        }
        return transitionTo(next)
    }

    private fun normalizeButtons(mask: Int, mapBackToRight: Boolean): Int {
        var m = mask and TRACKED_MASK
        if (mapBackToRight && (m and MotionEvent.BUTTON_BACK) != 0) {
            m = (m and MotionEvent.BUTTON_BACK.inv()) or MotionEvent.BUTTON_SECONDARY
        }
        return m
    }

    fun reset(): List<Pair<String, Boolean>> = transitionTo(0)

    private fun transitionTo(next: Int): List<Pair<String, Boolean>> {
        val changed = next xor pressedMask
        if (changed == 0) return emptyList()
        pressedMask = next
        val out = ArrayList<Pair<String, Boolean>>(2)
        for ((bit, name) in BUTTONS) {
            if (changed and bit != 0) {
                out += name to ((next and bit) != 0)
            }
        }
        return out
    }

    companion object {
        private val BUTTONS = listOf(
            MotionEvent.BUTTON_PRIMARY to Input.LEFT,
            MotionEvent.BUTTON_SECONDARY to Input.RIGHT,
            MotionEvent.BUTTON_TERTIARY to Input.MIDDLE,
            MotionEvent.BUTTON_BACK to Input.BACK,
            MotionEvent.BUTTON_FORWARD to Input.FORWARD,
        )
        private val TRACKED_MASK = BUTTONS.fold(0) { acc, (bit, _) -> acc or bit }
    }
}

internal sealed interface PointerTouchpadAction {
    data class Click(val button: String) : PointerTouchpadAction
    data class Scroll(val dx: Int, val dy: Int) : PointerTouchpadAction
}

/**
 * Android `TouchInputMapper (mode = POINTER)` 外接触控板（如 vivo `pogo_touchpad` / `VivoTouchPad`）
 * 无实体键触摸手势状态机（`buttonState == 0` 且 `TOOL_TYPE_FINGER`）：
 *
 * * 单指轻触（`ACTION_DOWN` → `ACTION_UP` 未超出 `slop` 且时长 <= [TAP_TIMEOUT_MS]）→ 左键点击；
 * * 双指轻触（多指上报时 `maxPointers >= 2`）→ 右键点击；
 * * 超过 `slop` 的无键滑动（Android POINTER 模式把双指滚动合成为单指 `DOWN/MOVE/UP`，或多指双指滑动）
 *   → 连续滚轮增量（与 [Gestures] 保持一致的自然方向和 `WHEEL_PER_DP` 缩放，不误移光标）。
 */
internal class PointerTouchpadTracker(
    private val slop: Float,
    private val density: Float,
) {
    private var active = false
    private var scrolling = false
    private var maxPointers = 0
    private var downX = 0f
    private var downY = 0f
    private var lastX = 0f
    private var lastY = 0f
    private var downTimeMs = 0L
    private var accX = 0f
    private var accY = 0f

    fun onEvent(
        actionMasked: Int,
        pointerCount: Int,
        x: Float,
        y: Float,
        eventTimeMs: Long,
        scrollPercent: Int = 100,
        reverse: Boolean = false,
    ): List<PointerTouchpadAction> {
        when (actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                active = true
                scrolling = false
                maxPointers = pointerCount.coerceAtLeast(1)
                downX = x
                downY = y
                lastX = x
                lastY = y
                downTimeMs = eventTimeMs
                accX = 0f
                accY = 0f
                return emptyList()
            }
            MotionEvent.ACTION_POINTER_DOWN -> {
                if (!active) return emptyList()
                maxPointers = max(maxPointers, pointerCount)
                lastX = x
                lastY = y
                return emptyList()
            }
            MotionEvent.ACTION_MOVE -> {
                if (!active) return emptyList()
                maxPointers = max(maxPointers, pointerCount)
                val dxFromDown = x - downX
                val dyFromDown = y - downY
                if (!scrolling && dxFromDown * dxFromDown + dyFromDown * dyFromDown >= slop * slop) {
                    scrolling = true
                    lastX = x
                    lastY = y
                    return emptyList()
                }
                if (!scrolling) return emptyList()
                val dx = x - lastX
                val dy = y - lastY
                lastX = x
                lastY = y
                val d = density.coerceAtLeast(1f)
                val scale = (Gestures.WHEEL_PER_DP * (scrollPercent / 100f) / d)
                    .coerceAtMost(Gestures.WHEEL_PER_PX_MAX)
                val sign = if (reverse) -1f else 1f
                accX -= dx * scale * sign
                accY += dy * scale * sign
                val wx = accX.toInt()
                val wy = accY.toInt()
                if (wx == 0 && wy == 0) return emptyList()
                accX -= wx
                accY -= wy
                return listOf(PointerTouchpadAction.Scroll(wx, wy))
            }
            MotionEvent.ACTION_POINTER_UP -> {
                if (!active) return emptyList()
                lastX = x
                lastY = y
                return emptyList()
            }
            MotionEvent.ACTION_UP -> {
                if (!active) return emptyList()
                val wasScrolling = scrolling
                val pointers = maxPointers
                val elapsed = eventTimeMs - downTimeMs
                cancel()
                if (!wasScrolling && elapsed in 0..TAP_TIMEOUT_MS) {
                    val button = if (pointers >= 2) Input.RIGHT else Input.LEFT
                    return listOf(PointerTouchpadAction.Click(button))
                }
                return emptyList()
            }
            MotionEvent.ACTION_CANCEL -> {
                cancel()
                return emptyList()
            }
            else -> return emptyList()
        }
    }

    fun cancel() {
        active = false
        scrolling = false
        maxPointers = 0
        accX = 0f
        accY = 0f
    }

    companion object {
        const val TAP_TIMEOUT_MS = 350L
    }
}

// Adapted from sqlpxc/airhand commit 961f970.
internal class SwipeWheel(
    /** 一格滑多少像素 */
    private val notchPx: Float,
    /** 滚了 h / v 格（向右 / 向上为正，和 AXIS_HSCROLL / AXIS_VSCROLL 一样），t 是事件的时间 */
    private val emit: (h: Int, v: Int, t: Long) -> Unit,
) {
    private var pointerX = Float.NaN
    private var pointerY = Float.NaN

    /** 这一串（按下到抬起）是滚轮：事件都吃掉 */
    private var active = false

    /** 中途不像滚轮了（又按下一个点等）：照样吃掉，只是不再滚 */
    private var broken = false
    private var lastX = 0f
    private var lastY = 0f
    private var restX = 0f
    private var restY = 0f

    /** 鼠标指针停在 ([x], [y])：悬停、按着键移动、松开都算 */
    fun pointerAt(x: Float, y: Float) {
        pointerX = x
        pointerY = y
    }

    /** 一个触摸事件，[swipeLike] 见类的说明。返回 true：是滚轮，这个事件不用再处理了 */
    fun touch(action: Int, x: Float, y: Float, t: Long, swipeLike: Boolean): Boolean {
        if (action == MotionEvent.ACTION_DOWN) {
            active = swipeLike && abs(x - pointerX) <= POINTER_SLOP_PX && abs(y - pointerY) <= POINTER_SLOP_PX
            broken = false
            lastX = x
            lastY = y
            return active
        }
        if (!active) return false
        if (!swipeLike) broken = true
        if (!broken && (action == MotionEvent.ACTION_MOVE || action == MotionEvent.ACTION_UP)) {
            // 内容跟着手指走：手指往上滑是往下滚，往左滑是往右滚
            restX = add(restX, lastX - x)
            restY = add(restY, y - lastY)
            lastX = x
            lastY = y
            val h = notches(restX)
            val v = notches(restY)
            restX -= h * notchPx
            restY -= v * notchPx
            if (h != 0 || v != 0) emit(h, v, t)
        }
        if (action == MotionEvent.ACTION_UP || action == MotionEvent.ACTION_CANCEL) active = false
        return true
    }

    private fun add(rest: Float, d: Float) = if (rest * d < 0f) d else rest + d

    /** 攒够了几格（差一点点也算一格，免得换算的误差吞掉一格） */
    private fun notches(rest: Float) = ((rest + sign(rest) * notchPx * 0.01f) / notchPx).toInt()

    companion object {
        /** 一格滑多远：MatePad 上实测 144 像素（360 dpi，即 2.25 倍） */
        const val NOTCH_DP = 64f

        /** 合成的滑动从鼠标指针所在的位置开始，留 1 像素的余量 */
        private const val POINTER_SLOP_PX = 1f
    }
}

/**
 * Android 14 起，实体触控板的双指滚动可以是鼠标来源的 DOWN → MOVE → UP。
 * x / y 是系统合成的手指位置，不是指针位置，整串都要吃掉。真正的 ACTION_SCROLL 仍按滚轮处理。
 */
@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
internal inline fun handleTouchpadScroll(action: Int, classification: Int, onMove: () -> Unit): Boolean {
    if (classification != MotionEvent.CLASSIFICATION_TWO_FINGER_SWIPE || action == MotionEvent.ACTION_SCROLL) return false
    if (action == MotionEvent.ACTION_MOVE || action == MotionEvent.ACTION_HOVER_MOVE) onMove()
    return true
}
