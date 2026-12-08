package app.airhand.android.ui.session

import android.annotation.SuppressLint
import android.app.ActivityManager
import android.app.PictureInPictureParams
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.media.AudioManager
import android.os.Build
import android.os.Bundle
import android.os.PowerManager
import android.util.Rational
import android.view.Display
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.Surface
import android.view.WindowManager
import app.airhand.android.core.PrivacyState
import app.airhand.android.core.VirtualDisplaySpec
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.annotation.RequiresApi
import androidx.activity.compose.setContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.CloudOff
import androidx.compose.material.icons.outlined.LinkOff
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import app.airhand.android.ui.FullScreenToolOverlayHost
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.lifecycleScope
import app.airhand.android.AirhandApp
import app.airhand.android.R
import app.airhand.android.controller.RemoteSession
import app.airhand.android.core.Code
import app.airhand.android.core.DisplayInfo
import app.airhand.android.core.OsKind
import app.airhand.android.ui.Messages
import app.airhand.android.ui.theme.AirhandTheme
import app.airhand.android.ui.theme.resolveDarkTheme
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

/**
 * 远程画面（全屏）。手机上可以操作（[PhoneSession]），电视上只看画面（[TvSession]）。
 *
 * 会话本身在 [RemoteSession] 里（属于整个应用），这个界面只是显示它：旋转、弹出键盘都不会重建，
 * 切到后台时会话降到很低的帧率，回来时马上恢复；平板开启小窗模式时退后台可自动进入系统 PiP 保持画面。
 * 离开这个界面（确认断开）才结束会话。
 *
 * 横屏还是竖屏跟着对方的画面走，手机上可以在菜单里换（见 [ScreenOrientation]）；电视一直横着。
 */
class SessionActivity : ComponentActivity(), RemoteView.Host {
    private val app get() = AirhandApp.instance
    private var session: RemoteSession? = null
    private lateinit var view: RemoteView
    private val keyboardOpen = mutableStateOf(false)
    private val orientation = ScreenOrientation()
    private val landscape = mutableStateOf(true)
    private val inPip = mutableStateOf(false)
    private val displayHz = mutableFloatStateOf(60f)
    private var autoRotate = true
    private var manualLandscape: Boolean? = null
    private var currentSurface: Surface? = null
    private var exitingExplicitly = false
    private var suspendingToBackground = false
    /** 平板合盖/锁屏熄屏时已主动释放远端防窥黑屏，回到本会话时自动恢复 */
    private var privacyReleasedOnScreenOff = false
    private var screenOffReceiverRegistered = false
    private val screenOffReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent?.action == Intent.ACTION_SCREEN_OFF) {
                releasePrivacyForScreenOff()
            }
        }
    }

    private fun releasePrivacyForScreenOff() {
        val s = session ?: return
        val ps = s.privacyState.value
        if (ps == PrivacyState.ON || ps == PrivacyState.STARTING) {
            privacyReleasedOnScreenOff = true
            s.setPrivacy(false)
        }
    }

    override val isLive: Boolean
        get() = session?.let { it.phase.value == RemoteSession.Phase.Live && it.frameReady.value } == true

    override val keyboard = KeyboardController(
        swapCtrlCommand = { session?.let { it.os == OsKind.MAC && it.swapCtrlCommand.value } == true },
        capturePhysicalEsc = { app.settings.value.capturePhysicalEsc },
        keyRemaps = { app.settings.value.keyRemaps },
        sendKey = { code, down -> session?.key(code, down) },
    ) { events -> session?.input(events, true) }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val s = app.session.value
        if (s == null) {
            finish()
            return
        }
        session = s
        val screenOffFilter = IntentFilter(Intent.ACTION_SCREEN_OFF)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            registerReceiver(screenOffReceiver, screenOffFilter, RECEIVER_NOT_EXPORTED)
        } else {
            @Suppress("DEPRECATION")
            registerReceiver(screenOffReceiver, screenOffFilter)
        }
        screenOffReceiverRegistered = true
        applyDisplayRefreshRate(s.quality.value.fps)
        reportDisplayPref()
        val monitor = s.monitorMode
        val tv = !monitor && (s.viewOnly || AirhandApp.isTv(this))
        volumeControlStream = AudioManager.STREAM_MUSIC
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            window.attributes.layoutInDisplayCutoutMode = WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
        }
        applyImmersiveBars()
        view = RemoteView(this, this).apply {
            interactive = !(tv || monitor)
            if (tv || monitor) {
                isFocusable = false
                isFocusableInTouchMode = false
                showCursor = false
            }
        }
        // 横竖屏：默认跟随手机重力感应自动旋转，也可在设置里关闭改为跟随对方画面方向，或菜单里手动切换；电视保持横屏
        if (AirhandApp.isTv(this)) {
            requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        } else {
            autoRotate = app.settings.value.autoRotate
            landscape.value = resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
            remoteSize(s.videoSize.value, s.displays.value, s.currentDisplay.value)?.let { (w, h) -> orientation.remote(w, h) }
            applyOrientation()
            lifecycleScope.launch {
                app.settings.flow.collect { st ->
                    if (autoRotate != st.autoRotate) {
                        autoRotate = st.autoRotate
                        manualLandscape = null
                        applyOrientation()
                    }
                    updatePipParams()
                }
            }
            lifecycleScope.launch {
                combine(s.videoSize, s.displays, s.currentDisplay, ::remoteSize).filterNotNull().collect { (w, h) ->
                    orientation.remote(w, h)
                    if (!autoRotate) applyOrientation()
                    updatePipParams()
                }
            }
            lifecycleScope.launch {
                combine(s.phase, s.frameReady) { p, ready -> p == RemoteSession.Phase.Live && ready }.collect {
                    updatePipParams()
                }
            }
        }
        // 画质/目标帧率变化时实时按整数倍刷新率策略更新屏幕模式与 Surface 帧率提示（吸收自 PR #100）
        lifecycleScope.launch {
            s.quality.collect { q ->
                applyDisplayRefreshRate(q.fps)
            }
        }
        // 对方复制了文本：已经写进本机剪贴板，提示一下
        lifecycleScope.launch {
            s.clipboardIn.collect { Toast.makeText(this@SessionActivity, R.string.clipboard_received, Toast.LENGTH_SHORT).show() }
        }
        // HDR10 动态窗口色彩空间切换（API 26+）
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            lifecycleScope.launch {
                s.hdrActive.collect { hdr ->
                    val mode = if (hdr && resources.configuration.isScreenWideColorGamut) {
                        ActivityInfo.COLOR_MODE_HDR
                    } else {
                        ActivityInfo.COLOR_MODE_DEFAULT
                    }
                    if (window.colorMode != mode) {
                        runCatching { window.colorMode = mode }
                    }
                }
            }
        }
        updatePipParams()
        setContent {
            val settings by app.settings.flow.collectAsState()
            AirhandTheme(dark = if (tv) true else resolveDarkTheme(settings.themeMode)) {
                FullScreenToolOverlayHost(inSessionActivity = true) {
                    when {
                        monitor -> MonitorSession(s, view, landscape.value, onRotate = ::rotate, onExit = ::exit)
                        tv -> TvSession(s, view, onExit = ::exit)
                        else -> PhoneSession(
                            s, view, keyboard, keyboardOpen, landscape.value,
                            inPip = inPip.value,
                            displayHz = displayHz.floatValue,
                            onRotate = ::rotate,
                            onPinScreen = ::toggleScreenPin,
                            onSuspend = ::suspendToBackground,
                            onExit = ::exit,
                        )
                    }
                }
            }
        }
    }

    private fun applyImmersiveBars() {
        WindowInsetsControllerCompat(window, window.decorView).apply {
            hide(WindowInsetsCompat.Type.systemBars())
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        }
    }

    /** 当前是否允许自动进入系统 PiP 小窗（手机和平板均支持，按设置开关决定） */
    private fun canAutoEnterPip(): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return false
        if (exitingExplicitly || isFinishing || isDestroyed) return false
        if (AirhandApp.isTv(this)) return false
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && isInMultiWindowMode && !isInPictureInPictureMode) {
            return false
        }
        if (!app.settings.value.tabletAutoPip) return false
        if (!packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE)) return false
        val s = session ?: return false
        return s.phase.value == RemoteSession.Phase.Live && s.frameReady.value
    }

    /** 计算合法的 PiP 宽高比（若开启强制横屏小窗则确保宽 > 高，同时满足 Android 1:2.39 ~ 2.39:1 要求） */
    private fun clampedPipAspectRatio(): Rational {
        val s = session
        val (rawW, rawH) = if (s != null) {
            remoteSize(s.videoSize.value, s.displays.value, s.currentDisplay.value) ?: (16 to 9)
        } else {
            16 to 9
        }
        var w = rawW.coerceAtLeast(1)
        var h = rawH.coerceAtLeast(1)
        if (app.settings.value.pipForceLandscape && w < h) {
            // 强制横屏小窗（至少 16:9 宽屏比例）
            w = 16
            h = 9
        }
        val ratio = w.toFloat() / h.toFloat()
        val clamped = ratio.coerceIn(100f / 239f, 239f / 100f)
        val scaledW = (clamped * 1000f).roundToInt().coerceIn(419, 2389)
        return Rational(scaledW, 1000)
    }

    private fun buildPipParams(): PictureInPictureParams? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return null
        val builder = PictureInPictureParams.Builder()
            .setAspectRatio(clampedPipAspectRatio())
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            builder.setAutoEnterEnabled(canAutoEnterPip())
            builder.setSeamlessResizeEnabled(true)
        }
        return builder.build()
    }

    private fun updatePipParams() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        if (!packageManager.hasSystemFeature(PackageManager.FEATURE_PICTURE_IN_PICTURE)) return
        val params = buildPipParams() ?: return
        runCatching { setPictureInPictureParams(params) }
    }

    override fun onUserLeaveHint() {
        super.onUserLeaveHint()
        // API 31+ 由 setAutoEnterEnabled(true) 接管手势丝滑缩入小窗；API 26-30 在此显式触发进入 PiP
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && Build.VERSION.SDK_INT < Build.VERSION_CODES.S && canAutoEnterPip()) {
            val params = buildPipParams() ?: return
            runCatching { enterPictureInPictureMode(params) }
        }
    }

    @RequiresApi(Build.VERSION_CODES.O)
    override fun onPictureInPictureModeChanged(isInPictureInPictureMode: Boolean, newConfig: Configuration) {
        super.onPictureInPictureModeChanged(isInPictureInPictureMode, newConfig)
        inPip.value = isInPictureInPictureMode
        if (isInPictureInPictureMode) {
            keyboardOpen.value = false
            if (::view.isInitialized) {
                view.hideKeyboard()
                view.gestures.cancel()
                view.interactive = false
            }
            // 小窗模式下保持画面活跃，不降为后台低帧率
            session?.setBackground(false)
        } else {
            val tv = session?.viewOnly == true || AirhandApp.isTv(this)
            if (::view.isInitialized) {
                view.interactive = !tv
            }
            if (!isFinishing && !exitingExplicitly) {
                applyImmersiveBars()
                applyDisplayRefreshRate(session?.quality?.value?.fps ?: 60)
                reportDisplayPref()
            }
        }
    }

    /** 对方画面的尺寸：收到的画面；还没收到时用对方当前显示器的尺寸 */
    private fun remoteSize(video: Pair<Int, Int>?, displays: List<DisplayInfo>, current: Int): Pair<Int, Int>? =
        video ?: displays.firstOrNull { it.index == current }?.let { it.width to it.height }

    private fun applyOrientation() {
        val manual = manualLandscape
        if (autoRotate && manual == null) {
            requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_SENSOR
            landscape.value = resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
            return
        }
        val wantLandscape = manual ?: orientation.landscape
        val currentlyLandscape = resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
        landscape.value = wantLandscape
        // 关闭重力感应旋转（或手动锁定方向）时不再使用 SCREEN_ORIENTATION_SENSOR_*，
        // 避免传感器继续触发 180° 翻转或无视方向锁定：方向已一致时直接 LOCKED，切换时锁死为纯横/竖屏。
        requestedOrientation = when {
            wantLandscape == currentlyLandscape -> ActivityInfo.SCREEN_ORIENTATION_LOCKED
            wantLandscape -> ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE
            else -> ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
        }
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        if (!AirhandApp.isTv(this)) {
            landscape.value = newConfig.orientation == Configuration.ORIENTATION_LANDSCAPE
        }
        if (!inPip.value) {
            applyDisplayRefreshRate(session?.quality?.value?.fps ?: 60)
            reportDisplayPref()
        }
        updatePipParams()
    }

    /**
     * 按同物理分辨率的整数倍刷新率策略选择最佳屏幕模式（吸收自 PR #100）：
     * 120 fps 优先匹配 120 Hz 而非 144 Hz，减少 3:2 帧节奏抖动；同时在 API 30+ 向 Surface 声明帧率。
     */
    private fun applyDisplayRefreshRate(targetFps: Int) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.M) return
        runCatching {
            val d = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) display else @Suppress("DEPRECATION") windowManager.defaultDisplay
            val current = d?.mode ?: return
            val modes = d.supportedModes.map {
                RefreshMode(it.modeId, it.physicalWidth, it.physicalHeight, it.refreshRate)
            }
            val curMode = RefreshMode(current.modeId, current.physicalWidth, current.physicalHeight, current.refreshRate)
            val best = RefreshPolicy.choose(modes, curMode, targetFps)
            val lp = window.attributes
            if (lp.preferredDisplayModeId != best.id) {
                lp.preferredDisplayModeId = best.id
                lp.preferredRefreshRate = best.hz
                window.attributes = lp
            }
            displayHz.floatValue = best.hz
            session?.setDisplayMaxHz(best.hz)
            applySurfaceFrameRate(currentSurface, targetFps)
        }
    }

    private fun restoreDefaultRefreshRate() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.M) return
        runCatching {
            val lp = window.attributes
            if (lp.preferredDisplayModeId != 0 || lp.preferredRefreshRate != 0f) {
                lp.preferredDisplayModeId = 0
                lp.preferredRefreshRate = 0f
                window.attributes = lp
            }
        }
    }

    private fun applySurfaceFrameRate(surface: Surface?, targetFps: Int) {
        if (surface == null || Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return
        val hz = targetFps.coerceAtLeast(1).toFloat()
        runCatching {
            surface.setFrameRate(hz, Surface.FRAME_RATE_COMPATIBILITY_FIXED_SOURCE)
        }
    }

    /** 上报当前全屏物理像素、DPI 与屏幕刷新率，用于自适应分辨率及横竖屏热重协商（不销毁 Surface） */
    private fun reportDisplayPref() {
        val dm = resources.displayMetrics
        val (w, h) = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val bounds = windowManager.currentWindowMetrics.bounds
            bounds.width() to bounds.height()
        } else {
            val real = android.util.DisplayMetrics()
            @Suppress("DEPRECATION")
            windowManager.defaultDisplay?.getRealMetrics(real)
            if (real.widthPixels > 0 && real.heightPixels > 0) {
                real.widthPixels to real.heightPixels
            } else {
                dm.widthPixels to dm.heightPixels
            }
        }
        val refreshHz = runCatching {
            val d = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) display else @Suppress("DEPRECATION") windowManager.defaultDisplay
            d?.refreshRate?.toInt() ?: 60
        }.getOrDefault(60)
        session?.updateDisplayPref(w, h, dm.densityDpi, refreshHz)
    }

    /** 菜单里的“切到竖屏 / 切到横屏”：手动切到另一个方向 */
    private fun rotate() {
        if (autoRotate) {
            manualLandscape = !landscape.value
        } else {
            orientation.toggle()
        }
        applyOrientation()
    }

    /** 暂时挂起远控窗口（保持后台 P2P 会话低功耗保活，回到主界面浮窗一键瞬时恢复） */
    fun suspendToBackground() {
        suspendingToBackground = true
        exitingExplicitly = true
        updatePipParams()
        if (screenPinnedByUs && screenPinState() != ActivityManager.LOCK_TASK_MODE_NONE) {
            runCatching { stopLockTask() }
        }
        app.setSessionSuspended(true)
        session?.setBackground(true)
        Toast.makeText(this, "远控已挂起后台运行，点击浮窗可快速恢复", Toast.LENGTH_SHORT).show()
        finish()
    }

    /** 结束会话并离开 */
    fun exit() {
        suspendingToBackground = false
        exitingExplicitly = true
        updatePipParams()
        if (screenPinnedByUs && screenPinState() != ActivityManager.LOCK_TASK_MODE_NONE) {
            runCatching { stopLockTask() }
        }
        session?.let { app.endSession(it) }
        finish()
    }

    private var screenPinnedByUs = false

    private fun screenPinState(): Int =
        getSystemService(ActivityManager::class.java)?.lockTaskModeState ?: ActivityManager.LOCK_TASK_MODE_NONE

    private fun toggleScreenPin() {
        runCatching {
            if (screenPinState() == ActivityManager.LOCK_TASK_MODE_NONE) {
                startLockTask()
                screenPinnedByUs = true
            } else {
                stopLockTask()
                screenPinnedByUs = false
            }
        }.onFailure {
            Toast.makeText(this, R.string.screen_pin_unavailable, Toast.LENGTH_SHORT).show()
        }
    }

    override fun onNewIntent(intent: android.content.Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        val cur = app.session.value
        if (cur != null && cur !== session) {
            recreate()
        }
    }

    override fun onStart() {
        super.onStart()
        suspendingToBackground = false
        exitingExplicitly = false
        app.setSessionSuspended(false)
        val cur = app.session.value
        if (cur != null && cur !== session) {
            recreate()
            return
        }
        session?.setBackground(false)
        if (privacyReleasedOnScreenOff) {
            privacyReleasedOnScreenOff = false
            val s = session
            if (s != null && s.privacyState.value == PrivacyState.OFF) {
                s.setPrivacy(true)
            }
        }
        if (!inPip.value) {
            applyDisplayRefreshRate(session?.quality?.value?.fps ?: 60)
        }
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus && !inPip.value) {
            // Android 10+ 仅在应用窗口获得前台焦点后才允许读取剪贴板，此时检测并自动推送新复制的文本
            window.decorView.postDelayed({ session?.maybePushLocalClipboard() }, 80L)
        }
    }

    override fun onStop() {
        super.onStop()
        val pipActive = Build.VERSION.SDK_INT >= Build.VERSION_CODES.N && isInPictureInPictureMode
        val screenInteractive = getSystemService(PowerManager::class.java)?.isInteractive != false
        if (!screenInteractive) {
            releasePrivacyForScreenOff()
        }
        if (!pipActive || !screenInteractive) {
            if (!pipActive) inPip.value = false
            restoreDefaultRefreshRate()
            session?.setBackground(true)
        }
    }

    /**
     * 不是从界面上离开的（[exit]）却要结束了：在最近任务里把应用划掉了，而进程还活着（例如本机正在被控，前台服务撑着进程）。
     * 这时没人看得到画面、也没处点断开，会话不能留在后台一直连着（对方开着防窥的话一直黑屏、本机的人用不了）：
     * 正常断开，对方马上锁屏、退出防窥。进程直接被杀掉时走不到这里，对方等它断线（见被控端的 ending）。
     * 转屏等配置变化重建界面时不算
     */
    override fun onDestroy() {
        if (screenOffReceiverRegistered) {
            runCatching { unregisterReceiver(screenOffReceiver) }
            screenOffReceiverRegistered = false
        }
        val s = session
        if (s != null && isFinishing && !isChangingConfigurations && !suspendingToBackground && app.session.value === s) {
            android.util.Log.i("airhand", "the session screen went away (task removed), disconnecting")
            app.endSession(s)
        }
        super.onDestroy()
    }

    /**
     * 外接键盘：连上了就发给对方，不管焦点在哪个视图上（[RemoteView.hardwareKey]）。这里已经在输入法之后：
     * 输入法要的键（打拼音）照样给它，Ctrl / ⌘ 的组合键在它之前就发了（[RemoteView.onKeyPreIme]）。
     * 连接中、断线时不拦：盖在画面上的按钮还能用键盘操作。
     *
     * RestrictedApi：androidx 的 ComponentActivity 把它重写的这个方法标成了库内部的，其实是 Activity 的公开方法，重写、调用 super 都没问题
     */
    @SuppressLint("RestrictedApi")
    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (::view.isInitialized && isLive && !inPip.value && view.hardwareKey(event)) return true
        return super.dispatchKeyEvent(event)
    }

    override fun dispatchGenericMotionEvent(ev: MotionEvent): Boolean {
        if (super.dispatchGenericMotionEvent(ev)) return true
        return ::view.isInitialized && isLive && !inPip.value && view.handleWindowGenericMotionEvent(ev)
    }

    override fun onSurface(surface: Surface?) {
        currentSurface = surface
        session?.setSurface(surface)
        if (surface != null) {
            applySurfaceFrameRate(surface, session?.quality?.value?.fps ?: 60)
        }
    }

    override fun onZoom(zoomed: Boolean, shownW: Float, shownH: Float) {
        session?.setZoom(zoomed, shownW, shownH)
    }

    override fun onInput(events: List<Any>, now: Boolean) {
        session?.input(events, now)
    }

    override fun onKey(code: String, down: Boolean) {
        session?.key(code, down)
    }

    override fun onMouseMove(nx: Float, ny: Float) {
        session?.mouseMove(nx, ny)
    }

    override fun onMouseDelta(dx: Int, dy: Int) {
        session?.mouseDelta(dx, dy)
    }

    override fun onMouseButton(button: String, down: Boolean) {
        session?.mouseButton(button, down)
    }

    override fun onWheel(dx: Int, dy: Int) {
        session?.wheel(dx, dy)
    }

    override fun onToggleScreenPin() {
        toggleScreenPin()
    }

}

@Suppress("DEPRECATION")
internal fun currentDisplay(ctx: Context): Display? =
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
        runCatching { ctx.display }.getOrNull()
    } else {
        null
    } ?: (ctx.getSystemService(Context.WINDOW_SERVICE) as? WindowManager)?.defaultDisplay

/** 检测本机屏幕支持的最高刷新率并归档为 60 / 90 / 120 Hz */
fun deviceMaxRefreshHz(ctx: Context): Int {
    val d = currentDisplay(ctx) ?: return 60
    val maxHz = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
        runCatching { d.supportedModes.maxOfOrNull { it.refreshRate } }.getOrNull() ?: d.refreshRate
    } else {
        d.refreshRate
    }
    return VirtualDisplaySpec.snapHz(maxHz)
}

/**
 * 会话不在正常显示时盖在画面上的说明：正在连接、断线重连、等对方上线、已结束。
 * 返回 true 表示盖住了（画面不可操作）。
 */
@Composable
fun SessionStatus(session: RemoteSession, big: Boolean, onExit: () -> Unit): Boolean {
    val ctx = LocalContext.current
    val phase by session.phase.collectAsState()
    val stage by session.connectStage.collectAsState()
    val frameReady by session.frameReady.collectAsState()
    val notices by session.notices.collectAsState()
    val name by session.hostName.collectAsState()
    val who = name.ifBlank { Code.format(session.code) }
    LaunchedEffect(phase) { if (phase is RemoteSession.Phase.Closed) onExit() }

    data class St(
        val busy: Boolean,
        val title: String,
        val detail: String?,
        val icon: Boolean,
        val ended: Boolean,
        val scrim: Boolean,
        val opaque: Boolean,
    )

    val stageTitle = when (stage) {
        RemoteSession.ConnectStage.CONNECTING -> ctx.getString(R.string.session_connecting, who)
        RemoteSession.ConnectStage.NEGOTIATING -> ctx.getString(R.string.session_stage_negotiating)
        RemoteSession.ConnectStage.PREPARING_DISPLAY -> ctx.getString(R.string.session_stage_preparing_display)
        RemoteSession.ConnectStage.WAITING_FIRST_FRAME -> ctx.getString(R.string.session_waiting_video)
        RemoteSession.ConnectStage.OPTIMIZING_STREAM -> ctx.getString(R.string.session_stage_optimizing)
    }

    // 首帧前（仍盖着全黑等待遮罩时）若对方已经上报采集失败 / 无显示器 / 缺少权限，直接展示原因，避免看起来假死
    val livePendingDetail = (notices["capture"] ?: notices["noDisplays"] ?: notices["permissions"])
        ?.let { Messages.notice(ctx, it, session.os) }

    val st: St? = when (val p = phase) {
        RemoteSession.Phase.Connecting -> St(true, stageTitle, null, false, false, scrim = true, opaque = true)
        RemoteSession.Phase.Live -> if (!session.monitorMode && !frameReady) St(true, stageTitle, livePendingDetail, false, false, scrim = true, opaque = true) else null
        is RemoteSession.Phase.Reconnecting -> St(true, ctx.getString(R.string.session_reconnecting), Messages.problem(ctx, p.reason), false, false, scrim = true, opaque = !frameReady)
        is RemoteSession.Phase.WaitingHost -> St(true, ctx.getString(R.string.session_waiting_host, who), ctx.getString(R.string.session_waiting_host_detail), true, false, scrim = true, opaque = !frameReady)
        is RemoteSession.Phase.Ended -> St(false, ctx.getString(R.string.session_ended), Messages.problem(ctx, p.reason), true, true, scrim = true, opaque = !frameReady)
        is RemoteSession.Phase.Failed -> St(false, ctx.getString(R.string.session_ended), Messages.problem(ctx, p.reason), true, true, scrim = true, opaque = !frameReady)
        RemoteSession.Phase.Closed -> null
    }
    AnimatedVisibility(st != null, enter = fadeIn(), exit = fadeOut()) {
        val s = st ?: return@AnimatedVisibility
        val focus = androidx.compose.runtime.remember { FocusRequester() }
        Box(
            Modifier
                .fillMaxSize()
                .background(
                    when {
                        !s.scrim -> Color.Transparent
                        s.opaque -> Color.Black
                        else -> Color.Black.copy(alpha = 0.72f)
                    },
                ),
            contentAlignment = Alignment.Center,
        ) {
            Column(
                Modifier
                    .widthIn(max = if (big) 640.dp else 420.dp)
                    .padding(32.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.Center,
            ) {
                when {
                    s.busy && !s.icon -> CircularProgressIndicator(Modifier.size(if (big) 56.dp else 40.dp), color = Color.White)
                    s.ended -> Icon(Icons.Outlined.LinkOff, null, tint = Color.White, modifier = Modifier.size(if (big) 64.dp else 48.dp))
                    else -> Icon(Icons.Outlined.CloudOff, null, tint = Color.White, modifier = Modifier.size(if (big) 64.dp else 48.dp))
                }
                Spacer(Modifier.height(20.dp))
                Text(
                    s.title,
                    color = Color.White,
                    style = if (big) MaterialTheme.typography.headlineMedium else MaterialTheme.typography.titleMedium,
                    textAlign = TextAlign.Center,
                )
                s.detail?.let {
                    Spacer(Modifier.height(8.dp))
                    Text(
                        it,
                        color = Color.White.copy(alpha = 0.75f),
                        style = MaterialTheme.typography.bodyMedium,
                        fontSize = if (big) 18.sp else 14.sp,
                        textAlign = TextAlign.Center,
                    )
                }
                Spacer(Modifier.height(24.dp))
                if (s.ended) {
                    Button(onClick = onExit, modifier = Modifier.focusRequester(focus), shape = RoundedCornerShape(24.dp)) {
                        Text(stringResource(R.string.back))
                    }
                } else if (s.scrim) {
                    if (phase is RemoteSession.Phase.WaitingHost) {
                        OutlinedButton(onClick = { session.retryNow() }) {
                            Text(stringResource(R.string.retry), color = Color.White)
                        }
                        Spacer(Modifier.height(8.dp))
                    }
                    OutlinedButton(onClick = onExit, modifier = Modifier.focusRequester(focus)) {
                        Text(stringResource(R.string.disconnect), color = Color.White)
                    }
                }
            }
        }
        LaunchedEffect(s.ended, s.scrim) {
            if (big && s.scrim) runCatching { focus.requestFocus() }
        }
    }
    return st != null && st.scrim
}
